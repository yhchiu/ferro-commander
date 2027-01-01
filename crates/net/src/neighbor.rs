//! Who is at the other end of a connection inside this computer.

use std::{io, net::TcpStream};

/// Whether the program at the other end belongs to the same user.
///
/// This is for Linux, where every user can see the command lines of all programs, and so the
/// addresses in them. See ADR 0013 for other systems.
#[cfg(not(target_os = "linux"))]
pub fn is_same_user(_: &TcpStream) -> io::Result<bool> {
    Ok(true)
}

/// Whether the program at the other end belongs to the same user. Fails if the system does
/// not tell.
#[cfg(target_os = "linux")]
pub fn is_same_user(stream: &TcpStream) -> io::Result<bool> {
    use std::{net::SocketAddr, thread::sleep, time::Duration};
    let (SocketAddr::V4(here), SocketAddr::V4(there)) = (stream.local_addr()?, stream.peer_addr()?)
    else {
        return Ok(false);
    };
    // The list can change while it is read, and then lines are missing.
    for _ in 0..3 {
        let all = table::read()?;
        let users = [
            table::user(&all, here, there),
            table::user(&all, there, here),
        ];
        if let [Some(own), Some(other)] = users {
            return Ok(own == other);
        }
        sleep(Duration::from_millis(5));
    }
    Ok(false)
}

/// Fails if nobody can be told apart here.
pub fn check() -> io::Result<()> {
    #[cfg(target_os = "linux")]
    table::read()?;
    Ok(())
}

/// The connections of this computer.
#[cfg(target_os = "linux")]
mod table {
    use std::{fs, io, net::SocketAddrV4};

    pub fn read() -> io::Result<String> {
        let mut all = fs::read_to_string("/proc/net/tcp")?;
        // Some programs use the newer protocol with addresses of the old one. Not every system
        // has it.
        all += &fs::read_to_string("/proc/net/tcp6").unwrap_or_default();
        Ok(all)
    }

    /// The number of the user whose end of a connection is at `end`.
    pub fn user(all: &str, end: SocketAddrV4, other: SocketAddrV4) -> Option<u32> {
        let written = |address: SocketAddrV4| {
            let ip = u32::from_ne_bytes(address.ip().octets());
            format!("{ip:08X}:{:04X}", address.port())
        };
        let (end, other) = (written(end), written(other));
        let is = |found: &str, address: &str| {
            found.strip_suffix(address).is_some_and(|before| {
                // An address of the old protocol in the new one.
                before.is_empty() || before == MAPPED
            })
        };
        all.lines().find_map(|line| {
            let mut words = line.split_whitespace().skip(1);
            let is_it = is(words.next()?, &end) && is(words.next()?, &other);
            // State, queues, timer and retransmissions come before it.
            is_it.then(|| words.nth(4)?.parse().ok())?
        })
    }

    const MAPPED: &str = match cfg!(target_endian = "little") {
        true => "0000000000000000FFFF0000",
        false => "00000000000000000000FFFF",
    };

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        #[cfg(target_endian = "little")]
        fn users_are_in_the_table() {
            let table = "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when \
                         retrnsmt   uid  timeout inode
   0: 0100007F:C000 00000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 1 1
   1: 0100007F:C000 0100007F:9C40 01 00000000:00000000 00:00000000 00000000  1000        0 2 1
   2: 0100007F:9C40 0100007F:C000 01 00000000:00000000 00:00000000 00000000  1001        0 3 1
   3: 0000000000000000FFFF00000100007F:9C41 0000000000000000FFFF00000100007F:C000 01 \
                         00000000:00000000 00:00000000 00000000  1002        0 4 1";
            let here: SocketAddrV4 = "127.0.0.1:49152".parse().unwrap();
            let there = |port| SocketAddrV4::new(*here.ip(), port);
            assert_eq!(user(table, here, there(40_000)), Some(1000));
            assert_eq!(user(table, there(40_000), here), Some(1001));
            assert_eq!(user(table, there(40_001), here), Some(1002));
            assert_eq!(user(table, there(40_002), here), None);
        }
    }
}
