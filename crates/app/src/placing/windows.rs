//! Windows and screens on Windows.

use super::{Desktop, Look, Screen};
use egui::{Rect, pos2};
use std::{mem, ptr::null_mut, sync::LazyLock};
use windows_sys::{
    Win32::{
        Foundation::{HWND, LPARAM, RECT},
        Graphics::Gdi::{
            EnumDisplayMonitors, GetDC, GetDeviceCaps, GetMonitorInfoW, HDC, HMONITOR, LOGPIXELSX,
            MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow, ReleaseDC,
        },
        System::{
            LibraryLoader::{GetProcAddress, LoadLibraryW},
            Threading::GetCurrentThreadId,
        },
        UI::WindowsAndMessaging::{
            EnumThreadWindows, GWL_STYLE, GetWindowLongW, GetWindowPlacement, GetWindowRect,
            IsIconic, IsWindowVisible, IsZoomed, WINDOWPLACEMENT, WS_CAPTION,
        },
    },
    core::{BOOL, HRESULT, s, w},
};

pub struct System;

impl Desktop for System {
    fn look(&mut self) -> Option<Look> {
        let window = find()?;
        // SAFETY: the window belongs to this thread, and all structures have the size that
        // they tell.
        unsafe {
            let mut frame = mem::zeroed();
            let mut placement = WINDOWPLACEMENT {
                length: size_of::<WINDOWPLACEMENT>() as u32,
                ..mem::zeroed()
            };
            let is_known = GetWindowRect(window, &mut frame) != 0
                && GetWindowPlacement(window, &mut placement) != 0;
            if !is_known {
                return None;
            }
            let frame = rect(frame);
            let is_maximized = IsZoomed(window) != 0;
            let corner = if is_maximized {
                // It starts to count after bars at the left and at the top.
                let monitor = MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST);
                let bars = info(monitor).map_or(egui::Vec2::ZERO, |info| {
                    rect(info.rcWork).min - rect(info.rcMonitor).min
                });
                rect(placement.rcNormalPosition).min + bars
            } else {
                frame.min
            };
            Some(Look {
                frame,
                corner: Some(corner),
                is_maximized,
                is_minimized: IsIconic(window) != 0,
            })
        }
    }

    fn screens(&self) -> Vec<Screen> {
        unsafe extern "system" fn add(
            monitor: HMONITOR,
            _: HDC,
            _: *mut RECT,
            screens: LPARAM,
        ) -> BOOL {
            if let Some(info) = info(monitor) {
                // SAFETY: the list outlives the call that gives it to this function.
                let screens = unsafe { &mut *(screens as *mut Vec<Screen>) };
                screens.push(Screen {
                    whole: rect(info.rcMonitor),
                    usable: rect(info.rcWork),
                    scale: scale(monitor),
                });
            }
            1
        }
        let mut screens = Vec::<Screen>::new();
        // SAFETY: the function gets what it expects.
        unsafe {
            let screens = (&raw mut screens) as LPARAM;
            EnumDisplayMonitors(null_mut(), std::ptr::null(), Some(add), screens);
        }
        screens
    }
}

/// The window of this program. The library for windows has more, which nobody sees.
pub fn find() -> Option<HWND> {
    unsafe extern "system" fn check(window: HWND, found: LPARAM) -> BOOL {
        // SAFETY: the place for the result outlives the call that gives it to this function.
        unsafe {
            let style = GetWindowLongW(window, GWL_STYLE) as u32;
            let is_it = IsWindowVisible(window) != 0 && style & WS_CAPTION == WS_CAPTION;
            if is_it {
                *(found as *mut HWND) = window;
            }
            // Goes on until it is found.
            i32::from(!is_it)
        }
    }
    let mut window: HWND = null_mut();
    // SAFETY: the function gets what it expects.
    unsafe {
        let found = (&raw mut window) as LPARAM;
        EnumThreadWindows(GetCurrentThreadId(), Some(check), found);
    }
    (!window.is_null()).then_some(window)
}

fn rect(area: RECT) -> Rect {
    Rect::from_min_max(
        pos2(area.left as f32, area.top as f32),
        pos2(area.right as f32, area.bottom as f32),
    )
}

fn info(monitor: HMONITOR) -> Option<MONITORINFO> {
    // SAFETY: the structure has the size that it tells.
    unsafe {
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..mem::zeroed()
        };
        (GetMonitorInfoW(monitor, &mut info) != 0).then_some(info)
    }
}

type GetDpiForMonitor = unsafe extern "system" fn(HMONITOR, i32, *mut u32, *mut u32) -> HRESULT;

/// Windows 7 has one scale for all screens, and does not have this function.
static DOTS: LazyLock<Option<GetDpiForMonitor>> = LazyLock::new(|| {
    // SAFETY: the library stays loaded, and the function has this signature.
    unsafe {
        let library = LoadLibraryW(w!("shcore.dll"));
        if library.is_null() {
            return None;
        }
        let function = GetProcAddress(library, s!("GetDpiForMonitor"))?;
        Some(mem::transmute::<
            unsafe extern "system" fn() -> isize,
            GetDpiForMonitor,
        >(function))
    }
});

fn scale(monitor: HMONITOR) -> f32 {
    let (mut dots, mut unused) = (0, 0);
    // SAFETY: the functions get what they expect.
    unsafe {
        let is_known = DOTS.is_some_and(|get| get(monitor, 0, &mut dots, &mut unused) >= 0);
        if !is_known {
            let screen = GetDC(null_mut());
            dots = GetDeviceCaps(screen, LOGPIXELSX as i32) as u32;
            ReleaseDC(null_mut(), screen);
        }
    }
    dots.max(48) as f32 / 96.0
}
