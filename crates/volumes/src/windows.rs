//! Drives on Windows.
//!
//! A volume is mounted if it has a drive letter. Giving and taking letters needs
//! administrator rights; ejecting works for everyone, like the icon in the task
//! bar.

use crate::{Kind, Protection, Volume};
use ferro_vfs::{ErrorKind, Result, VfsError};
use std::{
    io, mem,
    path::PathBuf,
    ptr::{null, null_mut},
    time::Duration,
};
use windows_sys::{
    Win32::{
        Devices::DeviceAndDriverInstallation::*,
        Foundation::*,
        Storage::FileSystem::*,
        System::{
            Diagnostics::Debug::{SEM_FAILCRITICALERRORS, SetThreadErrorMode},
            IO::DeviceIoControl,
            Ioctl::*,
            LibraryLoader::GetModuleHandleW,
        },
        UI::WindowsAndMessaging::*,
    },
    core::GUID,
};

const DRIVE_REMOVABLE: u32 = 2;
const DRIVE_FIXED: u32 = 3;
const DRIVE_REMOTE: u32 = 4;
const DRIVE_CDROM: u32 = 5;
const DRIVE_RAMDISK: u32 = 6;

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// Text up to the first NUL.
fn narrow(text: &[u16]) -> String {
    let end = text.iter().position(|&c| c == 0).unwrap_or(text.len());
    String::from_utf16_lossy(&text[..end])
}

fn check(success: i32) -> io::Result<()> {
    if success != 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// A drive letter with its colon, or a volume path such as `\\?\Volume{...}`,
/// without a backslash at the end.
#[derive(Clone, Copy)]
struct Name<'a>(&'a str);

