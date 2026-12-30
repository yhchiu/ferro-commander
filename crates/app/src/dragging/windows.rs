//! Dragging files on Windows.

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
            DATA_S_SAMEFORMATETC, DRAGDROP_S_CANCEL, DRAGDROP_S_DROP, DRAGDROP_S_USEDEFAULTCURSORS,
            DV_E_FORMATETC, E_NOTIMPL, E_OUTOFMEMORY, E_POINTER, GlobalFree, HWND, LPARAM,
            OLE_E_ADVISENOTSUPPORTED, POINT, POINTL, S_OK,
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
    fn drag(&self, files: Vec<PathBuf>, context: &Context) {
        let end = drag(&files);
        Dragging::ended(context, end, files);
    }
}

fn drag(files: &[PathBuf]) -> End {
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
    unsafe extern "system" fn replace(window: HWND, context: LPARAM) -> BOOL {
        // SAFETY: the context outlives the call. Only the window that takes files
        // has something to revoke.
        unsafe {
            let context = &*(context.0 as *const Context);
            let target: IDropTarget = Target::of(context, window).into();
            if RevokeDragDrop(window).is_ok()
                && let Err(error) = RegisterDragDrop(window, &target)
            {
                log::warn!("nothing can be dropped on the window: {error}");
            }
        }
        true.into()
    }
    // SAFETY: the function gets what it expects, on this thread.
    unsafe {
        let context = LPARAM(&raw const *context as isize);
        let _ = EnumThreadWindows(GetCurrentThreadId(), Some(replace), context);
    }
}

/// Takes files from other programs.
#[implement(IDropTarget, Agile = false)]
struct Target {
    context: Context,
    window: HWND,
    /// What dropping would do.
    effect: Cell<DROPEFFECT>,
}

impl IDropTarget_Impl for Target_Impl {
    fn DragEnter(
        &self,
        data: Ref<IDataObject>,
        _: MODIFIERKEYS_FLAGS,
        place: &POINTL,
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
        self.follow(place);
        self.answer(effect)
    }

    fn DragOver(
        &self,
        _: MODIFIERKEYS_FLAGS,
        place: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        self.follow(place);
        self.answer(effect)
    }

    fn DragLeave(&self) -> Result<()> {
        Dragging::leave(&self.context);
        Ok(())
    }

    fn Drop(
        &self,
        data: Ref<IDataObject>,
        _: MODIFIERKEYS_FLAGS,
        place: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        // It goes on elsewhere if the files cannot be read.
        Dragging::leave(&self.context);
        // SAFETY: the format outlives the call, and what it gives is released
        // after the names were read.
        let files = unsafe {
            let mut medium = data.ok()?.GetData(&format(CF_HDROP.0))?;
            let files = dropped_files(medium.u.hGlobal.0);
            ReleaseStgMedium(&mut medium);
            files
        };
        Dragging::receive(&self.context, files, self.place(place));
        self.answer(effect)
    }
}

impl Target {
    fn of(context: &Context, window: HWND) -> Self {
        Self {
            context: context.clone(),
            window,
            effect: Cell::new(DROPEFFECT_NONE),
        }
    }

    /// The system tells the place on the screen.
    fn place(&self, on_screen: &POINTL) -> Option<[f32; 2]> {
        let POINTL { x, y } = *on_screen;
        let mut place = POINT { x, y };
        // SAFETY: the point outlives the call.
        let is_known = unsafe { ScreenToClient(self.window, &mut place) }.as_bool();
        is_known.then_some([place.x as f32, place.y as f32])
    }

    fn follow(&self, place: &POINTL) {
        let place = self
            .place(place)
            .filter(|_| self.effect.get() == DROPEFFECT_COPY);
        if let Some(place) = place {
            Dragging::hover(&self.context, place);
        }
    }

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
    use crate::dragging::Dragged;
    use egui::DragAndDrop;
    use std::{ffi::OsString, os::windows::ffi::OsStringExt};
    use windows::{
        Win32::{
            System::{Memory::GlobalSize, Ole::CF_UNICODETEXT},
            UI::{
                Shell::{DragQueryFileW, HDROP},
                WindowsAndMessaging::{CreateWindowExW, DestroyWindow, WINDOW_EX_STYLE, WS_POPUP},
            },
        },
        core::{Interface, w},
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

    /// Whether the window knows that there are files above it.
    fn is_above(context: &Context) -> bool {
        let mut has_files = false;
        let _ = context.run_ui(egui::RawInput::default(), |ui| {
            has_files = DragAndDrop::has_payload_of_type::<Dragged>(ui.ctx());
        });
        has_files
    }

    #[test]
    fn files_from_others_are_taken() {
        let context = Context::default();
        Dragging::install(&context, None);
        // As on a screen at 150 %.
        context.set_pixels_per_point(1.5);
        assert!(!is_above(&context));
        let (style, more) = (WS_POPUP, WINDOW_EX_STYLE(0));
        // SAFETY: the kind of window is there on every system.
        let window = unsafe {
            CreateWindowExW(
                more,
                w!("STATIC"),
                None,
                style,
                100,
                50,
                300,
                200,
                None,
                None,
                None,
                None,
            )
        };
        let window = window.unwrap();
        let target: IDropTarget = Target::of(&context, window).into();
        let files = vec![PathBuf::from(r"C:\a b\文件.txt")];
        let data: IDataObject = Files::new(&files).into();
        let nothing: IDataObject = Files {
            data: Vec::new(),
            may_wait: AtomicBool::new(false),
            is_busy: AtomicBool::new(false),
        }
        .into();
        let place = POINTL { x: 115, y: 80 };
        let all = DROPEFFECT_COPY | DROPEFFECT_MOVE;
        // SAFETY: all pointers are valid.
        unsafe {
            let mut effect = all;
            target
                .DragEnter(&nothing, MK_LBUTTON, place, &mut effect)
                .unwrap();
            assert_eq!(effect, DROPEFFECT_NONE, "not files");
            assert!(!is_above(&context), "not files");
            target.DragLeave().unwrap();

            effect = all;
            target
                .DragEnter(&data, MK_LBUTTON, place, &mut effect)
                .unwrap();
            assert_eq!(effect, DROPEFFECT_COPY);
            assert!(is_above(&context));
            effect = all;
            target.DragOver(MK_LBUTTON, place, &mut effect).unwrap();
            assert_eq!(effect, DROPEFFECT_COPY);
            target
                .Drop(&data, MODIFIERKEYS_FLAGS(0), place, &mut effect)
                .unwrap();
        }
        // SAFETY: it is from above.
        unsafe { DestroyWindow(window) }.unwrap();
        let mut received = None;
        let _ = context.run_ui(egui::RawInput::default(), |ui| {
            let is_released = |input: &egui::InputState| input.pointer.any_released();
            assert!(ui.input(is_released));
            let place = ui.input(|input| input.pointer.latest_pos());
            received = DragAndDrop::payload::<Dragged>(ui.ctx()).zip(place);
        });
        let (files_there, there) = received.unwrap();
        assert_eq!(*files_there, Dragged::Others(files));
        assert_eq!(there, egui::pos2(10.0, 20.0));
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
