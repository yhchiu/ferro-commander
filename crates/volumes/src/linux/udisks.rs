//! Client for the UDisks2 service.

use super::mounts::is_of_interest;
use crate::{Kind, Volume};
use ferro_vfs::{ErrorKind, Result, VfsError};
use std::{collections::HashMap, ffi::OsString, os::unix::ffi::OsStringExt, path::PathBuf};
use zbus::{
    MatchRule,
    blocking::{Connection, MessageIterator, fdo::ObjectManagerProxy},
    fdo::ManagedObjects,
    zvariant::{ObjectPath, OwnedObjectPath, OwnedValue, Value},
};

const SERVICE: &str = "org.freedesktop.UDisks2";
const ROOT: &str = "/org/freedesktop/UDisks2";
const BLOCK: &str = "org.freedesktop.UDisks2.Block";
const DRIVE: &str = "org.freedesktop.UDisks2.Drive";
const FILE_SYSTEM: &str = "org.freedesktop.UDisks2.Filesystem";
const LOOP: &str = "org.freedesktop.UDisks2.Loop";

pub struct UDisks {
    bus: Connection,
}

impl UDisks {
    pub fn connect(notify: impl Fn() + Send + 'static) -> zbus::Result<Self> {
        let bus = Connection::system()?;
        let udisks = Self { bus: bus.clone() };
        // This also starts the service if it is not running yet.
        udisks.objects()?;
        let rule = MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .sender(SERVICE)?
            .path_namespace(ROOT)?
            .build();
        let signals = MessageIterator::for_match_rule(rule, &bus, None)?;
        std::thread::spawn(move || {
            for _ in signals {
                notify();
            }
        });
        Ok(udisks)
    }

    fn objects(&self) -> zbus::Result<Objects> {
        let manager = ObjectManagerProxy::builder(&self.bus)
            .destination(SERVICE)?
            .path(ROOT)?
            .build()?;
        Ok(Objects(manager.get_managed_objects()?))
    }

    pub fn volumes(&self) -> zbus::Result<Vec<Volume>> {
        let objects = self.objects()?;
        Ok(objects
            .0
            .keys()
            .filter_map(|id| objects.volume(id))
            .collect())
    }

    /// Calls a method that takes nothing but options.
    fn call(&self, object: &ObjectPath, interface: &str, method: &str) -> Result<zbus::Message> {
        let options: HashMap<&str, Value> = HashMap::new();
        self.bus
            .call_method(Some(SERVICE), object, Some(interface), method, &(options,))
            .map_err(error)
    }

    pub fn mount(&self, id: &str) -> Result<PathBuf> {
        let object = path(id)?;
        match self.call(&object, FILE_SYSTEM, "Mount") {
            Ok(reply) => {
                let place: String = reply.body().deserialize().map_err(error)?;
                Ok(place.into())
            }
            // Desktop environments mount new drives by themselves, so they may
            // have been faster.
            Err(failure) => {
                let objects = self.objects().map_err(error)?;
                objects
                    .mount_points(&object)
                    .into_iter()
                    .next()
                    .ok_or(failure)
            }
        }
    }

    pub fn unmount(&self, id: &str) -> Result<()> {
        let object = path(id)?;
        self.call(&object, FILE_SYSTEM, "Unmount").map(drop)
    }

    pub fn eject(&self, id: &str) -> Result<()> {
        let id = path(id)?;
        let objects = self.objects().map_err(error)?;
        if objects.0.get(&id).is_some_and(|o| o.contains_key(LOOP)) {
            self.unmount_all(&objects, &id)?;
            return self.call(&id, LOOP, "Delete").map(drop);
        }
        let drive = objects.drive_of(&id).ok_or(ErrorKind::Unsupported)?;
        for block in objects.0.keys() {
            if objects.drive_of(block).as_ref() == Some(&drive) {
                self.unmount_all(&objects, block)?;
            }
        }
        let has = |property| objects.get::<bool>(&drive, DRIVE, property) == Some(true);
        if !has("Optical") && has("CanPowerOff") {
            self.call(&drive, DRIVE, "PowerOff").map(drop)
        } else if has("Ejectable") {
            self.call(&drive, DRIVE, "Eject").map(drop)
        } else {
            // Unmounted is as safe as this drive gets.
            Ok(())
        }
    }

    fn unmount_all(&self, objects: &Objects, block: &ObjectPath) -> Result<()> {
        for _ in objects.mount_points(block) {
            self.call(block, FILE_SYSTEM, "Unmount")?;
        }
        Ok(())
    }
}