impl Name<'_> {
    fn is_letter(self) -> bool {
        self.0.len() == 2
    }

    /// What functions about file systems expect.
    fn root(self) -> Vec<u16> {
        wide(&format!(r"{}\", self.0))
    }

    /// Opens the device itself.
    fn open(self, access: u32) -> io::Result<Device> {
        let path = if self.is_letter() {
            wide(&format!(r"\\.\{}", self.0))
        } else {
            wide(self.0)
        };
        Device::open(&path, access)
    }
}

struct Device(HANDLE);

impl Device {
    fn open(path: &[u16], access: u32) -> io::Result<Self> {
        // SAFETY: the path is NUL-terminated and outlives the call.
        let handle = unsafe {
            CreateFileW(
                path.as_ptr(),
                access,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                null(),
                OPEN_EXISTING,
                0,
                null_mut(),
            )
        };
        if handle == INVALID_HANDLE_VALUE {
            Err(io::Error::last_os_error())
        } else {
            Ok(Self(handle))
        }
    }

    /// Sends a request with plain input and output structures.
    fn control<I, O>(
        &self,
        code: u32,
        input: Option<&I>,
        output: Option<&mut O>,
    ) -> io::Result<()> {
        let input_size = input.map_or(0, |_| mem::size_of::<I>());
        let output_size = output.as_ref().map_or(0, |_| mem::size_of::<O>());
        let mut returned = 0;
        // SAFETY: the pointers are null or valid for the sizes given.
        check(unsafe {
            DeviceIoControl(
                self.0,
                code,
                input.map_or(null(), |i| (i as *const I).cast()),
                input_size as u32,
                output.map_or(null_mut(), |o| (o as *mut O).cast()),
                output_size as u32,
                &mut returned,
                null_mut(),
            )
        })
    }

    fn command(&self, code: u32) -> io::Result<()> {
        self.control::<(), ()>(code, None, None)
    }

    /// Makes sure nobody uses the volume, and detaches its file system.
    fn dismount(&self) -> Result<()> {
        // Other programs often look at a drive for a moment only.
        for attempt in 0.. {
            match self.command(FSCTL_LOCK_VOLUME) {
                Ok(()) => break,
                Err(_) if attempt < 10 => std::thread::sleep(Duration::from_millis(100)),
                Err(error) => return Err(VfsError::new(ErrorKind::InUse, error.to_string())),
            }
        }
        Ok(self.command(FSCTL_DISMOUNT_VOLUME)?)
    }

    /// Type and number of the device, which tell which disk a volume is on.
    fn number(&self) -> Option<(u32, u32)> {
        // SAFETY: zero is valid for every field.
        let mut number: STORAGE_DEVICE_NUMBER = unsafe { mem::zeroed() };
        self.control::<(), _>(IOCTL_STORAGE_GET_DEVICE_NUMBER, None, Some(&mut number))
            .ok()?;
        Some((number.DeviceType, number.DeviceNumber))
    }

    #[allow(non_upper_case_globals, reason = "names from Windows")]
    fn is_external(&self) -> bool {
        let query = STORAGE_PROPERTY_QUERY {
            PropertyId: StorageDeviceProperty,
            QueryType: PropertyStandardQuery,
            AdditionalParameters: [0],
        };
        // The answer continues after the structure, which must not be an error.
        #[repr(C)]
        struct Answer {
            descriptor: STORAGE_DEVICE_DESCRIPTOR,
            rest: [u8; 1024],
        }
        // SAFETY: zero is valid for every field.
        let mut answer: Answer = unsafe { mem::zeroed() };
        self.control(
            IOCTL_STORAGE_QUERY_PROPERTY,
            Some(&query),
            Some(&mut answer),
        )
        .is_ok()
            && matches!(
                answer.descriptor.BusType,
                BusTypeUsb | BusType1394 | BusTypeSd | BusTypeMmc
            )
    }
}

impl Drop for Device {
    fn drop(&mut self) {
        // SAFETY: the handle is valid and closed only here.
        unsafe { CloseHandle(self.0) };
    }
}

pub struct Volumes;

impl Volumes {
    pub fn new(notify: impl Fn() + Clone + Send + 'static) -> Self {
        std::thread::spawn(move || watch(Box::new(notify)));
        Self
    }

    pub fn list(&self) -> Vec<Volume> {
        // Without this, Windows shows a message for every empty drive.
        // SAFETY: takes plain values.
        unsafe { SetThreadErrorMode(SEM_FAILCRITICALERRORS, null_mut()) };
        // SAFETY: takes no arguments.
        let letters = unsafe { GetLogicalDrives() };
        let mut volumes: Vec<_> = (0..26u8)
            .filter(|bit| letters & (1 << bit) != 0)
            .filter_map(|bit| describe(Name(&format!("{}:", (b'A' + bit) as char))))
            .collect();
        for name in volumes_without_letter() {
            // Hidden system partitions have no letter either.
            volumes.extend(describe(Name(&name)).filter(|v| v.kind == Kind::Removable));
        }
        volumes
    }

    pub fn mount(&self, id: &str) -> Result<PathBuf> {
        // SAFETY: takes no arguments.
        let used = unsafe { GetLogicalDrives() };
        let letter = (b'D'..=b'Z')
            .find(|letter| used & (1 << (letter - b'A')) == 0)
            .ok_or_else(|| VfsError::other("all drive letters are in use"))?;
        let root = format!(r"{}:\", letter as char);
        // SAFETY: both strings are NUL-terminated and outlive the call.
        check(unsafe { SetVolumeMountPointW(wide(&root).as_ptr(), Name(id).root().as_ptr()) })?;
        Ok(root.into())
    }

    pub fn unlock(&self, _id: &str, _password: &str) -> Result<PathBuf> {
        Err(ErrorKind::Unsupported.into())
    }

    pub fn unmount(&self, id: &str) -> Result<()> {
        let device = Name(id).open(GENERIC_READ | GENERIC_WRITE)?;
        device.dismount()?;
        // SAFETY: the string is NUL-terminated and outlives the call.
        Ok(check(unsafe {
            DeleteVolumeMountPointW(Name(id).root().as_ptr())
        })?)
    }

    pub fn eject(&self, id: &str) -> Result<()> {
        let name = Name(id);
        // SAFETY: the string is NUL-terminated and outlives the call.
        if unsafe { GetDriveTypeW(name.root().as_ptr()) } == DRIVE_CDROM {
            let device = name.open(GENERIC_READ)?;
            device.dismount()?;
            return Ok(device.command(IOCTL_STORAGE_EJECT_MEDIA)?);
        }
        let number = name.open(0)?.number().ok_or(ErrorKind::Unsupported)?;
        let disk = disk_with_number(number).ok_or(ErrorKind::Unsupported)?;
        request_eject(disk)
    }
}

fn describe(name: Name) -> Option<Volume> {
    let root = name.root();
    // SAFETY: the string is NUL-terminated and outlives the call.
    let drive_type = unsafe { GetDriveTypeW(root.as_ptr()) };
    let kind = match drive_type {
        DRIVE_FIXED if name.open(0).is_ok_and(|device| device.is_external()) => Kind::Removable,
        DRIVE_FIXED | DRIVE_RAMDISK => Kind::Fixed,
        DRIVE_REMOVABLE => Kind::Removable,
        DRIVE_CDROM => Kind::Optical,
        DRIVE_REMOTE => Kind::Network,
        _ => return None,
    };
    let is_letter = name.is_letter();
    // Asking a floppy drive makes noise, and an unreachable server takes ages.
    let is_floppy = kind == Kind::Removable && matches!(name.0, "A:" | "B:");
    let details = if is_floppy || kind == Kind::Network {
        Some((String::new(), String::new(), 0))
    } else {
        details(&root)
    };
    // Card readers have a letter for every slot, used or not.
    if details.is_none() && kind == Kind::Removable {
        return None;
    }
    let has_medium = details.is_some();
    let (label, file_system, size) = details.unwrap_or_default();
    let is_removable = kind == Kind::Removable && !is_floppy;
    Some(Volume {
        id: name.0.to_owned(),
        label,
        device: if is_letter {
            name.0.to_owned()
        } else {
            String::new()
        },
        file_system,
        kind,
        size,
        mount_point: (is_letter && has_medium).then(|| format!(r"{}\", name.0).into()),
        // A drive of BitLocker has a letter, and Windows asks for the password.
        protection: Protection::None,
        can_mount: !is_letter,
        can_unmount: is_letter && is_removable,
        can_eject: is_letter && (is_removable || kind == Kind::Optical),
    })
}

/// Label, file system and size.
fn details(root: &[u16]) -> Option<(String, String, u64)> {
    let mut label = [0u16; 64];
    let mut file_system = [0u16; 64];
    // SAFETY: the string is NUL-terminated, and the sizes match the buffers.
    check(unsafe {
        GetVolumeInformationW(
            root.as_ptr(),
            label.as_mut_ptr(),
            label.len() as u32,
            null_mut(),
            null_mut(),
            null_mut(),
            file_system.as_mut_ptr(),
            file_system.len() as u32,
        )
    })
    .ok()?;
    let mut size = 0;
    // SAFETY: the string is NUL-terminated and the result outlives the call.
    unsafe { GetDiskFreeSpaceExW(root.as_ptr(), null_mut(), &mut size, null_mut()) };
    Some((narrow(&label), narrow(&file_system), size))
}

fn volumes_without_letter() -> Vec<String> {
    let mut result = Vec::new();
    let mut name = [0u16; 64];
    // SAFETY: the size matches the buffer.
    let search = unsafe { FindFirstVolumeW(name.as_mut_ptr(), name.len() as u32) };
    if search == INVALID_HANDLE_VALUE {
        return result;
    }
    loop {
        let mut places = [0u16; 512];
        let mut needed = 0;
        // SAFETY: the name is NUL-terminated, and the size matches the buffer.
        let success = unsafe {
            GetVolumePathNamesForVolumeNameW(
                name.as_ptr(),
                places.as_mut_ptr(),
                places.len() as u32,
                &mut needed,
            )
        };
        if success != 0 && places[0] == 0 {
            result.push(narrow(&name).trim_end_matches('\\').to_owned());
        }
        // SAFETY: the search is open, and the size matches the buffer.
        if unsafe { FindNextVolumeW(search, name.as_mut_ptr(), name.len() as u32) } == 0 {
            break;
        }
    }
    // SAFETY: the search is open and closed only here.
    unsafe { FindVolumeClose(search) };
    result
}

/// Finds the device node of a disk by the number of its volumes.
fn disk_with_number(number: (u32, u32)) -> Option<u32> {
    let class: *const GUID = &GUID_DEVINTERFACE_DISK;
    // SAFETY: the class outlives the call.
    let devices = unsafe {
        SetupDiGetClassDevsW(
            class,
            null(),
            null_mut(),
            DIGCF_PRESENT | DIGCF_DEVICEINTERFACE,
        )
    };
    if devices == -1isize as HDEVINFO {
        return None;
    }
    let mut result = None;
    for index in 0.. {
        // SAFETY: zero is valid for every field.
        let mut interface: SP_DEVICE_INTERFACE_DATA = unsafe { mem::zeroed() };
        interface.cbSize = mem::size_of_val(&interface) as u32;
        // SAFETY: the set is open, and the structure says how large it is.
        if unsafe { SetupDiEnumDeviceInterfaces(devices, null(), class, index, &mut interface) }
            == 0
        {
            break;
        }
        // Room for the longest path, aligned for the structure in front of it.
        let mut buffer = [0u32; 512];
        let detail: *mut SP_DEVICE_INTERFACE_DETAIL_DATA_W = buffer.as_mut_ptr().cast();
        // SAFETY: zero is valid for every field.
        let mut node: SP_DEVINFO_DATA = unsafe { mem::zeroed() };
        node.cbSize = mem::size_of_val(&node) as u32;
        // SAFETY: the buffer is large enough for the structure, which has to say
        // how large its fixed part is. The size given is that of the buffer.
        let path = unsafe {
            (*detail).cbSize = mem::size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32;
            if SetupDiGetDeviceInterfaceDetailW(
                devices,
                &interface,
                detail,
                mem::size_of_val(&buffer) as u32,
                null_mut(),
                &mut node,
            ) == 0
            {
                continue;
            }
            let start = &raw const (*detail).DevicePath;
            let offset = start.byte_offset_from(detail) as usize;
            let len = (mem::size_of_val(&buffer) - offset) / 2;
            std::slice::from_raw_parts(start.cast::<u16>(), len)
        };
        if Device::open(path, 0).ok().and_then(|disk| disk.number()) == Some(number) {
            result = Some(node.DevInst);
            break;
        }
    }
    // SAFETY: the set is open and closed only here.
    unsafe { SetupDiDestroyDeviceInfoList(devices) };
    result
}

/// Asks everyone who uses the device to let go of it, and switches it off.
fn request_eject(disk: u32) -> Result<()> {
    let mut device = 0;
    // The disk itself cannot be ejected, but the USB device it is part of can.
    // SAFETY: the result outlives the call.
    if unsafe { CM_Get_Parent(&mut device, disk, 0) } != CR_SUCCESS {
        return Err(ErrorKind::Unsupported.into());
    }
    let mut last = String::new();
    for _ in 0..3 {
        let mut veto = 0;
        let mut culprit = [0u16; MAX_PATH as usize];
        // SAFETY: the results outlive the call, and the size matches the buffer.
        let code = unsafe {
            CM_Request_Device_EjectW(
                device,
                &mut veto,
                culprit.as_mut_ptr(),
                culprit.len() as u32,
                0,
            )
        };
        if code == CR_SUCCESS && veto == PNP_VetoTypeUnknown {
            return Ok(());
        }
        last = narrow(&culprit);
        std::thread::sleep(Duration::from_millis(300));
    }
    Err(VfsError::new(ErrorKind::InUse, last))
}

/// Receives the messages Windows sends to every window when drives come or go.
fn watch(notify: Box<dyn Fn()>) {
    unsafe extern "system" fn procedure(
        window: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if message == WM_DEVICECHANGE {
            // SAFETY: `watch` stored a pointer that is valid as long as the
            // window exists, or it is still null.
            let notify = unsafe {
                let pointer = GetWindowLongPtrW(window, GWLP_USERDATA) as *const Box<dyn Fn()>;
                pointer.as_ref()
            };
            if let Some(notify) = notify {
                notify();
            }
            return 1;
        }
        // SAFETY: passes on what the system gave.
        unsafe { DefWindowProcW(window, message, wparam, lparam) }
    }

    let class_name = wide("FerroCommanderDrives");
    // SAFETY: the strings and the callback outlive the window, which exists as
    // long as this thread. Zero is valid for the remaining fields.
    unsafe {
        let mut class: WNDCLASSW = mem::zeroed();
        class.lpfnWndProc = Some(procedure);
        class.hInstance = GetModuleHandleW(null());
        class.lpszClassName = class_name.as_ptr();
        RegisterClassW(&class);
        // It is never shown. A message-only window would not get broadcasts.
        let window = CreateWindowExW(
            0,
            class_name.as_ptr(),
            null(),
            WS_OVERLAPPED,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            class.hInstance,
            null(),
        );
        if window.is_null() {
            return log::warn!("no news about drives: {}", io::Error::last_os_error());
        }
        SetWindowLongPtrW(window, GWLP_USERDATA, (&raw const notify) as _);
        let mut message: MSG = mem::zeroed();
        while GetMessageW(&mut message, null_mut(), 0, 0) > 0 {
            DispatchMessageW(&message);
        }
    }
}
