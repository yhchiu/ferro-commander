//! Dragging files to other programs on X11, as the protocol XDND says:
//! <https://www.freedesktop.org/wiki/Specifications/XDND/>.
//!
//! The library for windows has no part in this. It still hears of the pointer and that the
//! button was released, so everything here happens on the side, with a connection of its own.

use super::{DragOut, Dragging, Pointer, uris};
use egui::Context;
use std::{
    path::PathBuf,
    thread,
    time::{Duration, Instant},
};
use x11rb::{
    COPY_DEPTH_FROM_PARENT, COPY_FROM_PARENT, CURRENT_TIME, NONE,
    connection::{Connection, RequestConnection},
    errors::{ReplyError, ReplyOrIdError},
    protocol::{
        Event,
        xproto::{
            Atom, AtomEnum, ClientMessageEvent, ConnectionExt, CreateWindowAux, EventMask,
            KeyButMask, PropMode, SELECTION_NOTIFY_EVENT, SelectionNotifyEvent,
            SelectionRequestEvent, Window, WindowClass,
        },
    },
    rust_connection::RustConnection,
    wrapper::ConnectionExt as _,
};

/// How often to look where the pointer is.
const STEP: Duration = Duration::from_millis(15);
/// How long others may think about where the pointer is.
const TIME_TO_ANSWER: Duration = Duration::from_secs(2);
/// How long others may take until they have the list of files.
const TIME_TO_FINISH: Duration = Duration::from_secs(30);
/// The newest version of the protocol.
const VERSION: u32 = 5;
/// The code of the Escape key.
const ESCAPE: u32 = 0xFF1B;
/// More than there are windows inside of each other.
const DEPTH: usize = 32;

x11rb::atom_manager! {
    Atoms: AtomsCookie {
        XdndActionCopy,
        XdndActionMove,
        XdndAware,
        XdndDrop,
        XdndEnter,
        XdndFinished,
        XdndLeave,
        XdndPosition,
        XdndProxy,
        XdndSelection,
        XdndStatus,
        _NET_WM_PID,
        TARGETS,
        FILES: uris::FORMAT.as_bytes(),
    }
}

pub struct System;

impl DragOut for System {
    fn drag(&self, files: Vec<PathBuf>, context: &Context) {
        let context = context.clone();
        thread::spawn(move || {
            let result = Drag::new(&files, context.clone()).and_then(|mut drag| drag.run());
            if let Err(error) = result {
                log::warn!("cannot drag files to other programs: {error}");
            }
            Dragging::asked(&context, None);
        });
    }
}

/// Where the pointer is in a window. If nobody has told which one it is, the window manager
/// may know it.
pub fn pointer(window: Option<Window>) -> Pointer {
    let mut known = None;
    Box::new(move || {
        if known.is_none() {
            let window = window.or_else(|| crate::placing::window()?.try_into().ok())?;
            known = Some((x11rb::connect(None).ok()?.0, window));
        }
        let (connection, window) = known.as_ref()?;
        let place = connection.query_pointer(*window).ok()?.reply().ok()?;
        Some([place.win_x.into(), place.win_y.into()])
    })
}

type Result<T, E = ReplyOrIdError> = std::result::Result<T, E>;

struct Drag {
    connection: RustConnection,
    root: Window,
    /// Stands for this program. Nobody sees it.
    source: Window,
    atoms: Atoms,
    files: String,
    escape: Vec<u8>,
    target: Option<Target>,
    context: Context,
}

/// A window that knows the protocol.
#[derive(Clone, Copy)]
struct Target {
    window: Window,
    /// Who gets the messages for it.
    proxy: Window,
    version: u32,
    is_welcome: bool,
    /// Since when there was no answer.
    waits_since: Option<Instant>,
    /// Where it believes the pointer to be, and what would happen to the files.
    told: Option<(i16, i16, Atom)>,
    is_finished: bool,
}

