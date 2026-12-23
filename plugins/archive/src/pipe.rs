//! Turns something that writes into something that can be read.

use std::{
    io::{self, Read, Write},
    panic::{AssertUnwindSafe, catch_unwind},
    sync::mpsc::{Receiver, SyncSender, sync_channel},
};

/// Pieces that may wait for the reader, and how large they are.
const WAITING: usize = 4;
const PIECE: usize = 64 << 10;

/// Runs `work` on a thread of its own, and returns what it writes. Once the reader is
/// dropped, writing fails.
pub fn read_from(
    work: impl FnOnce(&mut dyn Write) -> io::Result<()> + Send + 'static,
) -> io::Result<impl Read + Send> {
    let (sender, receiver) = sync_channel(WAITING);
    let run = move || {
        let mut writer = Writer {
            sender,
            piece: Vec::with_capacity(PIECE),
        };
        let result = catch_unwind(AssertUnwindSafe(|| {
            work(&mut writer).and_then(|()| writer.flush())
        }));
        let result =
            result.unwrap_or_else(|_| Err(io::Error::other("the data could not be understood")));
        // This fails if nobody listens anymore.
        let _ = writer.sender.send(result.map(|()| Vec::new()));
    };
    std::thread::Builder::new()
        .name("unpack".into())
        .spawn(run)?;
    Ok(Reader {
        receiver,
        piece: io::Cursor::default(),
        is_over: false,
    })
}

struct Writer {
    sender: SyncSender<io::Result<Vec<u8>>>,
    piece: Vec<u8>,
}

impl Write for Writer {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        let count = data.len().min(PIECE - self.piece.len());
        self.piece.extend_from_slice(&data[..count]);
        if self.piece.len() == PIECE {
            self.flush()?;
        }
        Ok(count)
    }

    fn flush(&mut self) -> io::Result<()> {
        if self.piece.is_empty() {
            return Ok(());
        }
        let piece = std::mem::replace(&mut self.piece, Vec::with_capacity(PIECE));
        let sent = self.sender.send(Ok(piece));
        sent.map_err(|_| io::ErrorKind::BrokenPipe.into())
    }
}

struct Reader {
    receiver: Receiver<io::Result<Vec<u8>>>,
    piece: io::Cursor<Vec<u8>>,
    is_over: bool,
}

impl Read for Reader {
    fn read(&mut self, data: &mut [u8]) -> io::Result<usize> {
        loop {
            let count = self.piece.read(data)?;
            if count > 0 || self.is_over || data.is_empty() {
                return Ok(count);
            }
            let piece = self.receiver.recv();
            let piece = piece.map_err(|_| io::ErrorKind::BrokenPipe)??;
            // An empty one is the end.
            self.is_over = piece.is_empty();
            self.piece = io::Cursor::new(piece);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_written_can_be_read() {
        let data: Vec<u8> = (0..1_000_003u32).map(|i| (i % 251) as u8).collect();
        let expected = data.clone();
        let mut reader = read_from(move |out| out.write_all(&data)).unwrap();
        let mut found = Vec::new();
        reader.read_to_end(&mut found).unwrap();
        assert!(found == expected);
        assert_eq!(reader.read(&mut [0; 4]).unwrap(), 0);
    }

    #[test]
    fn failures_come_after_the_data() {
        let reader = read_from(|out| {
            out.write_all(b"half")?;
            out.flush()?;
            Err(io::Error::other("broken"))
        });
        let (mut reader, mut found) = (reader.unwrap(), Vec::new());
        let error = reader.read_to_end(&mut found).unwrap_err();
        assert_eq!((&*found, &*error.to_string()), (&b"half"[..], "broken"));
        let mut reader = read_from(|_| panic!("on purpose")).unwrap();
        assert!(reader.read(&mut [0; 4]).is_err());
    }

    #[test]
    fn nobody_writes_for_nobody() {
        let (done, is_done) = std::sync::mpsc::channel();
        let reader = read_from(move |out| {
            while out.write_all(&[0; 1000]).is_ok() {}
            done.send(()).unwrap();
            Ok(())
        });
        drop(reader);
        let limit = std::time::Duration::from_secs(10);
        is_done.recv_timeout(limit).unwrap();
    }
}
