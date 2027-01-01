//! What a program needs while it works. The tests of the plugin for cloud drives use it too.

use std::{
    collections::HashMap,
    fs,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    process::id,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

/// Bytes, and the most at any moment except for the network, where it is the sum.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Usage {
    /// Of this program, with everything that it had before.
    pub memory: u64,
    /// Of the programs that it started, such as rclone.
    pub others: u64,
    /// Of the files in the folder for temporary files, also if they have no name anymore.
    pub temporary: u64,
    /// Inside this computer, where the servers of the tests are.
    pub network: u64,
    pub seconds: f64,
}

impl Usage {
    /// What is above the rows with [`Self::row`].
    pub fn heading() -> String {
        let size = size() >> 20;
        format!(
            "| Files of {size} MiB | Memory | Other programs | Temporary files | Network | Time |\n\
             |---|---|---|---|---|---|"
        )
    }

    pub fn row(&self, task: &str) -> String {
        let numbers = [self.memory, self.others, self.temporary, self.network];
        let [memory, others, temporary, network] = numbers.map(|bytes| bytes >> 20);
        let seconds = self.seconds;
        format!(
            "| {task} | {memory} MiB | {others} MiB | {temporary} MiB | {network} MiB | {seconds:.1} s |"
        )
    }
}

/// Looks at this program until the end.
pub struct Watch {
    start: Instant,
    network: u64,
    is_over: Arc<AtomicBool>,
    thread: JoinHandle<[u64; 2]>,
}

impl Watch {
    /// What is in `folder` already does not count.
    pub fn begin(folder: &Path) -> Self {
        let is_over = Arc::new(AtomicBool::default());
        let (folder, end) = (folder.to_owned(), is_over.clone());
        let before = in_folder(&folder);
        let thread = thread::spawn(move || {
            let [mut others, mut temporary] = [0; 2];
            loop {
                let is_last = end.load(Relaxed);
                others = others.max(programs(id()).skip(1).map(most_memory).sum());
                temporary = temporary.max(in_folder(&folder).saturating_sub(before));
                if is_last {
                    return [others, temporary];
                }
                thread::sleep(Duration::from_millis(20));
            }
        });
        // The most memory so far is forgotten.
        fs::write("/proc/self/clear_refs", "5").unwrap();
        Self {
            start: Instant::now(),
            network: network(),
            is_over,
            thread,
        }
    }

    pub fn end(self) -> Usage {
        let seconds = self.start.elapsed().as_secs_f64();
        let network = network() - self.network;
        self.is_over.store(true, Relaxed);
        let [others, temporary] = self.thread.join().unwrap();
        Usage {
            memory: most_memory(id()),
            others,
            temporary,
            network,
            seconds,
        }
    }
}

/// A program and those that it started. They can end at any time.
fn programs(program: u32) -> impl Iterator<Item = u32> {
    let mut all = vec![program];
    let mut next = 0;
    while let Some(program) = all.get(next) {
        next += 1;
        let threads = fs::read_dir(format!("/proc/{program}/task"));
        for thread in threads.into_iter().flatten().flatten() {
            let children = fs::read_to_string(thread.path().join("children"));
            let children = children.unwrap_or_default();
            all.extend(children.split_whitespace().flat_map(str::parse::<u32>));
        }
    }
    all.into_iter()
}

fn most_memory(program: u32) -> u64 {
    let status = fs::read_to_string(format!("/proc/{program}/status")).unwrap_or_default();
    let line = status.lines().find_map(|line| line.strip_prefix("VmHWM:"));
    let size = line.and_then(|line| line.split_whitespace().next()?.parse::<u64>().ok());
    size.unwrap_or(0) * 1024
}

fn in_folder(folder: &Path) -> u64 {
    fn look(path: PathBuf, files: &mut HashMap<(u64, u64), u64>) {
        let Ok(info) = fs::symlink_metadata(&path) else {
            return;
        };
        if info.is_dir() {
            let items = fs::read_dir(path).into_iter().flatten().flatten();
            items.for_each(|item| look(item.path(), files));
        } else {
            files.insert((info.dev(), info.ino()), info.blocks() * 512);
        }
    }
    let mut files = HashMap::new();
    look(folder.to_owned(), &mut files);
    // Most temporary files have no name. So nobody finds them in the folder.
    for program in programs(id()) {
        let open = fs::read_dir(format!("/proc/{program}/fd"));
        for file in open.into_iter().flatten().flatten().map(|file| file.path()) {
            let is_in_folder = fs::read_link(&file).is_ok_and(|place| place.starts_with(folder));
            if let Ok(info) = fs::metadata(file)
                && is_in_folder
            {
                files.insert((info.dev(), info.ino()), info.blocks() * 512);
            }
        }
    }
    files.values().sum()
}

/// Everything that programs on this computer have sent to each other so far.
fn network() -> u64 {
    let all = fs::read_to_string("/proc/net/dev").unwrap();
    let mut lines = all.lines();
    let line = lines.find_map(|line| line.trim_start().strip_prefix("lo:"));
    let received = line.and_then(|line| line.split_whitespace().next());
    received.map_or(0, |bytes| bytes.parse().unwrap())
}

/// How large the files are. `FERRO_TEST_SIZE` is a number of MiB.
pub fn size() -> u64 {
    let size = std::env::var("FERRO_TEST_SIZE");
    size.map_or(256, |size| size.parse::<u64>().unwrap()) << 20
}

/// What stands at the end of the files of [`write_log`], and nowhere else.
pub const LAST: &str = "this is the last line";

/// Writes lines that are all different, like those of a log, with [`LAST`] at the end. An
/// archive of them has less than half of the size.
pub fn write_log(path: &Path, size: u64) {
    use std::io::{BufWriter, Write};
    const WORDS: &str = "request accepted from client session opened closed user backup volume \
        disk warning temperature normal retry timeout cache flush write read block service";
    const BLOCK: usize = 1 << 20;
    /// Random letters in each line, after the numbers.
    const LETTERS: usize = 16;
    let words: Vec<_> = WORDS.split_whitespace().collect();
    let mut state = 1_u64;
    let mut random = |end: usize| {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        (state >> 33) as usize % end
    };
    let mut message = |length| {
        let words = (0..length).map(|_| words[random(words.len())]);
        words.collect::<Vec<_>>().join(" ")
    };
    let messages: Vec<_> = (0..100).map(|number| message(4 + number % 10)).collect();
    let (mut block, mut starts) = (Vec::new(), Vec::new());
    loop {
        let count = starts.len();
        let message = &messages[count % messages.len()];
        let line = format!("000000-{count:05} {:LETTERS$} {message}\n", "");
        if block.len() + line.len() > BLOCK {
            break;
        }
        starts.push(block.len());
        block.extend(line.as_bytes());
    }
    let end = block.len() - 1;
    block[end] = b' ';
    block.resize(BLOCK - 1, b'.');
    block.push(b'\n');

    let mut file = BufWriter::new(fs::File::create(path).unwrap());
    let count = size / BLOCK as u64;
    for number in 0..count {
        let number_text = format!("{number:06}");
        for start in &starts {
            block[*start..][..6].copy_from_slice(number_text.as_bytes());
            for letter in &mut block[start + 13..][..LETTERS] {
                *letter = b'A' + random(26) as u8;
            }
        }
        if number == count - 1 {
            let place = BLOCK - LAST.len() - 1;
            block[place - 1] = b'\n';
            block[place..BLOCK - 1].copy_from_slice(LAST.as_bytes());
        }
        file.write_all(&block).unwrap();
    }
    file.flush().unwrap();
}
