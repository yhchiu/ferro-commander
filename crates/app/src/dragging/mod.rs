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
    Context, CursorIcon, DragAndDrop, DroppedFile, Event, FullOutput, Modifiers, PointerButton,
    Pos2, RawInput, Ui,
};
use raw_window_handle::{RawDisplayHandle, RawWindowHandle};
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

/// Files that the user drags across the window.
#[derive(Debug, PartialEq)]
pub enum Dragged {
    /// What is marked on this side.
    Side(usize),
    /// From another program. Which ones is known when they are dropped.
    Others(Vec<PathBuf>),
}

impl Dragged {
    fn is_from_others(context: &Context) -> bool {
        DragAndDrop::payload(context).is_some_and(|dragged| matches!(*dragged, Self::Others(_)))
    }
}

/// How often to ask for the mouse.
const STEP: Duration = Duration::from_millis(30);

/// Tells where the mouse is, so many pixels from the corner of the window.
pub type Pointer = Box<dyn FnMut() -> Option<[f32; 2]> + Send + Sync>;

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
        None if crate::system::is_wayland() => None,
        _ => Some(Box::new(x11::System)),
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        let _ = (window, context);
        None
    }
}

/// Asks for the mouse while other programs drag files. The library for windows hears
/// nothing of it then. `None` where files come together with their place.
pub fn pointer(window: Option<(RawDisplayHandle, RawWindowHandle)>) -> Option<Pointer> {
    #[cfg(target_os = "linux")]
    {
        let window = match window {
            Some((_, RawWindowHandle::Xlib(window))) => u32::try_from(window.window).ok(),
            Some((_, RawWindowHandle::Xcb(window))) => Some(window.window.get()),
            Some(_) => return None,
            None if crate::system::is_wayland() => return None,
            None => None,
        };
        Some(x11::pointer(window))
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = window;
        None
    }
}

/// Makes a window take files that other programs drop on it, together with their
/// place. The library for windows does not tell that, and it also cannot take files on
/// 32-bit systems.
pub fn take_files(context: &Context) {
    #[cfg(windows)]
    windows::take_files(context);
    #[cfg(not(windows))]
    let _ = context;
}

/// Tells egui what only the system knows about dragging.
#[derive(Default)]
pub struct Dragging {
    ended: Option<Ended>,
    outside: Option<Outside>,
    pointer: Option<Pointer>,
    /// Whether the library for windows knows of files above the window.
    was_above: bool,
    /// Pixels in one point.
    scale: f32,
    /// Where the pointer is if only the system knows it.
    place: Option<Pos2>,
    /// What the program below the pointer says about the files, if there is one.
    is_welcome: Option<bool>,
}

/// What another program does with files.
#[derive(Debug, PartialEq)]
enum Outside {
    /// It drags them across the window.
    Above(Pos2),
    /// Not every system tells where.
    Dropped(Vec<PathBuf>, Option<Pos2>),
    /// It has dragged them out of the window.
    Gone,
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
    pub fn install(context: &Context, pointer: Option<Pointer>) {
        context.add_plugin(Self {
            pointer,
            scale: context.pixels_per_point(),
            ..Self::default()
        });
    }

