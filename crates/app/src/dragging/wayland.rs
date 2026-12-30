//! Dragging files on Wayland, to other programs and from them.
//!
//! The library for windows cannot do it. This uses the same connection to the desktop, but
//! asks for mouse and drag events of its own. The desktop wants to know which press of a
//! button has started it, and only the program that owns the window can start it.

use super::{DragOut, Dragging, End, uris};
use egui::Context;
use std::{
    ffi::c_void,
    fs::File,
    io::{PipeWriter, Read, Write},
    os::fd::{AsFd, AsRawFd},
    path::PathBuf,
    ptr::NonNull,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU32, Ordering},
    },
    thread::{self, JoinHandle},
};
use wayland_backend::client::{Backend, ObjectId};
use wayland_client::{
    Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum, event_created_child,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{
        wl_data_device::{self, WlDataDevice},
        wl_data_device_manager::{DndAction, WlDataDeviceManager},
        wl_data_offer::{self, WlDataOffer},
        wl_data_source::{self, WlDataSource},
        wl_pointer::{self, WlPointer},
        wl_registry::{self, WlRegistry},
        wl_seat::{self, WlSeat},
        wl_surface::WlSurface,
    },
};

/// More than any list of files needs.
const MAX_LIST: u64 = 64 << 20;

pub struct System {
    connection: Connection,
    surface: WlSurface,
    shared: Arc<Shared>,
    worker: Option<JoinHandle<()>>,
    /// The worker ends when this is closed.
    end: Option<PipeWriter>,
}

/// What the window and the worker both know.
#[derive(Default)]
struct Shared {
    /// The last press of a mouse button.
    press: AtomicU32,
    link: Mutex<Option<Link>>,
    /// What this window gives to others.
    own: Mutex<Option<Own>>,
}

/// What it takes to start dragging.
struct Link {
    manager: WlDataDeviceManager,
    device: WlDataDevice,
    queue: QueueHandle<Worker>,
}

struct Own {
    source: WlDataSource,
    files: Vec<PathBuf>,
}

impl System {
    /// # Safety
    /// Both the connection and the window must exist until this is dropped.
    pub unsafe fn new(
        display: NonNull<c_void>,
        surface: NonNull<c_void>,
        context: &Context,
    ) -> Option<Self> {
        // SAFETY: the caller knows that this is a connection which lives long enough.
        let backend = unsafe { Backend::from_foreign_display(display.as_ptr().cast()) };
        let connection = Connection::from_backend(backend);
        // SAFETY: the caller knows that this is a window.
        let id = unsafe { ObjectId::from_ptr(WlSurface::interface(), surface.as_ptr().cast()) };
        let surface = WlSurface::from_id(&connection, id.ok()?).ok()?;
        let shared = Arc::new(Shared::default());
        let (wait, end) = std::io::pipe().ok()?;
        let worker = Worker {
            surface: surface.clone(),
            shared: shared.clone(),
            context: context.clone(),
            pointer: None,
            above: None,
            clipboard: None,
        };
        let worker = {
            let connection = connection.clone();
            thread::spawn(move || {
                if let Err(error) = work(&connection, worker, &wait) {
                    log::warn!("cannot drag files to other programs: {error}");
                }
            })
        };
        Some(Self {
            connection,
            surface,
            shared,
            worker: Some(worker),
            end: Some(end),
        })
    }
}