fn path(id: &str) -> Result<OwnedObjectPath> {
    OwnedObjectPath::try_from(id).map_err(|_| ErrorKind::NotFound.into())
}

fn error(failure: impl Into<zbus::Error>) -> VfsError {
    let failure = failure.into();
    let zbus::Error::MethodError(name, message, _) = &failure else {
        return VfsError::other(failure.to_string());
    };
    let kind = match name.as_str().rsplit('.').next().unwrap_or_default() {
        "DeviceBusy" => ErrorKind::InUse,
        "NotAuthorized" | "NotAuthorizedCanObtain" | "NotMountedByOther" => {
            ErrorKind::PermissionDenied
        }
        "NotAuthorizedDismissed" | "Cancelled" => ErrorKind::Cancelled,
        "Timedout" => ErrorKind::Timeout,
        "UnknownObject" => ErrorKind::NotFound,
        "OptionNotPermitted" | "NotSupported" => ErrorKind::Unsupported,
        _ => ErrorKind::Other,
    };
    VfsError::new(kind, message.clone().unwrap_or_else(|| name.to_string()))
}

/// Everything UDisks2 knows.
struct Objects(ManagedObjects);

impl Objects {
    fn get<T: TryFrom<OwnedValue>>(
        &self,
        object: &ObjectPath,
        interface: &str,
        property: &str,
    ) -> Option<T> {
        let value = self.0.get(object)?.get(interface)?.get(property)?;
        T::try_from(value.try_clone().ok()?).ok()
    }

    fn text(&self, object: &ObjectPath, interface: &str, property: &str) -> String {
        self.get(object, interface, property).unwrap_or_default()
    }

    fn mount_points(&self, block: &ObjectPath) -> Vec<PathBuf> {
        let paths: Vec<Vec<u8>> = self
            .get(block, FILE_SYSTEM, "MountPoints")
            .unwrap_or_default();
        paths
            .into_iter()
            .map(|path| OsString::from_vec(without_nul(path)).into())
            .collect()
    }

    fn drive_of(&self, block: &ObjectPath) -> Option<OwnedObjectPath> {
        let drive: OwnedObjectPath = self.get(block, BLOCK, "Drive")?;
        // The root object stands for "none".
        self.0.contains_key(&drive).then_some(drive)
    }

    fn volume(&self, id: &OwnedObjectPath) -> Option<Volume> {
        self.0.get(id)?.get(FILE_SYSTEM)?;
        let flag = |property| self.get::<bool>(id, BLOCK, property) == Some(true);
        if flag("HintIgnore") {
            return None;
        }
        let drive = self.drive_of(id);
        let drive_flag = |property| {
            drive
                .as_ref()
                .is_some_and(|drive| self.get::<bool>(drive, DRIVE, property) == Some(true))
        };
        let bus = drive
            .as_ref()
            .map(|drive| self.text(drive, DRIVE, "ConnectionBus"))
            .unwrap_or_default();
        let is_loop = self.0[id].contains_key(LOOP);
        let kind = if drive_flag("Optical") {
            Kind::Optical
        } else if is_loop
            || drive_flag("Removable")
            || matches!(bus.as_str(), "usb" | "sdio" | "ieee1394")
        {
            Kind::Removable
        } else {
            Kind::Fixed
        };

        let mount_points = self.mount_points(id);
        let mounted = !mount_points.is_empty();
        let mount_point = mount_points.into_iter().find(|path| is_of_interest(path));
        if mounted && mount_point.is_none() {
            return None;
        }
        let label = match self.text(id, BLOCK, "HintName") {
            hint if hint.is_empty() => self.text(id, BLOCK, "IdLabel"),
            hint => hint,
        };
        let device: Vec<u8> = self.get(id, BLOCK, "PreferredDevice").unwrap_or_default();
        let is_root = mount_point.as_deref().is_some_and(|p| p.as_os_str() == "/");
        Some(Volume {
            id: id.to_string(),
            label,
            device: String::from_utf8_lossy(&without_nul(device)).into_owned(),
            file_system: self.text(id, BLOCK, "IdType"),
            kind,
            size: self.get(id, BLOCK, "Size").unwrap_or_default(),
            can_mount: !mounted,
            can_unmount: mounted && !is_root,
            can_eject: is_loop
                || drive_flag("Ejectable")
                || drive_flag("CanPowerOff")
                || (kind == Kind::Removable && mounted),
            mount_point,
        })
    }
}

/// UDisks2 sends file names with the NUL that ends them in C.
fn without_nul(mut name: Vec<u8>) -> Vec<u8> {
    while name.last() == Some(&0) {
        name.pop();
    }
    name
}
