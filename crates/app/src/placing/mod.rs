//! Where the window is, and where it comes back.
//!
//! Wayland neither tells nor lets programs choose. There, only the size comes back, and
//! whether the window is maximized.

#[cfg(windows)]
mod windows;
#[cfg(target_os = "linux")]
mod x11;

use crate::settings;
use egui::{Context, Pos2, Rect, Vec2, ViewportBuilder, ViewportCommand, pos2, vec2};
use std::time::{Duration, Instant};

/// Smaller windows have no room for two lists.
const LEAST: Vec2 = vec2(640.0, 400.0);
/// About as much is around a window: its title and its edges.
const FRAME: Vec2 = vec2(16.0, 40.0);
/// So much of a window may be outside. Windows has edges that nobody sees, and the frame is
/// only an estimate.
const EDGE: f32 = 16.0;
/// While nothing changes, nobody has to know sooner where the window is.
const STEP: Duration = Duration::from_millis(500);
/// The size may change a moment before the system says that the window is maximized.
const MOMENT: Duration = Duration::from_secs(1);

/// One of the screens. Places are in pixels, and start at the corner of the main screen.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Screen {
    pub whole: Rect,
    /// Without the bars of the system.
    pub usable: Rect,
    /// So many pixels are one unit for sizes.
    pub scale: f32,
}

impl Screen {
    /// What a window takes there.
    fn area(&self, corner: Pos2, size: Vec2) -> Rect {
        Rect::from_min_size(corner, (size + FRAME) * self.scale)
    }

    /// How much this is the screen of a window: the part of it that is there.
    fn nearness(&self, corner: Pos2, size: Vec2) -> f32 {
        let area = self.area(corner, size);
        match area.intersect(self.whole) {
            common if common.is_positive() => common.area() / area.area(),
            _ => -self.whole.distance_to_pos(area.center()),
        }
    }

    fn largest(&self) -> Vec2 {
        (self.usable.size() / self.scale - FRAME).max(Vec2::ZERO)
    }

    /// Brings a window to this screen, if it does not fit, with a smaller size.
    fn take(&self, corner: Pos2, size: Vec2) -> (Pos2, Vec2) {
        let size = size.min(self.largest());
        let last = self.usable.max - self.area(corner, size).size();
        let corner = corner.clamp(self.usable.min, last.max(self.usable.min));
        (corner.round(), size)
    }
}

fn home(corner: Pos2, size: Vec2, screens: &[Screen]) -> Option<&Screen> {
    let nearness = |screen: &&Screen| screen.nearness(corner, size);
    screens
        .iter()
        .max_by(|a, b| nearness(a).total_cmp(&nearness(b)))
}

/// Finds a place for a window that was somewhere else before. It stays there if everything
/// of it can be seen. The last value is the scale there.
fn fit(corner: Pos2, size: Vec2, screens: &[Screen]) -> Option<(Pos2, Vec2, f32)> {
    let home = home(corner, size, screens)?;
    let edge = EDGE * home.scale;
    let mut area = home.area(corner, size);
    area = area.with_min_x(area.left() + edge);
    area.max -= vec2(edge, edge);
    // Screens can show the same.
    let is_part = |index: usize, screen: &Screen| {
        let mut others = screens.iter().enumerate();
        others.any(|(other, large)| {
            let is_first = other < index || large.whole != screen.whole;
            other != index && is_first && large.whole.contains_rect(screen.whole)
        })
    };
    let own = screens
        .iter()
        .enumerate()
        .filter(|(index, screen)| !is_part(*index, screen));
    let seen = own.map(|(_, screen)| {
        let common = area.intersect(screen.whole);
        if common.is_positive() {
            common.area()
        } else {
            0.0
        }
    });
    let (corner, size) = match seen.sum::<f32>() >= 0.999 * area.area() {
        true => (corner, size),
        false => home.take(corner, size),
    };
    Some((corner, size, home.scale))
}

/// A window that was maximized on another screen than the one it was on before belongs to that
/// screen from now on.
fn follow_to(corner: Pos2, size: Vec2, maximized: Rect, screens: &[Screen]) -> Pos2 {
    let at = maximized.center();
    let here = screens.iter().find(|screen| screen.whole.contains(at));
    match (home(corner, size, screens), here) {
        (Some(home), Some(here)) if home != here => {
            let corner = here.usable.min + (corner - home.usable.min);
            here.take(corner, size).0
        }
        _ => corner,
    }
}