    fn update(context: &Context, change: impl FnOnce(&mut Self)) {
        context.with_plugin(change);
        context.request_repaint();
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
        Self::update(context, |dragging| {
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
    }

    /// What the window dragged is above it again, so many pixels from its corner.
    #[cfg(target_os = "linux")]
    fn moved(context: &Context, place: [f32; 2]) {
        let place = Pos2::from(place) / context.pixels_per_point();
        Self::update(context, |dragging| dragging.place = Some(place));
    }

    /// Somebody else has decided whether files can be dropped there. `None` stands for
    /// this window.
    #[cfg(target_os = "linux")]
    fn asked(context: &Context, is_welcome: Option<bool>) {
        Self::update(context, |dragging| dragging.is_welcome = is_welcome);
    }

    /// Another program drags files across this window, so many pixels from its corner.
    pub fn hover(context: &Context, place: [f32; 2]) {
        let place = Pos2::from(place) / context.pixels_per_point();
        Self::update(context, |dragging| {
            dragging.outside = Some(Outside::Above(place));
        });
    }

    /// It goes on elsewhere.
    pub fn leave(context: &Context) {
        Self::update(context, |dragging| {
            dragging.outside = Some(Outside::Gone);
        });
    }

    /// It has dropped the files.
    pub fn receive(context: &Context, files: Vec<PathBuf>, place: Option<[f32; 2]>) {
        let place = place.map(|place| Pos2::from(place) / context.pixels_per_point());
        Self::update(context, |dragging| {
            dragging.outside = Some(Outside::Dropped(files, place));
        });
    }

    /// The library for windows tells about files, but not where they are.
    fn follow(&mut self, input: &mut RawInput) {
        let is_dropped = !input.dropped_files.is_empty();
        let is_above = !input.hovered_files.is_empty();
        let was_above = std::mem::replace(&mut self.was_above, is_above);
        let place = self.pointer.as_mut().filter(|_| is_dropped || is_above);
        let place = place.and_then(|pointer| Some(Pos2::from(pointer()?) / self.scale));
        if is_dropped {
            let files = input.dropped_files.drain(..);
            let files = files.filter_map(|file| file.path).collect();
            self.outside = Some(Outside::Dropped(files, place));
        } else if let Some(place) = place {
            self.outside = Some(Outside::Above(place));
        } else if was_above {
            self.outside = Some(Outside::Gone);
        }
    }
}

fn release(pos: Pos2, modifiers: Modifiers) -> Event {
    Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed: false,
        modifiers,
    }
}

impl egui::Plugin for Dragging {
    fn debug_name(&self) -> &'static str {
        "dragging"
    }

    fn input_hook(&mut self, input: &mut RawInput) {
        self.follow(input);
        if let Some(place) = self.place.take() {
            input.events.push(Event::PointerMoved(place));
        }
        if let Some(ended) = &self.ended {
            // The window also takes files of its own as if they were from outside. For
            // it, they are what it was dragging all the time.
            self.outside.take_if(|outside| match outside {
                Outside::Dropped(files, _) => files.iter().all(|file| ended.files.contains(file)),
                _ => !ended.is_told,
            });
        }
        match &mut self.outside {
            // Told again and again, so that nothing believes that the mouse rests.
            Some(Outside::Above(place)) => input.events.push(Event::PointerMoved(*place)),
            Some(Outside::Dropped(_, Some(place))) => {
                // This releases what was never pressed, so it cannot be a click.
                let release = release(*place, Modifiers::NONE);
                input.events.extend([Event::PointerMoved(*place), release]);
            }
            Some(Outside::Dropped(files, None)) => {
                let files = files.drain(..).map(|path| DroppedFile {
                    path: Some(path),
                    ..Default::default()
                });
                input.dropped_files.extend(files);
                self.outside = None;
            }
            Some(Outside::Gone) => input.events.push(Event::PointerGone),
            None => {}
        }
        let Some(ended) = &mut self.ended else { return };
        if !std::mem::replace(&mut ended.is_told, true) {
            let modifiers = Modifiers {
                shift: ended.shift,
                ..input.modifiers
            };
            input.modifiers = modifiers;
            let events = match ended.place {
                Some(place) => [Event::PointerMoved(place), release(place, modifiers)],
                None => [
                    release(Pos2::new(-1.0, -1.0), modifiers),
                    Event::PointerGone,
                ],
            };
            input.events.splice(0..0, events);
        }
        if Instant::now() > ended.until {
            self.ended = None;
        }
    }

    fn on_begin_pass(&mut self, ui: &mut Ui) {
        let context = ui.ctx();
        self.scale = context.pixels_per_point();
        if self.outside == Some(Outside::Gone) && Dragged::is_from_others(context) {
            DragAndDrop::clear_payload(context);
        }
        if let Some(Outside::Above(_)) = self.outside {
            DragAndDrop::set_payload(context, Dragged::Others(Vec::new()));
            if self.was_above {
                // Nobody says when it moves.
                context.request_repaint_after(STEP);
            }
        } else if let Some(Outside::Dropped(files, _)) = self.outside.take() {
            DragAndDrop::set_payload(context, Dragged::Others(files));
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
