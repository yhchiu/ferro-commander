//! Reads pictures from files that can be anywhere, as soon as there is room for them.

use super::{
    Picture, Plan,
    room::{AHEAD, Gone, Rank, Room, Taken, Urgency, room},
    svg::{Drawing, is_vector},
};
use crate::{
    format,
    i18n::{fill, t},
};
use ferro_vfs::{Result, VfsError};
use image::{ImageError, ImageResult};
use std::{io::Read, sync::Arc};

/// The first part of a file nearly always tells how large the picture is.
const START: u64 = 256 << 10;

pub enum Contents {
    Pixels(Picture),
    /// Can be drawn in any size.
    Drawing(Arc<Drawing>),
}

impl Contents {
    /// Drawings fill the space.
    pub fn picture(self, largest: u32) -> ImageResult<Picture> {
        match self {
            Self::Pixels(picture) => Ok(picture),
            Self::Drawing(drawing) => Picture::drawn(&drawing, largest, room().limit()),
        }
    }
}

/// What was read, and the room that it needs as long as it has its first size.
pub struct Loaded {
    pub contents: Contents,
    /// How large the file was.
    pub size: u64,
    _room: Taken,
}

/// Why there is no picture.
#[derive(Debug)]
pub enum Problem {
    File(VfsError),
    /// There is something wrong with what is in it.
    Broken(ImageError),
    TooLarge {
        size: Option<[u32; 2]>,
        /// How much it needs, and how much it can get
        memory: u64,
        limit: u64,
    },
    /// It would be too much for a picture that nobody looks at yet.
    TooEarly,
    /// Nobody wants it anymore.
    Gone,
}

impl From<VfsError> for Problem {
    fn from(error: VfsError) -> Self {
        Self::File(error)
    }
}

impl From<ImageError> for Problem {
    fn from(error: ImageError) -> Self {
        Self::Broken(error)
    }
}

impl From<Gone> for Problem {
    fn from(_: Gone) -> Self {
        Self::Gone
    }
}

impl From<Problem> for VfsError {
    fn from(problem: Problem) -> Self {
        match problem {
            Problem::File(error) => error,
            Problem::Broken(error) => Self::other(error.to_string()),
            Problem::TooLarge {
                size,
                memory,
                limit,
            } => {
                let (memory, limit) = (format::size(memory), format::size(limit));
                Self::other(match size {
                    Some([width, height]) => {
                        let values: [&dyn std::fmt::Display; 4] =
                            [&width, &height, &memory, &limit];
                        fill(t().picture_too_large, &values)
                    }
                    None => fill(t().file_too_large_for_picture, &[&memory, &limit]),
                })
            }
            Problem::TooEarly | Problem::Gone => Self::other("not needed"),
        }
    }
}

/// How somebody wants to have a picture.
pub struct Request<'a> {
    /// Its longest side does not have to be longer.
    pub largest: u32,
    pub urgency: &'a Urgency,
    /// At most so much memory, if it is less than there is.
    pub most: u64,
    /// Whether nobody wants it anymore.
    pub is_gone: &'a dyn Fn() -> bool,
}

/// Reads a picture. `open` gives the contents from the beginning on, sometimes twice, and
/// `size` is how large the file should be.
pub fn read<R: Read>(
    open: impl FnMut() -> Result<R>,
    size: u64,
    request: &Request,
) -> std::result::Result<Loaded, Problem> {
    read_in(room(), open, size, request)
}