/// What the system knows about the window of this program.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Look {
    /// The window with its frame.
    pub frame: Rect,
    /// The corner that the window has if it is not maximized, if the system knows it.
    pub corner: Option<Pos2>,
    pub is_maximized: bool,
    pub is_minimized: bool,
}

/// Tells where the window is.
pub trait Desktop {
    fn look(&mut self) -> Option<Look>;
    fn screens(&self) -> Vec<Screen>;
}

/// Asks the system, if it answers such questions.
pub fn desktop() -> Option<Box<dyn Desktop>> {
    #[cfg(windows)]
    return Some(Box::new(windows::System));
    #[cfg(target_os = "linux")]
    {
        if crate::system::is_wayland() {
            return None;
        }
        match x11::System::new() {
            Ok(system) => Some(Box::new(system)),
            Err(error) => {
                log::warn!("cannot ask where the window is: {error}");
                None
            }
        }
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    None
}

/// The number that the system has for the window of this program, if there is one. Has to be
/// asked in the thread of the window.
pub fn window() -> Option<usize> {
    #[cfg(windows)]
    return windows::find().map(|window| window as usize);
    #[cfg(target_os = "linux")]
    {
        if crate::system::is_wayland() {
            return None;
        }
        let window = x11::System::new().ok()?.find().ok()??;
        usize::try_from(window).ok()
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    None
}

/// How the window opens.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Start {
    size: Vec2,
    corner: Option<Pos2>,
    /// What was assumed to know the corner in units of the system.
    scale: f32,
    is_maximized: bool,
}

impl Start {
    pub fn new(window: &settings::Window, screens: &[Screen]) -> Self {
        let mut start = Self {
            size: Vec2::from(window.size).max(LEAST),
            corner: None,
            scale: 1.0,
            is_maximized: window.maximized,
        };
        let corner = window.corner.map(|[x, y]| pos2(x as f32, y as f32));
        if let Some(corner) = corner
            && let Some((corner, size, scale)) = fit(corner, start.size, screens)
        {
            (start.corner, start.size, start.scale) = (Some(corner), size, scale);
        } else if let Some(largest) = screens.iter().map(Screen::largest).reduce(Vec2::max) {
            // The system chooses the place.
            start.size = start.size.min(largest);
        }
        start.size = start.size.max(LEAST);
        start
    }

    pub fn apply(&self, builder: ViewportBuilder) -> ViewportBuilder {
        let builder = builder
            .with_inner_size(self.size)
            .with_min_inner_size(LEAST)
            .with_maximized(self.is_maximized);
        match self.corner {
            Some(corner) => builder.with_position(corner / self.scale),
            None => builder,
        }
    }

    /// Puts right in the first frame what could not be known or done before.
    pub fn correct(&self, context: &Context) {
        let scale = context.native_pixels_per_point();
        let corner = self
            .corner
            // Only the window itself knows the real scale.
            .filter(|_| scale.is_some_and(|scale| scale != self.scale));
        if let Some(corner) = corner {
            let corner = corner / context.pixels_per_point();
            context.send_viewport_cmd(ViewportCommand::OuterPosition(corner));
        }
        // Window managers on X11 do not hear it as long as they do not show the window.
        let is_done = context.input(|input| input.viewport().maximized == Some(true));
        if self.is_maximized && (corner.is_some() || !is_done) {
            context.send_viewport_cmd(ViewportCommand::Maximized(true));
        }
    }
}

/// What the window has inside, in the units of the system. The zoom of the program makes it a
/// bit less exact.
fn size_of(context: &Context) -> Vec2 {
    (context.content_rect().size() * context.zoom_factor()).round()
}

/// Follows the window until the program ends, because most systems do not know where a
/// maximized window was before.
pub struct Follower {
    desktop: Option<Box<dyn Desktop>>,
    /// The window while it is not maximized.
    normal: Normal,
    /// The same, before it changed the last time.
    former: Normal,
    changed: Instant,
    looked: Option<Instant>,
    /// What the window has inside now.
    size: Vec2,
    is_maximized: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Normal {
    corner: Option<Pos2>,
    size: Vec2,
}

impl Follower {
    pub fn new(window: &settings::Window, desktop: Option<Box<dyn Desktop>>) -> Self {
        let normal = Normal {
            corner: window.corner.map(|[x, y]| pos2(x as f32, y as f32)),
            size: window.size.into(),
        };
        Self {
            desktop,
            normal,
            former: normal,
            changed: Instant::now(),
            looked: None,
            size: Vec2::ZERO,
            is_maximized: window.maximized,
        }
    }

    /// Has a look from time to time, and always if the size is another one.
    pub fn follow(&mut self, context: &Context) {
        let size = size_of(context);
        let is_new = |at: Instant| at.elapsed() < STEP;
        if size != self.size || !self.looked.is_some_and(is_new) {
            self.look(context, size);
        }
    }

    fn look(&mut self, context: &Context, size: Vec2) -> Option<Look> {
        let now = Instant::now();
        (self.size, self.looked) = (size, Some(now));
        let look = self.desktop.as_mut().and_then(|desktop| desktop.look());
        // Without an answer, at least the library for windows may know something.
        let look = look.unwrap_or_else(|| {
            context.input(|input| {
                let viewport = input.viewport();
                Look {
                    frame: Rect::NOTHING,
                    corner: None,
                    is_maximized: viewport.maximized == Some(true),
                    is_minimized: viewport.minimized == Some(true),
                }
            })
        });
        self.note(size, &look, now);
        Some(look)
    }

    fn note(&mut self, size: Vec2, look: &Look, now: Instant) {
        // It will be again what it was before.
        if look.is_minimized || size.min_elem() < 1.0 {
            return;
        }
        let is_recent = now.duration_since(self.changed) < MOMENT;
        if look.is_maximized {
            if !self.is_maximized && is_recent {
                self.normal = self.former;
            }
            self.normal.corner = look.corner.or(self.normal.corner);
        } else {
            let normal = Normal {
                corner: look.corner.or(self.normal.corner),
                size,
            };
            if normal != self.normal {
                if !is_recent {
                    self.former = self.normal;
                }
                (self.normal, self.changed) = (normal, now);
            }
        }
        self.is_maximized = look.is_maximized;
    }

    /// Writes down where the window is at the end.
    pub fn end(&mut self, context: &Context, window: &mut settings::Window) {
        let size = size_of(context);
        let look = self.look(context, size);
        let Normal { mut corner, size } = self.normal;
        if self.is_maximized
            && let (Some(at), Some(look), Some(desktop)) = (&mut corner, look, &self.desktop)
        {
            *at = follow_to(*at, size, look.frame, &desktop.screens());
        }
        window.corner = corner.map(|corner| [corner.x as i32, corner.y as i32]);
        window.size = size.into();
        window.maximized = self.is_maximized;
        // It belongs to a window that is gone after this.
        self.desktop = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A screen with a bar at its end.
    fn screen(x: f32, y: f32, width: f32, height: f32, scale: f32) -> Screen {
        let whole = Rect::from_min_size(pos2(x, y), vec2(width, height));
        Screen {
            whole,
            usable: whole.with_max_y(whole.bottom() - 40.0 * scale),
            scale,
        }
    }

    const SIZE: Vec2 = vec2(1200.0, 760.0);

    /// Finds a place for a window of the usual size.
    fn place(x: f32, y: f32, screens: &[Screen]) -> ((f32, f32), Vec2) {
        let (corner, size, _) = fit(pos2(x, y), SIZE, screens).unwrap();
        ((corner.x, corner.y), size)
    }

    #[test]
    fn a_window_that_can_be_seen_stays_where_it_was() {
        let screens = [
            screen(0.0, 0.0, 1920.0, 1080.0, 1.0),
            screen(-1600.0, 100.0, 1600.0, 900.0, 1.0),
            screen(1920.0, 0.0, 3840.0, 2160.0, 2.0),
        ];
        for corner in [
            (100.0, 100.0),
            // The invisible edges of a window at the side.
            (-8.0, 0.0),
            (-1500.0, 110.0),
            // On both screens.
            (-600.0, 150.0),
            (2000.0, 300.0),
        ] {
            assert_eq!(place(corner.0, corner.1, &screens), (corner, SIZE));
        }
        assert_eq!(fit(pos2(2000.0, 300.0), SIZE, &screens).unwrap().2, 2.0);
        assert_eq!(fit(pos2(0.0, 0.0), SIZE, &[]), None);
    }

    #[test]
    fn a_window_comes_back_from_a_screen_that_is_gone() {
        let large = screen(0.0, 0.0, 1920.0, 1080.0, 1.0);
        let right = [large];
        // 1216 x 800 with its frame.
        assert_eq!(place(2000.0, 100.0, &right), ((704.0, 100.0), SIZE));
        assert_eq!(place(-1500.0, -900.0, &right), ((0.0, 0.0), SIZE));
        // Only a part of it was on the other one.
        assert_eq!(place(1000.0, 100.0, &right), ((704.0, 100.0), SIZE));
        assert_eq!(place(100.0, 900.0, &right), ((100.0, 240.0), SIZE));
        assert_eq!(place(100.0, -20.0, &right), ((100.0, 0.0), SIZE));
        // There is a nearer one.
        let screens = [large, screen(1920.0, 0.0, 1920.0, 1080.0, 1.0)];
        assert_eq!(place(4000.0, 50.0, &screens), ((2624.0, 50.0), SIZE));
        // Two that show the same are not twice as large.
        assert_eq!(place(1000.0, 100.0, &[large, large]).0, (704.0, 100.0));
    }

    #[test]
    fn a_window_is_not_larger_than_its_screen() {
        let small = [screen(0.0, 0.0, 1280.0, 720.0, 1.0)];
        let (corner, size) = place(50.0, 50.0, &small);
        assert_eq!((corner, size), ((50.0, 0.0), vec2(1200.0, 640.0)));
        // The same pixels are less space with another scale.
        let dense = [screen(0.0, 0.0, 1920.0, 1080.0, 1.5)];
        let (corner, size) = place(700.0, 100.0, &dense);
        assert_eq!((corner, size), ((96.0, 0.0), vec2(1200.0, 640.0)));
    }

    #[test]
    fn a_window_without_a_place_fits_too() {
        let screens = [screen(0.0, 0.0, 1024.0, 768.0, 1.0)];
        let mut window = settings::Window::default();
        let start = Start::new(&window, &screens);
        assert_eq!((start.corner, start.size), (None, vec2(1008.0, 688.0)));
        // Nobody knows the screens.
        window.corner = Some([5000, 0]);
        let start = Start::new(&window, &[]);
        assert_eq!((start.corner, start.size), (None, window.size.into()));
        window.size = [1.0, f32::NAN];
        assert_eq!(Start::new(&window, &screens).size, LEAST);
    }

    #[test]
    fn a_maximized_window_belongs_to_the_screen_that_it_fills() {
        let screens = [
            screen(0.0, 0.0, 1920.0, 1080.0, 1.0),
            screen(1920.0, 0.0, 1920.0, 1080.0, 1.0),
        ];
        let corner = pos2(300.0, 50.0);
        let follow = |maximized| follow_to(corner, SIZE, maximized, &screens);
        assert_eq!(follow(screens[0].usable), corner);
        assert_eq!(follow(screens[1].usable), pos2(2220.0, 50.0));
        // The system said nothing.
        assert_eq!(follow(Rect::NOTHING), corner);
    }

    #[test]
    fn the_place_before_it_was_maximized_is_known() {
        let window = settings::Window::default();
        let mut follower = Follower::new(&window, None);
        let start = Instant::now();
        let mut note = |seconds: f32, size: [f32; 2], corner: Option<[f32; 2]>, state: &str| {
            let look = Look {
                frame: Rect::NOTHING,
                corner: corner.map(Pos2::from),
                is_maximized: state == "maximized",
                is_minimized: state == "minimized",
            };
            let now = start + Duration::from_secs_f32(seconds);
            follower.note(size.into(), &look, now);
            let Normal { corner, size } = follower.normal;
            let corner = corner.map(|corner| [corner.x, corner.y]);
            (corner, <[f32; 2]>::from(size), follower.is_maximized)
        };
        let (at, size, all) = ([10.0, 20.0], [800.0, 600.0], [1900.0, 1000.0]);
        assert_eq!(note(5.0, size, Some(at), ""), (Some(at), size, false));
        // The new size comes first, and the reason later.
        note(10.0, all, Some([0.0, 0.0]), "");
        let kept = (Some(at), size, true);
        assert_eq!(note(10.1, all, None, "maximized"), kept);
        assert_eq!(note(10.2, all, None, "maximized"), kept);
        assert_eq!(note(20.0, [0.0, 0.0], None, "minimized"), kept);
        assert_eq!(note(30.0, size, Some(at), ""), (Some(at), size, false));
        // Windows knows it by itself.
        let other = [30.0, 40.0];
        let (corner, ..) = note(40.0, all, Some(other), "maximized");
        assert_eq!(corner, Some(other));
    }
}