impl Drag {
    fn new(files: &[PathBuf], context: Context) -> Result<Self> {
        let (connection, screen) = match x11rb::connect(None) {
            Ok(connected) => connected,
            Err(error) => {
                log::warn!("X11: {error}");
                return Err(x11rb::errors::ConnectionError::UnknownError.into());
            }
        };
        let root = connection.setup().roots[screen].root;
        let atoms = Atoms::new(&connection)?.reply()?;
        let source = connection.generate_id()?;
        connection.create_window(
            COPY_DEPTH_FROM_PARENT,
            source,
            root,
            -1,
            -1,
            1,
            1,
            0,
            WindowClass::INPUT_ONLY,
            COPY_FROM_PARENT,
            &CreateWindowAux::new(),
        )?;
        connection.set_selection_owner(source, atoms.XdndSelection, CURRENT_TIME)?;
        let (first, last) = (
            connection.setup().min_keycode,
            connection.setup().max_keycode,
        );
        let keys = connection.get_keyboard_mapping(first, last - first + 1)?;
        let keys = keys.reply()?;
        let codes = keys.keysyms.chunks(keys.keysyms_per_keycode.into());
        let codes = (first..=last).zip(codes);
        let escape = codes.filter(|(_, codes)| codes.contains(&ESCAPE));
        Ok(Self {
            escape: escape.map(|(key, _)| key).collect(),
            files: uris::write(files),
            target: None,
            connection,
            root,
            source,
            atoms,
            context,
        })
    }

    /// Follows the pointer until the button is released.
    fn run(&mut self) -> Result<()> {
        loop {
            let pointer = self.connection.query_pointer(self.root)?.reply()?;
            self.answer()?;
            if !pointer.mask.contains(KeyButMask::BUTTON1) {
                return self.drop();
            }
            if self.is_cancelled()? {
                return self.leave();
            }
            let start = match pointer.child {
                NONE => self.root,
                child => child,
            };
            let below = skip_lost(self.find_target(start))?;
            if below.map(|target| target.window) != self.target.map(|target| target.window) {
                self.leave()?;
                self.enter(below)?;
            }
            let action = match pointer.mask.contains(KeyButMask::SHIFT) {
                true => self.atoms.XdndActionMove,
                false => self.atoms.XdndActionCopy,
            };
            self.point_to(pointer.root_x, pointer.root_y, action)?;
            self.connection.flush()?;
            thread::sleep(STEP);
        }
    }

    fn is_cancelled(&self) -> Result<bool> {
        let keys = self.connection.query_keymap()?.reply()?.keys;
        let is_down = |key: &u8| keys[usize::from(key / 8)] & (1 << (key % 8)) != 0;
        Ok(self.escape.iter().any(is_down))
    }

    /// Looks for a window that takes files, from the outside to the inside.
    fn find_target(&self, mut window: Window) -> Result<Option<Target>, ReplyError> {
        for _ in 0..DEPTH {
            let process = self.number(window, self.atoms._NET_WM_PID, AtomEnum::CARDINAL)?;
            // The window itself knows what it is dragging.
            if window == NONE || process == Some(std::process::id()) {
                return Ok(None);
            }
            let proxy = self.number(window, self.atoms.XdndProxy, AtomEnum::WINDOW)?;
            let proxy = match proxy {
                // It may be left over from a program that is gone.
                Some(proxy) => {
                    let own = self.number(proxy, self.atoms.XdndProxy, AtomEnum::WINDOW);
                    let is_there = skip_lost(own)? == Some(proxy);
                    if is_there { proxy } else { window }
                }
                None => window,
            };
            let version = self.number(proxy, self.atoms.XdndAware, AtomEnum::ATOM)?;
            if let Some(version) = version.filter(|version| *version >= 3) {
                return Ok(Some(Target {
                    window,
                    proxy,
                    version: version.min(VERSION),
                    is_welcome: false,
                    waits_since: None,
                    told: None,
                    is_finished: false,
                }));
            }
            window = self.connection.query_pointer(window)?.reply()?.child;
        }
        Ok(None)
    }

    fn number(
        &self,
        window: Window,
        property: Atom,
        kind: AtomEnum,
    ) -> Result<Option<u32>, ReplyError> {
        if window == NONE {
            return Ok(None);
        }
        let property = self
            .connection
            .get_property(false, window, property, kind, 0, 1)?;
        let value = property.reply()?;
        Ok(value.value32().and_then(|mut values| values.next()))
    }

    fn tell(&self, target: &Target, message: Atom, data: [u32; 4]) -> Result<()> {
        let [a, b, c, d] = data;
        let event = ClientMessageEvent::new(32, target.window, message, [self.source, a, b, c, d]);
        self.connection
            .send_event(false, target.proxy, EventMask::NO_EVENT, event)?;
        Ok(())
    }

    fn enter(&mut self, target: Option<Target>) -> Result<()> {
        self.target = target;
        if let Some(target) = target {
            let formats = [target.version << 24, self.atoms.FILES, NONE, NONE];
            self.tell(&target, self.atoms.XdndEnter, formats)?;
        }
        Dragging::asked(&self.context, target.map(|target| target.is_welcome));
        Ok(())
    }