impl Drop for System {
    fn drop(&mut self) {
        // Nobody may use the connection after this.
        drop(self.end.take());
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

impl DragOut for System {
    fn drag(&self, files: Vec<PathBuf>, _: &Context) {
        let link = lock(&self.shared.link);
        let Some(link) = &*link else { return };
        let source = link.manager.create_data_source(&link.queue, ());
        source.offer(uris::FORMAT.into());
        // Whoever takes files also moves them. Nothing is deleted here.
        source.set_actions(DndAction::Copy | DndAction::Move);
        let press = self.shared.press.load(Ordering::Relaxed);
        link.device
            .start_drag(Some(&source), &self.surface, None, press);
        *lock(&self.shared.own) = Some(Own { source, files });
        if let Err(error) = self.connection.flush() {
            log::warn!("Wayland: {error}");
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|broken| broken.into_inner())
}

/// Files that others have, or this window itself.
struct Offer {
    offer: WlDataOffer,
    is_above_window: bool,
    place: [f32; 2],
}

/// What is known about files before they are above the window.
#[derive(Default)]
struct Offered {
    has_files: AtomicBool,
    is_move: AtomicBool,
}

struct Worker {
    surface: WlSurface,
    shared: Arc<Shared>,
    context: Context,
    pointer: Option<WlPointer>,
    /// What is dragged across this window.
    above: Option<Offer>,
    /// Others also tell about the clipboard this way, which does not matter here.
    clipboard: Option<WlDataOffer>,
}

fn work(
    connection: &Connection,
    mut worker: Worker,
    end: &impl AsRawFd,
) -> Result<(), Box<dyn std::error::Error>> {
    let (globals, mut queue): (_, EventQueue<Worker>) = registry_queue_init(connection)?;
    let handle = queue.handle();
    // Before version 3, there was no way to say what happens to the files.
    let manager: WlDataDeviceManager = globals.bind(&handle, 3..=3, ())?;
    let seat: WlSeat = globals.bind(&handle, 1..=5, ())?;
    let device = manager.get_data_device(&seat, &handle, ());
    *lock(&worker.shared.link) = Some(Link {
        manager,
        device: device.clone(),
        queue: handle,
    });
    let shared = worker.shared.clone();
    let result = follow(connection, &mut worker, &mut queue, end);
    *lock(&shared.link) = None;
    device.release();
    let has_release = |pointer: &WlPointer| pointer.version() >= 3;
    if let Some(pointer) = worker.pointer.take().filter(has_release) {
        pointer.release();
    }
    if seat.version() >= 5 {
        seat.release();
    }
    let _ = connection.flush();
    result
}

/// Deals with events until the program ends.
fn follow(
    connection: &Connection,
    worker: &mut Worker,
    queue: &mut EventQueue<Worker>,
    end: &impl AsRawFd,
) -> Result<(), Box<dyn std::error::Error>> {
    loop {
        queue.dispatch_pending(worker)?;
        connection.flush()?;
        // There may be new events already.
        let Some(guard) = queue.prepare_read() else {
            continue;
        };
        let wait = |file: i32| libc::pollfd {
            fd: file,
            events: libc::POLLIN,
            revents: 0,
        };
        let mut files = [
            wait(guard.connection_fd().as_raw_fd()),
            wait(end.as_raw_fd()),
        ];
        // SAFETY: this is a list of two, and both files are open.
        let count = unsafe { libc::poll(files.as_mut_ptr(), 2, -1) };
        if count > 0 && files[1].revents != 0 {
            return Ok(());
        }
        if count > 0 {
            guard.read()?;
        }
    }
}

impl Worker {
    /// The place in pixels. The desktop does not count those, but what looks as large as
    /// one.
    fn place(&self, x: f64, y: f64) -> [f32; 2] {
        let scale = self.context.native_pixels_per_point().unwrap_or(1.0);
        [x as f32 * scale, y as f32 * scale]
    }

    fn is_own(&self) -> bool {
        lock(&self.shared.own).is_some()
    }

    /// What this window dragged is over, wherever it is now.
    fn ended(&self, end: End) {
        if let Some(own) = lock(&self.shared.own).take() {
            own.source.destroy();
            Dragging::ended(&self.context, end, own.files);
        }
    }

    fn enter(&mut self, serial: u32, offer: WlDataOffer, is_above_window: bool, place: [f32; 2]) {
        let has_files = offer
            .data::<Offered>()
            .is_some_and(|offered| offered.has_files.load(Ordering::Relaxed));
        if is_above_window && has_files {
            offer.accept(serial, Some(uris::FORMAT.into()));
            // Inside of the window, Shift moves files. For files of others, there is a
            // dialog that asks.
            let actions = match self.is_own() {
                true => DndAction::Copy | DndAction::Move,
                false => DndAction::Copy,
            };
            offer.set_actions(actions, DndAction::Copy);
        } else {
            offer.accept(serial, None);
        }
        self.above = Some(Offer {
            offer,
            is_above_window: is_above_window && has_files,
            place,
        });
        self.moved(place);
    }

    fn moved(&mut self, place: [f32; 2]) {
        let is_own = self.is_own();
        if let Some(above) = &mut self.above {
            above.place = place;
            match (above.is_above_window, is_own) {
                (true, true) => Dragging::moved(&self.context, place),
                (true, false) => Dragging::hover(&self.context, place),
                (false, _) => {}
            }
        }
    }

    fn dropped(&mut self, connection: &Connection) {
        let Some(Offer {
            offer,
            is_above_window: true,
            place,
        }) = self.above.take()
        else {
            return;
        };
        if self.is_own() {
            let offered = offer.data::<Offered>();
            let shift = offered.is_some_and(|offered| offered.is_move.load(Ordering::Relaxed));
            offer.finish();
            offer.destroy();
            return self.ended(End::Here { place, shift });
        }
        let Ok((read, write)) = std::io::pipe() else {
            Dragging::leave(&self.context);
            return offer.destroy();
        };
        offer.receive(uris::FORMAT.into(), write.as_fd());
        let _ = connection.flush();
        drop(write);
        // The other program may take its time.
        let (context, connection) = (self.context.clone(), connection.clone());
        thread::spawn(move || {
            let mut list = Vec::new();
            let is_read = read.take(MAX_LIST).read_to_end(&mut list).is_ok();
            let files = is_read.then(|| uris::read(&list));
            match files.filter(|files| !files.is_empty()) {
                Some(files) => Dragging::receive(&context, files, Some(place)),
                None => Dragging::leave(&context),
            }
            offer.finish();
            offer.destroy();
            let _ = connection.flush();
        });
    }
}

impl Dispatch<WlDataDevice, ()> for Worker {
    fn event(
        worker: &mut Self,
        _: &WlDataDevice,
        event: wl_data_device::Event,
        (): &(),
        connection: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_data_device::Event::Enter {
                serial,
                surface,
                x,
                y,
                id: Some(offer),
            } => {
                let place = worker.place(x, y);
                worker.enter(serial, offer, surface == worker.surface, place);
            }
            wl_data_device::Event::Motion { x, y, .. } => {
                let place = worker.place(x, y);
                worker.moved(place);
            }
            wl_data_device::Event::Leave => {
                if let Some(above) = worker.above.take() {
                    above.offer.destroy();
                    if above.is_above_window && !worker.is_own() {
                        Dragging::leave(&worker.context);
                    }
                }
            }
            wl_data_device::Event::Drop => worker.dropped(connection),
            wl_data_device::Event::Selection { id } => {
                if let Some(old) = std::mem::replace(&mut worker.clipboard, id) {
                    old.destroy();
                }
            }
            _ => {}
        }
    }

    event_created_child!(Worker, WlDataDevice, [
        wl_data_device::EVT_DATA_OFFER_OPCODE => (WlDataOffer, Offered::default()),
    ]);
}

impl Dispatch<WlDataOffer, Offered> for Worker {
    fn event(
        _: &mut Self,
        _: &WlDataOffer,
        event: wl_data_offer::Event,
        offered: &Offered,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_data_offer::Event::Offer { mime_type } if mime_type == uris::FORMAT => {
                offered.has_files.store(true, Ordering::Relaxed);
            }
            wl_data_offer::Event::Action { dnd_action } => {
                let is_move = dnd_action == WEnum::Value(DndAction::Move);
                offered.is_move.store(is_move, Ordering::Relaxed);
            }
            _ => {}
        }
    }
}

impl Dispatch<WlDataSource, ()> for Worker {
    fn event(
        worker: &mut Self,
        source: &WlDataSource,
        event: wl_data_source::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_data_source::Event::Send { mime_type, fd } if mime_type == uris::FORMAT => {
                let own = lock(&worker.shared.own);
                let Some(own) = own.as_ref().filter(|own| own.source == *source) else {
                    return;
                };
                let list = uris::write(&own.files);
                // The other program may read it slowly, or never.
                thread::spawn(move || File::from(fd).write_all(list.as_bytes()));
            }
            wl_data_source::Event::Cancelled | wl_data_source::Event::DndFinished => {
                let is_current = {
                    let own = lock(&worker.shared.own);
                    own.as_ref().is_some_and(|own| own.source == *source)
                };
                if is_current {
                    worker.ended(End::Elsewhere);
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<WlSeat, ()> for Worker {
    fn event(
        worker: &mut Self,
        seat: &WlSeat,
        event: wl_seat::Event,
        (): &(),
        _: &Connection,
        queue: &QueueHandle<Self>,
    ) {
        if let wl_seat::Event::Capabilities {
            capabilities: WEnum::Value(capabilities),
        } = event
        {
            let has_pointer = capabilities.contains(wl_seat::Capability::Pointer);
            if has_pointer && worker.pointer.is_none() {
                worker.pointer = Some(seat.get_pointer(queue, ()));
            } else if !has_pointer
                && let Some(pointer) = worker.pointer.take()
                && pointer.version() >= 3
            {
                pointer.release();
            }
        }
    }
}

impl Dispatch<WlPointer, ()> for Worker {
    fn event(
        worker: &mut Self,
        _: &WlPointer,
        event: wl_pointer::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_pointer::Event::Button {
            serial,
            state: WEnum::Value(wl_pointer::ButtonState::Pressed),
            ..
        } = event
        {
            worker.shared.press.store(serial, Ordering::Relaxed);
        }
    }
}

impl Dispatch<WlDataDeviceManager, ()> for Worker {
    fn event(
        _: &mut Self,
        _: &WlDataDeviceManager,
        _: <WlDataDeviceManager as Proxy>::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<WlRegistry, GlobalListContents> for Worker {
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}
