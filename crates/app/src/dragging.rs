//! Dragging files to other programs and from them.

use egui::{Context, DroppedFile, Event, Modifiers, PointerButton, Pos2, RawInput};
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

/// Where dragging ended.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum End {
    /// Back in this window, so many pixels from its corner.
    Here { place: [f32; 2], shift: bool },
    /// In another program, or nowhere.
    Elsewhere,
}

/// Gives dragged files to other programs.
pub trait DragOut: Send + Sync {
    /// Goes on with what the user has begun to drag, until the mouse button is
    /// released.
    fn drag(&self, files: &[PathBuf]) -> End;
}

/// The way of this system, if there is one.
pub fn of_the_system() -> Option<Box<dyn DragOut>> {
    #[cfg(windows)]
    return Some(Box::new(os::System));
    #[cfg(not(windows))]
    None
}

/// Makes a window take files that other programs drop on it, if the library for
/// windows cannot do that itself.
pub fn take_files(context: &Context) {
    // There, it expects the address of the place where files are dropped, and gets
    // the place itself. This makes no difference only on 64-bit systems.
    #[cfg(windows)]
    if cfg!(target_arch = "x86") {
        os::take_files(context);
    }
    #[cfg(not(windows))]
    let _ = context;
}

/// Tells egui what only the system knows about dragging.
#[derive(Default)]
pub struct Dragging {
    ended: Option<Ended>,
    /// Files from other programs that egui does not know yet.
    received: Vec<PathBuf>,
}

struct Ended {
    /// Where, if it was in this window.
    place: Option<Pos2>,
    shift: bool,
    files: Vec<PathBuf>,
    is_told: bool,
    /// Files that arrive later are from someone else.
    until: Instant,
}

impl Dragging {
    pub fn install(context: &Context) {
        context.add_plugin(Self::default());
    }

    /// Dragging files out of the window ended. Without knowing that, the mouse
    /// button would stay pressed forever.
    pub fn ended(context: &Context, end: End, files: Vec<PathBuf>) {
        let (place, shift) = match end {
            End::Here { place, shift } => {
                let place = Pos2::from(place) / context.pixels_per_point();
                (Some(place), shift)
            }
            End::Elsewhere => (None, false),
        };
        context.with_plugin(|dragging: &mut Self| {
            dragging.ended = Some(Ended {
                place,
                shift,
                files,
                is_told: false,
                until: Instant::now() + Duration::from_secs(1),
            });
        });
        context.request_repaint();
    }

    /// Another program dropped files.
    pub fn receive(context: &Context, files: Vec<PathBuf>) {
        context.with_plugin(|dragging: &mut Self| dragging.received.extend(files));
        context.request_repaint();
    }
}

impl egui::Plugin for Dragging {
    fn debug_name(&self) -> &'static str {
        "dragging"
    }

    fn input_hook(&mut self, input: &mut RawInput) {
        let received = self.received.drain(..).map(|path| DroppedFile {
            path: Some(path),
            ..Default::default()
        });
        input.dropped_files.extend(received);
        let Some(ended) = &mut self.ended else { return };
        // The window also takes files of its own as if they were from outside. For
        // it, they are what it was dragging all the time.
        input.dropped_files.retain(|file| {
            let is_own = |path| ended.files.contains(path);
            !file.path.as_ref().is_some_and(is_own)
        });
        if !std::mem::replace(&mut ended.is_told, true) {
            let modifiers = Modifiers {
                shift: ended.shift,
                ..input.modifiers
            };
            input.modifiers = modifiers;
            let release = |pos| Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed: false,
                modifiers,
            };
            let events = match ended.place {
                Some(place) => [Event::PointerMoved(place), release(place)],
                None => [release(Pos2::new(-1.0, -1.0)), Event::PointerGone],
            };
            input.events.splice(0..0, events);
        }
        if Instant::now() > ended.until {
            self.ended = None;
        }
    }
}

