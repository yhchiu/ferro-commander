//! A program that reads a film from an address.

use std::{
    io::{self, Read, Write},
    net::TcpStream,
    time::Duration,
};

/// A connection of a player, after the beginning of the answer.
pub struct Player {
    pub status: u16,
    stream: TcpStream,
}

impl Player {
    /// Asks for everything from one place on.
    pub fn start(address: &str, from: u64) -> io::Result<Self> {
        let (host, path) = address
            .strip_prefix("http://")
            .unwrap()
            .split_once('/')
            .unwrap();
        let mut stream = TcpStream::connect(host)?;
        stream.set_read_timeout(Some(Duration::from_secs(20)))?;
        let request =
            format!("GET /{path} HTTP/1.1\r\nHost: {host}\r\nRange: bytes={from}-\r\n\r\n");
        stream.write_all(request.as_bytes())?;
        let (mut head, mut byte) = (Vec::new(), [0]);
        while !head.ends_with(b"\r\n\r\n") {
            stream.read_exact(&mut byte)?;
            head.push(byte[0]);
        }
        let head = String::from_utf8(head).unwrap();
        let status = head.split(' ').nth(1).unwrap().parse().unwrap();
        Ok(Self { status, stream })
    }

    /// Takes the next part of the film.
    pub fn take(&mut self, len: usize) -> io::Result<Vec<u8>> {
        let mut data = vec![0; len];
        self.stream.read_exact(&mut data)?;
        Ok(data)
    }

    /// Everything until the connection ends.
    pub fn rest(mut self) -> Vec<u8> {
        let mut data = Vec::new();
        let _ = self.stream.read_to_end(&mut data);
        data
    }
}
