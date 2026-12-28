//! Windows and screens on X11, with a connection for this alone.

use super::{Desktop, Look, Screen};
use egui::{Rect, pos2, vec2};
use x11rb::{
    connection::Connection,
    errors::ReplyError,
    protocol::{
        randr::ConnectionExt as _,
        xproto::{Atom, AtomEnum, ConnectionExt as _, Window},
    },
    resource_manager,
    rust_connection::RustConnection,
};

x11rb::atom_manager! {
    Atoms: AtomsCookie {
        _NET_CLIENT_LIST,
        _NET_CURRENT_DESKTOP,
        _NET_FRAME_EXTENTS,
        _NET_WM_PID,
        _NET_WM_STATE,
        _NET_WM_STATE_HIDDEN,
        _NET_WM_STATE_MAXIMIZED_HORZ,
        _NET_WM_STATE_MAXIMIZED_VERT,
        _NET_WORKAREA,
    }
}

/// More windows than anybody has open.
const LIMIT: u32 = 4096;

pub struct System {
    connection: RustConnection,
    root: Window,
    atoms: Atoms,
    window: Option<Window>,
}

type Error = Box<dyn std::error::Error>;

impl System {
    pub fn new() -> Result<Self, Error> {
        let (connection, screen) = x11rb::connect(None)?;
        let atoms = Atoms::new(&connection)?.reply()?;
        Ok(Self {
            root: connection.setup().roots[screen].root,
            connection,
            atoms,
            window: None,
        })
    }

    fn numbers(&self, window: Window, name: Atom, kind: AtomEnum) -> Result<Vec<u32>, ReplyError> {
        let property = self
            .connection
            .get_property(false, window, name, kind, 0, LIMIT)?;
        let property = property.reply()?;
        Ok(property.value32().into_iter().flatten().collect())
    }

    /// The window of this program, if the window manager knows it.
    pub fn find(&self) -> Result<Option<Window>, ReplyError> {
        let own = [std::process::id()];
        for window in self.numbers(self.root, self.atoms._NET_CLIENT_LIST, AtomEnum::WINDOW)? {
            // It may be gone by now.
            let process = self.numbers(window, self.atoms._NET_WM_PID, AtomEnum::CARDINAL);
            if process.is_ok_and(|process| process == own) {
                return Ok(Some(window));
            }
        }
        Ok(None)
    }

    fn look_at(&self, window: Window) -> Result<Look, ReplyError> {
        let atoms = &self.atoms;
        let size = self.connection.get_geometry(window)?;
        let place = self
            .connection
            .translate_coordinates(window, self.root, 0, 0)?;
        let (size, place) = (size.reply()?, place.reply()?);
        let mut frame = Rect::from_min_size(
            pos2(place.dst_x.into(), place.dst_y.into()),
            vec2(size.width.into(), size.height.into()),
        );
        let extents = self.numbers(window, atoms._NET_FRAME_EXTENTS, AtomEnum::CARDINAL)?;
        if let [left, right, top, bottom] = extents[..] {
            frame.min -= vec2(left as f32, top as f32);
            frame.max += vec2(right as f32, bottom as f32);
        }
        let states = self.numbers(window, atoms._NET_WM_STATE, AtomEnum::ATOM)?;
        let is_maximized = states.contains(&atoms._NET_WM_STATE_MAXIMIZED_HORZ)
            && states.contains(&atoms._NET_WM_STATE_MAXIMIZED_VERT);
        Ok(Look {
            frame,
            corner: (!is_maximized).then_some(frame.min),
            is_maximized,
            is_minimized: states.contains(&atoms._NET_WM_STATE_HIDDEN),
        })
    }

    fn find_screens(&self) -> Result<Vec<Screen>, ReplyError> {
        let atoms = &self.atoms;
        // One place for all screens together, for each desktop.
        let areas = self.numbers(self.root, atoms._NET_WORKAREA, AtomEnum::CARDINAL)?;
        let desktop = self.numbers(self.root, atoms._NET_CURRENT_DESKTOP, AtomEnum::CARDINAL)?;
        let desktop = desktop.first().map_or(0, |index| *index as usize);
        let area = areas.chunks_exact(4).nth(desktop).map(|area| {
            let [x, y, width, height] = [0, 1, 2, 3].map(|index| area[index] as i32 as f32);
            Rect::from_min_size(pos2(x, y), vec2(width, height))
        });
        let database = resource_manager::new_from_default(&self.connection)?;
        let dots = database.get_value::<f32>("Xft.dpi", "").ok().flatten();
        let monitors = self.connection.randr_get_monitors(self.root, true)?;
        let screens = monitors.reply()?.monitors.into_iter().map(|monitor| {
            let whole = Rect::from_min_size(
                pos2(monitor.x.into(), monitor.y.into()),
                vec2(monitor.width.into(), monitor.height.into()),
            );
            let common = area.map_or(whole, |area| area.intersect(whole));
            let is_sensible = common.is_positive() && common.area() > whole.area() / 2.0;
            let millimeters = vec2(
                monitor.width_in_millimeters as f32,
                monitor.height_in_millimeters as f32,
            );
            Screen {
                whole,
                usable: if is_sensible { common } else { whole },
                scale: match dots {
                    Some(dots) if dots > 0.0 => dots / 96.0,
                    _ => scale(whole.size(), millimeters),
                },
            }
        });
        Ok(screens.collect())
    }
}

/// The same as the library for windows makes of the size of a screen.
fn scale(pixels: egui::Vec2, millimeters: egui::Vec2) -> f32 {
    let dots = ((pixels.x * pixels.y) / (millimeters.x * millimeters.y)).sqrt();
    let scale = (dots * 12.0 * 25.4 / 96.0).round() / 12.0;
    if scale.is_finite() && scale <= 20.0 {
        scale.max(1.0)
    } else {
        1.0
    }
}

impl Desktop for System {
    fn look(&mut self) -> Option<Look> {
        if let Some(look) = self.window.and_then(|window| self.look_at(window).ok()) {
            return Some(look);
        }
        self.window = self.find().ok().flatten();
        self.look_at(self.window?).ok()
    }

    fn screens(&self) -> Vec<Screen> {
        self.find_screens().unwrap_or_else(|error| {
            log::warn!("cannot ask for the screens: {error}");
            Vec::new()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dense_screens_have_a_scale() {
        // 24" with 1920x1200, 14" with 3840x2160, and one that tells nothing.
        assert_eq!(scale(vec2(1920.0, 1200.0), vec2(518.0, 324.0)), 1.0);
        assert!(scale(vec2(3840.0, 2160.0), vec2(309.0, 174.0)) > 3.0);
        assert_eq!(scale(vec2(1024.0, 768.0), vec2(0.0, 0.0)), 1.0);
    }
}