fn read_in<R: Read>(
    room: &'static Room,
    mut open: impl FnMut() -> Result<R>,
    size: u64,
    request: &Request,
) -> std::result::Result<Loaded, Problem> {
    let limit = room.limit().min(request.most);
    let check = |plan: Option<Plan>, memory: u64| {
        if memory > limit {
            let size = plan.and_then(|plan| plan.size);
            return Err(Problem::TooLarge {
                size,
                memory,
                limit,
            });
        }
        match memory > AHEAD && request.urgency.is(Rank::Ahead) {
            true => Err(Problem::TooEarly),
            false => Ok(()),
        }
    };
    let broken = |error| Problem::File(VfsError::from(error));
    let mut plan: Option<Plan> = None;
    let mut taken: Option<Taken> = None;
    let mut size = size;
    loop {
        let mut file = open()?;
        let mut data = Vec::new();
        let start = file.by_ref().take(START).read_to_end(&mut data);
        start.map_err(broken)?;
        size = size.max(data.len() as u64);
        if plan.is_none() {
            plan = Plan::of(&data, request.largest, limit.saturating_sub(size)).ok();
        }
        let memory = size + plan.map_or(0, |plan| plan.memory);
        check(plan, memory)?;
        if taken.as_ref().is_none_or(|taken| taken.bytes() < memory) {
            taken = room.take_now(memory, request.urgency);
            if taken.is_none() {
                // A server does not have to wait with an open file, and what is there already
                // would need room.
                drop((file, data));
                taken = Some(room.take(memory, request.urgency, request.is_gone)?);
                continue;
            }
        }
        let mut taken_now = taken.take().expect("there is room");
        // Not more than twice as much for a moment, as it is without this.
        data.reserve_exact((size + 1 - data.len() as u64) as usize);
        file.take(limit).read_to_end(&mut data).map_err(broken)?;
        size = data.len() as u64;
        // What only the end of the file tells.
        let all = match plan {
            Some(plan) => plan,
            None => Plan::of(&data, request.largest, limit.saturating_sub(size))?,
        };
        plan = Some(all);
        let memory = size + all.memory;
        check(plan, memory)?;
        if memory > taken_now.bytes() && !taken_now.grow(memory) {
            drop((data, taken_now));
            taken = Some(room.take(memory, request.urgency, request.is_gone)?);
            continue;
        }
        if (request.is_gone)() {
            return Err(Problem::Gone);
        }
        let contents = match is_vector(&data) {
            true => Contents::Drawing(Drawing::read(&data)?.into()),
            false => Contents::Pixels(Picture::read(&data, all.largest, limit)?),
        };
        return Ok(Loaded {
            contents,
            size,
            _room: taken_now,
        });
    }
}