#[cfg(windows)]
mod os {
    use super::{DragOut, Dragging, End};
    use crate::clipboard::{drop_files, os::dropped_files};
    use egui::Context;
    use std::{
        cell::Cell,
        os::windows::ffi::OsStrExt,
        path::PathBuf,
        sync::atomic::{AtomicBool, Ordering},
    };
    use windows::{
        Win32::{
            Foundation::{
                DATA_S_SAMEFORMATETC, DRAGDROP_S_CANCEL, DRAGDROP_S_DROP,
                DRAGDROP_S_USEDEFAULTCURSORS, DV_E_FORMATETC, E_NOTIMPL, E_OUTOFMEMORY, E_POINTER,
                GlobalFree, HWND, LPARAM, OLE_E_ADVISENOTSUPPORTED, POINT, POINTL, S_OK,
            },
            Graphics::Gdi::ScreenToClient,
            System::{
                Com::{
                    DATADIR_GET, DVASPECT_CONTENT, FORMATETC, IAdviseSink, IBindCtx, IDataObject,
                    IDataObject_Impl, IEnumFORMATETC, IEnumSTATDATA, STGMEDIUM, STGMEDIUM_0,
                    TYMED_HGLOBAL,
                },
                DataExchange::RegisterClipboardFormatW,
                Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock},
                Ole::{
                    CF_HDROP, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_LINK, DROPEFFECT_MOVE,
                    DROPEFFECT_NONE, DoDragDrop, IDropSource, IDropSource_Impl, IDropTarget,
                    IDropTarget_Impl, OleInitialize, OleUninitialize, RegisterDragDrop,
                    ReleaseStgMedium, RevokeDragDrop,
                },
                SystemServices::{MK_LBUTTON, MODIFIERKEYS_FLAGS},
                Threading::GetCurrentThreadId,
            },
            UI::{
                Input::KeyboardAndMouse::{GetCapture, GetKeyState, VK_SHIFT},
                Shell::{
                    CFSTR_PREFERREDDROPEFFECT, IDataObjectAsyncCapability,
                    IDataObjectAsyncCapability_Impl, SHCreateStdEnumFmtEtc,
                },
                WindowsAndMessaging::{EnumThreadWindows, GetCursorPos, WindowFromPoint},
            },
        },
        core::{BOOL, Error, HRESULT, Ref, Result, implement},
    };

    pub struct System;

    impl DragOut for System {
        fn drag(&self, files: &[PathBuf]) -> End {
            // The library for windows holds the mouse as long as a button is down.
            // SAFETY: takes nothing.
            let window = unsafe { GetCapture() };
            // It has also done this before. The calls are counted.
            // SAFETY: this is the thread of the window, and every call that
            // succeeds is followed by the other one.
            if unsafe { OleInitialize(None) }.is_err() {
                return End::Elsewhere;
            }
            let data: IDataObject = Files::new(files).into();
            let source: IDropSource = Source.into();
            let all = DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK;
            let mut effect = DROPEFFECT_NONE;
            // Whoever takes files also moves them. Nothing is deleted here, whatever
            // the effect says.
            // SAFETY: both objects and the place for the effect outlive the call.
            let result = unsafe { DoDragDrop(&data, &source, all, &mut effect) };
            // SAFETY: see above.
            unsafe { OleUninitialize() };

            let mut place = POINT::default();
            // SAFETY: there is a place for the result, and windows that do not
            // exist are an error and no problem.
            unsafe {
                if result != DRAGDROP_S_DROP
                    || window.is_invalid()
                    || GetCursorPos(&mut place).is_err()
                    || WindowFromPoint(place) != window
                    || !ScreenToClient(window, &mut place).as_bool()
                {
                    return End::Elsewhere;
                }
                End::Here {
                    place: [place.x as f32, place.y as f32],
                    // The highest bit tells whether the key is down.
                    shift: GetKeyState(VK_SHIFT.0.into()) < 0,
                }
            }
        }
    }

    /// Decides when dragging is over.
    #[implement(IDropSource, Agile = false)]
    struct Source;

    impl IDropSource_Impl for Source_Impl {
        fn QueryContinueDrag(&self, is_escape: BOOL, held: MODIFIERKEYS_FLAGS) -> HRESULT {
            if is_escape.as_bool() {
                DRAGDROP_S_CANCEL
            } else if !held.contains(MK_LBUTTON) {
                DRAGDROP_S_DROP
            } else {
                S_OK
            }
        }

        fn GiveFeedback(&self, _: DROPEFFECT) -> HRESULT {
            DRAGDROP_S_USEDEFAULTCURSORS
        }
    }

    /// Tells other programs which files these are.
    #[implement(IDataObject, IDataObjectAsyncCapability, Agile = false)]
    struct Files {
        /// Data by the numbers of its formats.
        data: Vec<(u16, Vec<u8>)>,
        /// Whether others may copy the files after dragging ended. Otherwise this
        /// window would stand still until they are done.
        may_wait: AtomicBool,
        is_busy: AtomicBool,
    }

    fn format(number: u16) -> FORMATETC {
        FORMATETC {
            cfFormat: number,
            ptd: std::ptr::null_mut(),
            dwAspect: DVASPECT_CONTENT.0,
            lindex: -1,
            tymed: TYMED_HGLOBAL.0 as u32,
        }
    }

    impl Files {
        fn new(files: &[PathBuf]) -> Self {
            let names = files.iter().map(|file| file.as_os_str().encode_wide());
            // SAFETY: the name is NUL-terminated.
            let preferred = unsafe { RegisterClipboardFormatW(CFSTR_PREFERREDDROPEFFECT) };
            Self {
                data: vec![
                    (CF_HDROP.0, drop_files(names)),
                    // As inside of this program. Shift moves.
                    (preferred as u16, DROPEFFECT_COPY.0.to_le_bytes().to_vec()),
                ],
                may_wait: AtomicBool::new(true),
                is_busy: AtomicBool::new(false),
            }
        }

        fn find(&self, wanted: *const FORMATETC) -> Option<&[u8]> {
            if wanted.is_null() {
                return None;
            }
            // SAFETY: callers give a valid pointer. From other processes, it can
            // be at any place in what they sent.
            let wanted = unsafe { wanted.read_unaligned() };
            let is_possible =
                wanted.dwAspect == DVASPECT_CONTENT.0 && wanted.tymed & TYMED_HGLOBAL.0 as u32 != 0;
            let mut all = self.data.iter().filter(|_| is_possible);
            all.find(|(number, _)| *number == wanted.cfFormat)
                .map(|(_, data)| data.as_slice())
        }
    }

    impl IDataObject_Impl for Files_Impl {
        fn GetData(&self, wanted: *const FORMATETC) -> Result<STGMEDIUM> {
            let data = self.find(wanted).ok_or(Error::from(DV_E_FORMATETC))?;
            // SAFETY: the memory is as large as the data. The caller releases it.
            unsafe {
                let memory = GlobalAlloc(GMEM_MOVEABLE, data.len())?;
                let target = GlobalLock(memory).cast::<u8>();
                if target.is_null() {
                    let _ = GlobalFree(Some(memory));
                    return Err(E_OUTOFMEMORY.into());
                }
                target.copy_from_nonoverlapping(data.as_ptr(), data.len());
                // Says that it is not locked anymore, which counts as an error.
                let _ = GlobalUnlock(memory);
                Ok(STGMEDIUM {
                    tymed: TYMED_HGLOBAL.0 as u32,
                    u: STGMEDIUM_0 { hGlobal: memory },
                    pUnkForRelease: std::mem::ManuallyDrop::new(None),
                })
            }
        }

        fn GetDataHere(&self, _: *const FORMATETC, _: *mut STGMEDIUM) -> Result<()> {
            Err(E_NOTIMPL.into())
        }

        fn QueryGetData(&self, wanted: *const FORMATETC) -> HRESULT {
            if self.find(wanted).is_some() {
                S_OK
            } else {
                DV_E_FORMATETC
            }
        }

        fn GetCanonicalFormatEtc(&self, from: *const FORMATETC, to: *mut FORMATETC) -> HRESULT {
            if from.is_null() || to.is_null() {
                return E_POINTER;
            }
            // SAFETY: see above.
            unsafe {
                let mut format = from.read_unaligned();
                format.ptd = std::ptr::null_mut();
                to.write_unaligned(format);
            }
            DATA_S_SAMEFORMATETC
        }

        fn SetData(&self, _: *const FORMATETC, _: *const STGMEDIUM, _: BOOL) -> Result<()> {
            Err(E_NOTIMPL.into())
        }

        fn EnumFormatEtc(&self, direction: u32) -> Result<IEnumFORMATETC> {
            if direction != DATADIR_GET.0 as u32 {
                return Err(E_NOTIMPL.into());
            }
            let formats: Vec<_> = self
                .data
                .iter()
                .map(|(number, _)| format(*number))
                .collect();
            // SAFETY: it makes a copy of the list.
            unsafe { SHCreateStdEnumFmtEtc(&formats) }
        }

        fn DAdvise(&self, _: *const FORMATETC, _: u32, _: Ref<IAdviseSink>) -> Result<u32> {
            Err(OLE_E_ADVISENOTSUPPORTED.into())
        }

        fn DUnadvise(&self, _: u32) -> Result<()> {
            Err(OLE_E_ADVISENOTSUPPORTED.into())
        }

        fn EnumDAdvise(&self) -> Result<IEnumSTATDATA> {
            Err(OLE_E_ADVISENOTSUPPORTED.into())
        }
    }

    impl IDataObjectAsyncCapability_Impl for Files_Impl {
        fn SetAsyncMode(&self, may_wait: BOOL) -> Result<()> {
            self.may_wait.store(may_wait.as_bool(), Ordering::Relaxed);
            Ok(())
        }

        fn GetAsyncMode(&self) -> Result<BOOL> {
            Ok(self.may_wait.load(Ordering::Relaxed).into())
        }

        fn StartOperation(&self, _: Ref<IBindCtx>) -> Result<()> {
            self.is_busy.store(true, Ordering::Relaxed);
            Ok(())
        }

        fn InOperation(&self) -> Result<BOOL> {
            Ok(self.is_busy.load(Ordering::Relaxed).into())
        }

        fn EndOperation(&self, _: HRESULT, _: Ref<IBindCtx>, _: u32) -> Result<()> {
            self.is_busy.store(false, Ordering::Relaxed);
            Ok(())
        }
    }

    pub fn take_files(context: &Context) {
        unsafe extern "system" fn replace(window: HWND, target: LPARAM) -> BOOL {
            // SAFETY: the target outlives the call. Only the window that takes files
            // has something to revoke.
            unsafe {
                let target = &*(target.0 as *const IDropTarget);
                if RevokeDragDrop(window).is_ok()
                    && let Err(error) = RegisterDragDrop(window, target)
                {
                    log::warn!("nothing can be dropped on the window: {error}");
                }
            }
            true.into()
        }
        let target: IDropTarget = Target {
            context: context.clone(),
            effect: Cell::new(DROPEFFECT_NONE),
        }
        .into();
        // SAFETY: the function gets what it expects, on this thread.
        unsafe {
            let target = LPARAM(&raw const target as isize);
            let _ = EnumThreadWindows(GetCurrentThreadId(), Some(replace), target);
        }
    }

    /// Takes files from other programs.
    #[implement(IDropTarget, Agile = false)]
    struct Target {
        context: Context,
        /// What dropping would do.
        effect: Cell<DROPEFFECT>,
    }

    impl IDropTarget_Impl for Target_Impl {
        fn DragEnter(
            &self,
            data: Ref<IDataObject>,
            _: MODIFIERKEYS_FLAGS,
            _: &POINTL,
            effect: *mut DROPEFFECT,
        ) -> Result<()> {
            let has_files = data.as_ref().is_some_and(|data| {
                // SAFETY: the format outlives the call.
                unsafe { data.QueryGetData(&format(CF_HDROP.0)) }.is_ok()
            });
            self.effect.set(if has_files {
                DROPEFFECT_COPY
            } else {
                DROPEFFECT_NONE
            });
            self.answer(effect)
        }

        fn DragOver(
            &self,
            _: MODIFIERKEYS_FLAGS,
            _: &POINTL,
            effect: *mut DROPEFFECT,
        ) -> Result<()> {
            self.answer(effect)
        }

        fn DragLeave(&self) -> Result<()> {
            Ok(())
        }

        fn Drop(
            &self,
            data: Ref<IDataObject>,
            _: MODIFIERKEYS_FLAGS,
            _: &POINTL,
            effect: *mut DROPEFFECT,
        ) -> Result<()> {
            // SAFETY: the format outlives the call, and what it gives is released
            // after the names were read.
            let files = unsafe {
                let mut medium = data.ok()?.GetData(&format(CF_HDROP.0))?;
                let files = dropped_files(medium.u.hGlobal.0);
                ReleaseStgMedium(&mut medium);
                files
            };
            Dragging::receive(&self.context, files);
            self.answer(effect)
        }
    }

    impl Target {
        fn answer(&self, effect: *mut DROPEFFECT) -> Result<()> {
            if effect.is_null() {
                return Err(E_POINTER.into());
            }
            // SAFETY: callers give a valid pointer.
            unsafe { effect.write(self.effect.get()) };
            Ok(())
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::{ffi::OsString, os::windows::ffi::OsStringExt};
        use windows::{
            Win32::{
                System::{Memory::GlobalSize, Ole::CF_UNICODETEXT},
                UI::Shell::{DragQueryFileW, HDROP},
            },
            core::Interface,
        };

        #[test]
        fn other_programs_get_the_files() {
            let files = [r"C:\a b\文件.txt", r"\\server\share\x"].map(PathBuf::from);
            let data: IDataObject = Files::new(&files).into();
            // SAFETY: all pointers are valid, and what was got is released once.
            unsafe {
                let mut medium = data.GetData(&format(CF_HDROP.0)).unwrap();
                let drop = HDROP(medium.u.hGlobal.0);
                let count = DragQueryFileW(drop, u32::MAX, None);
                let names = (0..count).map(|index| {
                    let mut name = [0; 260];
                    let length = DragQueryFileW(drop, index, Some(&mut name));
                    PathBuf::from(OsString::from_wide(&name[..length as usize]))
                });
                assert_eq!(names.collect::<Vec<_>>(), files);
                ReleaseStgMedium(&mut medium);

                let preferred = RegisterClipboardFormatW(CFSTR_PREFERREDDROPEFFECT) as u16;
                let mut medium = data.GetData(&format(preferred)).unwrap();
                assert!(GlobalSize(medium.u.hGlobal) >= 4);
                let effect = GlobalLock(medium.u.hGlobal).cast::<u32>();
                assert_eq!(*effect, DROPEFFECT_COPY.0);
                let _ = GlobalUnlock(medium.u.hGlobal);
                ReleaseStgMedium(&mut medium);

                // There is nothing else, and the list of formats says so.
                assert_eq!(data.QueryGetData(&format(CF_HDROP.0)), S_OK);
                let text = format(CF_UNICODETEXT.0);
                assert_eq!(data.QueryGetData(&text), DV_E_FORMATETC);
                assert!(data.GetData(&text).is_err());
                let formats = data.EnumFormatEtc(DATADIR_GET.0 as u32).unwrap();
                let mut found = [FORMATETC::default(); 3];
                let mut count = 0;
                let _ = formats.Next(&mut found, Some(&mut count));
                assert_eq!(count, 2);
                assert_eq!(
                    [found[0].cfFormat, found[1].cfFormat],
                    [CF_HDROP.0, preferred]
                );
            }
        }

        #[test]
        fn files_from_others_are_taken() {
            let context = Context::default();
            Dragging::install(&context);
            let target: IDropTarget = Target {
                context: context.clone(),
                effect: Cell::new(DROPEFFECT_NONE),
            }
            .into();
            let files = vec![PathBuf::from(r"C:\a b\文件.txt")];
            let data: IDataObject = Files::new(&files).into();
            let nothing: IDataObject = Files {
                data: Vec::new(),
                may_wait: AtomicBool::new(false),
                is_busy: AtomicBool::new(false),
            }
            .into();
            let place = POINTL { x: 10, y: 20 };
            let all = DROPEFFECT_COPY | DROPEFFECT_MOVE;
            // SAFETY: all pointers are valid.
            unsafe {
                let mut effect = all;
                target
                    .DragEnter(&nothing, MK_LBUTTON, place, &mut effect)
                    .unwrap();
                assert_eq!(effect, DROPEFFECT_NONE, "not files");
                target.DragLeave().unwrap();

                effect = all;
                target
                    .DragEnter(&data, MK_LBUTTON, place, &mut effect)
                    .unwrap();
                assert_eq!(effect, DROPEFFECT_COPY);
                effect = all;
                target.DragOver(MK_LBUTTON, place, &mut effect).unwrap();
                assert_eq!(effect, DROPEFFECT_COPY);
                target
                    .Drop(&data, MODIFIERKEYS_FLAGS(0), place, &mut effect)
                    .unwrap();
            }
            let received = context.with_plugin(|dragging: &mut Dragging| dragging.received.clone());
            assert_eq!(received, Some(files));
        }

        #[test]
        fn others_may_take_their_time() {
            let data: IDataObject = Files::new(&[]).into();
            let waiting: IDataObjectAsyncCapability = data.cast().unwrap();
            // SAFETY: nothing is given that has to live longer.
            unsafe {
                assert!(waiting.GetAsyncMode().unwrap().as_bool());
                assert!(!waiting.InOperation().unwrap().as_bool());
                waiting.StartOperation(None).unwrap();
                assert!(waiting.InOperation().unwrap().as_bool());
                waiting.EndOperation(S_OK, None, 0).unwrap();
                assert!(!waiting.InOperation().unwrap().as_bool());
            }
        }

        #[test]
        fn the_button_and_escape_end_dragging() {
            let source: IDropSource = Source.into();
            let ask = |is_escape: bool, held| {
                // SAFETY: only numbers are given.
                unsafe { source.QueryContinueDrag(is_escape, held) }
            };
            assert_eq!(ask(false, MK_LBUTTON), S_OK);
            assert_eq!(ask(false, MODIFIERKEYS_FLAGS(0)), DRAGDROP_S_DROP);
            assert_eq!(ask(true, MK_LBUTTON), DRAGDROP_S_CANCEL);
        }
    }
}