    fn leave(&mut self) -> Result<()> {
        if let Some(target) = self.target.take() {
            self.tell(&target, self.atoms.XdndLeave, [0; 4])?;
            self.connection.flush()?;
        }
        Ok(())
    }

    /// Tells the window below the pointer where that is, but not before it has answered
    /// the last time.
    fn point_to(&mut self, x: i16, y: i16, action: Atom) -> Result<()> {
        let Some(mut target) = self.target else {
            return Ok(());
        };
        let is_waiting = target
            .waits_since
            .is_some_and(|since| since.elapsed() < TIME_TO_ANSWER);
        if is_waiting || target.told == Some((x, y, action)) {
            return Ok(());
        }
        let place = u32::from(x as u16) << 16 | u32::from(y as u16);
        self.tell(
            &target,
            self.atoms.XdndPosition,
            [0, place, CURRENT_TIME, action],
        )?;
        target.told = Some((x, y, action));
        target.waits_since = Some(Instant::now());
        self.target = Some(target);
        Ok(())
    }

    /// Lets the window below the pointer have the files if it wants them.
    fn drop(&mut self) -> Result<()> {
        self.wait(TIME_TO_ANSWER, |target| target.waits_since.is_none())?;
        let Some(target) = self.target.filter(|target| target.is_welcome) else {
            return self.leave();
        };
        self.tell(&target, self.atoms.XdndDrop, [0, CURRENT_TIME, 0, 0])?;
        self.connection.flush()?;
        // It asks for the list of files before it is finished.
        self.wait(TIME_TO_FINISH, |target| target.is_finished)
    }

    fn wait(&mut self, limit: Duration, is_enough: impl Fn(&Target) -> bool) -> Result<()> {
        let start = Instant::now();
        while start.elapsed() < limit && !self.target.as_ref().is_none_or(&is_enough) {
            self.answer()?;
            self.connection.flush()?;
            thread::sleep(STEP);
        }
        Ok(())
    }

    /// Deals with what others have said in the meantime.
    fn answer(&mut self) -> Result<()> {
        while let Some(event) = self.connection.poll_for_event()? {
            match event {
                Event::ClientMessage(message) => {
                    let data = message.data.as_data32();
                    let Some(target) = &mut self.target else {
                        continue;
                    };
                    if data[0] != target.window && data[0] != target.proxy {
                        continue;
                    }
                    if message.type_ == self.atoms.XdndStatus {
                        target.waits_since = None;
                        let is_welcome = data[1] & 1 != 0;
                        if std::mem::replace(&mut target.is_welcome, is_welcome) != is_welcome {
                            Dragging::asked(&self.context, Some(is_welcome));
                        }
                    } else if message.type_ == self.atoms.XdndFinished {
                        target.is_finished = true;
                    }
                }
                Event::SelectionRequest(request) => self.give(&request)?,
                // Windows can be closed at any time.
                _ => {}
            }
        }
        Ok(())
    }

    /// Gives somebody the list of files, or the list of formats.
    fn give(&self, request: &SelectionRequestEvent) -> Result<()> {
        let property = match request.property {
            NONE => request.target,
            property => property,
        };
        let (mode, window) = (PropMode::REPLACE, request.requestor);
        let is_known = if request.target == self.atoms.FILES
            && self.files.len() < self.connection.maximum_request_bytes() / 2
        {
            let data = self.files.as_bytes();
            self.connection
                .change_property8(mode, window, property, self.atoms.FILES, data)?;
            true
        } else if request.target == self.atoms.TARGETS {
            let formats = [self.atoms.TARGETS, self.atoms.FILES];
            self.connection
                .change_property32(mode, window, property, AtomEnum::ATOM, &formats)?;
            true
        } else {
            false
        };
        let answer = SelectionNotifyEvent {
            response_type: SELECTION_NOTIFY_EVENT,
            sequence: 0,
            time: request.time,
            requestor: request.requestor,
            selection: request.selection,
            target: request.target,
            property: if is_known { property } else { NONE },
        };
        self.connection
            .send_event(false, window, EventMask::NO_EVENT, answer)?;
        Ok(())
    }
}

/// Windows can be closed while somebody looks at them.
fn skip_lost<T>(result: Result<Option<T>, ReplyError>) -> Result<Option<T>, ReplyError> {
    match result {
        Err(ReplyError::X11Error(_)) => Ok(None),
        result => result,
    }
}
