//! Where other programs of this computer come in.

use std::{
    io,
    net::{IpAddr, SocketAddr, TcpListener},
};

/// Listens at an address that only programs of this computer can reach. Everything that
/// listens has to use this: the firewall of Windows asks the user about all others.
///
/// A port of 0 is any that is free.
pub fn open(ip: IpAddr, port: u16) -> io::Result<TcpListener> {
    if !ip.is_loopback() {
        return Err(io::ErrorKind::AddrNotAvailable.into());
    }
    bind(SocketAddr::new(ip, port))
}

#[cfg(not(windows))]
fn bind(address: SocketAddr) -> io::Result<TcpListener> {
    TcpListener::bind(address)
}

/// Other programs could take over the port if nobody forbids that, see RFC 8252, B.3.
#[cfg(windows)]
fn bind(address: SocketAddr) -> io::Result<TcpListener> {
    use socket2::{Domain, Socket, Type};
    use std::os::windows::io::AsRawSocket;
    use windows_sys::Win32::Networking::WinSock::{SO_EXCLUSIVEADDRUSE, SOL_SOCKET, setsockopt};

    let socket = Socket::new(Domain::for_address(address), Type::STREAM, None)?;
    let is_on = 1_i32;
    // SAFETY: the socket is open, and the value is as long as it says.
    let failed = unsafe {
        setsockopt(
            socket.as_raw_socket() as usize,
            SOL_SOCKET,
            SO_EXCLUSIVEADDRUSE,
            (&raw const is_on).cast(),
            size_of::<i32>() as i32,
        )
    };
    if failed != 0 {
        return Err(io::Error::last_os_error());
    }
    socket.bind(&address.into())?;
    socket.listen(128)?;
    Ok(socket.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        net::{Ipv4Addr, Ipv6Addr},
        path::Path,
    };

    #[test]
    fn only_this_computer_can_come_in() {
        for ip in ["0.0.0.0", "::", "192.0.2.1"] {
            assert!(open(ip.parse().unwrap(), 0).is_err(), "{ip}");
        }
        let door = open(Ipv4Addr::LOCALHOST.into(), 0).unwrap();
        let address = door.local_addr().unwrap();
        assert!(address.ip().is_loopback() && address.port() != 0);
        assert!(open(address.ip(), address.port()).is_err(), "it is taken");
        // Not every computer has this one.
        if let Ok(door) = open(Ipv6Addr::LOCALHOST.into(), 0) {
            assert!(door.local_addr().unwrap().ip().is_loopback());
        }
    }

    /// The system does not let others have the port either, if they ask for it.
    #[cfg(windows)]
    #[test]
    fn nobody_can_take_over_the_port() {
        use socket2::{Domain, Socket, Type};
        let door = open(Ipv4Addr::LOCALHOST.into(), 0).unwrap();
        let other = Socket::new(Domain::IPV4, Type::STREAM, None).unwrap();
        other.set_reuse_address(true).unwrap();
        let address = door.local_addr().unwrap();
        assert!(other.bind(&address.into()).is_err());
    }

    /// Looks through all sources. Tests are left out, as far as they are at the end.
    #[test]
    fn nothing_else_listens() {
        fn look(folder: &Path, found: &mut Vec<String>) {
            for entry in fs::read_dir(folder).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() && !path.ends_with("tests") && !path.ends_with("target") {
                    look(&path, found);
                } else if path.extension().is_some_and(|end| end == "rs")
                    && !path.ends_with("tests.rs")
                    && !path.ends_with("net/src/door.rs")
                {
                    let text = fs::read_to_string(&path).unwrap();
                    let text = text.split("#[cfg(test)]\nmod tests").next().unwrap();
                    let is_wrong = |line: &&str| {
                        let listens =
                            line.contains("Listener::bind(") || line.contains("socket.listen(");
                        (listens && !line.contains("\"127.0.0.1:"))
                            || ["0.0.0.0", "UNSPECIFIED", "[::]"]
                                .iter()
                                .any(|all| line.contains(all))
                    };
                    let wrong = text.lines().filter(is_wrong);
                    found.extend(wrong.map(|line| format!("{}: {line}", path.display())));
                }
            }
        }
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let mut found = Vec::new();
        for folder in ["crates", "plugins"] {
            look(&root.join(folder), &mut found);
        }
        assert!(found.is_empty(), "{found:#?}");
    }
}
