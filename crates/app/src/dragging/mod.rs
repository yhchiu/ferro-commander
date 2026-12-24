//! Dragging files to other programs and from them.

#[cfg(target_os = "linux")]
mod uris;
#[cfg(target_os = "linux")]
mod wayland;
#[cfg(windows)]
mod windows;
#[cfg(target_os = "linux")]
mod x11;

use egui::{
    Context, CursorIcon, DroppedFile, Event, FullOutput, Modifiers, PointerButton, Pos2, RawInput,
};
use raw_window_handle::{RawDisplayHandle, RawWindowHandle};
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
    /// released. [`Dragging::ended`] tells about that, unless the window hears it
    /// anyway.
    fn drag(&self, files: Vec<PathBuf>, context: &Context);
}

/// The way of this system, if there is one. Not every library that draws tells what
/// the window is.
pub fn of_the_system(
    window: Option<(RawDisplayHandle, RawWindowHandle)>,
    context: &Context,
) -> Option<Box<dyn DragOut>> {
    #[cfg(windows)]
    {
        let _ = (window, context);
        Some(Box::new(windows::System))
    }
    #[cfg(target_os = "linux")]
    match window {
        Some((RawDisplayHandle::Wayland(display), RawWindowHandle::Wayland(window))) => {
            // SAFETY: the window exists until the program drops what this function gives.
            let system = unsafe { wayland::System::new(display.display, window.surface, context) };
            Some(Box::new(system?))
        }
        // This is how the library for windows decides between both.
        None if ["WAYLAND_DISPLAY", "WAYLAND_SOCKET"]
            .iter()
            .any(|name| std::env::var_os(name).is_some_and(|value| !value.is_empty())) =>
        {
            None
        }
        _ => Some(Box::new(x11::System)),
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        let _ = (window, context);
        None
    }
}

/// Makes a window take files that other programs drop on it, if the library for
/// windows cannot do that itself.
pub fn take_files(context: &Context) {
    // There, it expects the address of the place where files are dropped, and gets
    // the place itself. This makes no difference only on 64-bit systems.
    #[cfg(windows)]
    if cfg!(target_arch = "x86") {
        windows::take_files(context);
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
    /// Where the pointer is if only the system knows it.
    place: Option<Pos2>,
    /// What the program below the pointer says about the files, if there is one.
    is_welcome: Option<bool>,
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
            dragging.place = None;
            dragging.is_welcome = None;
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

    /// What the window dragged is above it again, so many pixels from its corner.
    #[cfg(target_os = "linux")]
    fn moved(context: &Context, place: [f32; 2]) {
        let place = Pos2::from(place) / context.pixels_per_point();
        context.with_plugin(|dragging: &mut Self| dragging.place = Some(place));
        context.request_repaint();
    }

    /// Somebody else has decided whether files can be dropped there. `None` stands for
    /// this window.
    #[cfg(target_os = "linux")]
    fn asked(context: &Context, is_welcome: Option<bool>) {
        context.with_plugin(|dragging: &mut Self| dragging.is_welcome = is_welcome);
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
        if let Some(place) = self.place.take() {
            input.events.push(Event::PointerMoved(place));
        }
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

    fn output_hook(&mut self, output: &mut FullOutput) {
        // Outside of the window, the pointer still looks as this program wants.
        let icon = match self.is_welcome {
            Some(true) => CursorIcon::Copy,
            Some(false) => CursorIcon::NoDrop,
            None => return,
        };
        output.platform_output.cursor_icon = icon;
    }
}