/// Waits until there is room for a drawing of this size.
pub fn room_for_drawing(
    side: u32,
    urgency: &Urgency,
    is_gone: &dyn Fn() -> bool,
) -> std::result::Result<Taken, Gone> {
    // Once as it is drawn, and once for the screen.
    let bytes = 8 * u64::from(side) * u64::from(side);
    room().take(bytes.min(room().limit()), urgency, is_gone)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::picture::tests::{bitmap, bitmap_header, jpeg};
    use image::{ImageFormat, RgbImage};
    use jpeg_encoder::SamplingFactor;
    use std::{
        io::Cursor,
        sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed},
        thread,
        time::{Duration, Instant},
    };

    fn room(limit: u64) -> &'static Room {
        Box::leak(Box::new(Room::new(limit)))
    }

    fn request(urgency: &Urgency, largest: u32) -> Request<'_> {
        Request {
            largest,
            urgency,
            most: u64::MAX,
            is_gone: &|| false,
        }
    }

    fn size(loaded: Loaded) -> [u32; 2] {
        loaded.contents.picture(100).unwrap().size
    }

    #[test]
    fn many_pictures_share_the_room() {
        // Each needs twice 18 MB, so there is room for two of them.
        let room = room(80 << 20);
        let data = bitmap(3000, 2000);
        let photo = RgbImage::from_pixel(5000, 4000, image::Rgb([20, 90, 200]));
        let photo = jpeg(&photo, SamplingFactor::F_1_1, false);
        let is_over = AtomicBool::new(false);
        let most = thread::scope(|scope| {
            let watch = scope.spawn(|| {
                let (mut most, start) = (0, Instant::now());
                while !is_over.load(Relaxed) && start.elapsed().as_secs() < 60 {
                    most = most.max(room.used());
                    thread::sleep(Duration::from_micros(200));
                }
                most
            });
            let small = Urgency::new(Rank::Small);
            let mut readers = Vec::new();
            for _ in 0..8 {
                let (data, small) = (&data, small.clone());
                readers.push(scope.spawn(move || {
                    let open = || Ok(Cursor::new(data));
                    let request = request(&small, 128);
                    let loaded = read_in(room, open, data.len() as u64, &request).unwrap();
                    assert_eq!(size(loaded), [3000, 2000]);
                }));
            }
            // The user looks at a large one meanwhile, which needs less in a smaller size.
            let shown = Urgency::new(Rank::Shown);
            let open = || Ok(Cursor::new(&photo));
            let request = request(&shown, 2000);
            let loaded = read_in(room, open, photo.len() as u64, &request).unwrap();
            assert_eq!(size(loaded), [5000, 4000]);
            readers
                .into_iter()
                .for_each(|reader| reader.join().unwrap());
            is_over.store(true, Relaxed);
            watch.join().unwrap()
        });
        assert!((70 << 20..=80 << 20).contains(&most), "{most}");
        assert_eq!(room.used(), 0);
    }

    /// Notes how many files are open.
    struct File<'a>(Cursor<&'a [u8]>, &'a AtomicU32);

    impl Read for File<'_> {
        fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
            self.0.read(buffer)
        }
    }

    impl Drop for File<'_> {
        fn drop(&mut self) {
            self.1.fetch_sub(1, Relaxed);
        }
    }

    #[test]
    fn files_are_closed_while_a_picture_waits() {
        let room = room(25 << 20);
        let urgency = Urgency::new(Rank::Shown);
        let data = bitmap(2000, 1500);
        let taken = room.take_now(15 << 20, &urgency).unwrap();
        let (now, all) = (AtomicU32::new(0), AtomicU32::new(0));
        let open = || {
            now.fetch_add(1, Relaxed);
            all.fetch_add(1, Relaxed);
            Ok(File(Cursor::new(&data), &now))
        };
        thread::scope(|scope| {
            let reader = scope.spawn(|| {
                let request = request(&urgency, 100);
                size(read_in(room, open, data.len() as u64, &request).unwrap())
            });
            while !room.is_waited_for() && !reader.is_finished() {
                thread::sleep(Duration::from_millis(1));
            }
            assert_eq!((now.load(Relaxed), all.load(Relaxed)), (0, 1));
            drop(taken);
            assert_eq!(reader.join().unwrap(), [2000, 1500]);
            assert_eq!((now.load(Relaxed), all.load(Relaxed)), (0, 2));
        });
    }

    #[test]
    fn the_size_can_be_at_the_end_of_a_file() {
        let mut data = Vec::new();
        let picture = RgbImage::from_pixel(1000, 800, image::Rgb([9, 8, 7]));
        let target = &mut Cursor::new(&mut data);
        picture.write_to(target, ImageFormat::Tiff).unwrap();
        assert!(Plan::of(&data[..START as usize], 100, u64::MAX).is_err());
        let urgency = Urgency::new(Rank::Ahead);
        let open = || Ok(Cursor::new(&data));
        // It is not even known how large the file is.
        for listed in [0, data.len() as u64] {
            let loaded = read_in(room(20 << 20), open, listed, &request(&urgency, 100));
            let loaded = loaded.unwrap();
            assert_eq!(loaded.size, data.len() as u64);
            assert_eq!(size(loaded), [1000, 800]);
        }
        let result = read_in(room(4 << 20), open, 0, &request(&urgency, 100)).err();
        let Some(Problem::TooLarge { size, .. }) = result else {
            panic!("{result:?}");
        };
        assert_eq!(size, Some([1000, 800]));
    }

    #[test]
    fn pictures_can_be_too_large() {
        let room = room(1 << 30);
        let read = |[width, height]: [i32; 2], rank: Rank| {
            let data = bitmap_header(width, height);
            let urgency = Urgency::new(rank);
            let request = request(&urgency, 8192);
            read_in(room, || Ok(Cursor::new(&data)), 1000, &request)
                .err()
                .unwrap()
        };
        let problem = read([30_000, 20_000], Rank::Shown);
        let text = VfsError::from(problem).to_string();
        for part in ["30000 × 20000", "1.85 GB", "1.00 GB"] {
            assert!(text.contains(part), "{text}");
        }
        let problem = read([7000, 7000], Rank::Ahead);
        assert!(matches!(problem, Problem::TooEarly), "{problem:?}");
        // There is room for this one, but nothing in the file.
        let problem = read([7000, 7000], Rank::Shown);
        assert!(matches!(problem, Problem::Broken(_)), "{problem:?}");
        // Files can be too large without a word about the picture.
        let urgency = Urgency::new(Rank::Shown);
        let open = || Ok(Cursor::new(b"II*\0"));
        let problem = read_in(room, open, 5 << 30, &request(&urgency, 100)).err();
        let text = VfsError::from(problem.unwrap()).to_string();
        assert!(text.contains("5.00 GB"), "{text}");
        assert_eq!(room.used(), 0);
    }

    #[test]
    fn nobody_waits_for_a_picture_that_is_not_needed() {
        let room = room(20 << 20);
        let urgency = Urgency::new(Rank::Shown);
        let _taken = room.take_now(20 << 20, &urgency).unwrap();
        let data = bitmap(1000, 800);
        // It looks more than once.
        let asked = AtomicU32::new(0);
        let request = Request {
            is_gone: &|| asked.fetch_add(1, Relaxed) == 2,
            ..request(&urgency, 100)
        };
        let problem = read_in(room, || Ok(Cursor::new(&data)), 0, &request).err();
        assert!(matches!(problem, Some(Problem::Gone)), "{problem:?}");
        assert!(!room.is_waited_for());
    }
}
