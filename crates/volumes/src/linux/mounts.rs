//! What the kernel knows about mounted volumes.

use crate::{Kind, Protection, Volume};
use std::{
    ffi::OsString,
    fs::File,
    os::{fd::AsRawFd, unix::ffi::OsStringExt},
    path::{Path, PathBuf},
};

const MOUNT_INFO: &str = "/proc/self/mountinfo";

#[derive(Debug, PartialEq, Eq)]
pub struct Mount {
    pub source: String,
    pub path: PathBuf,
    pub file_system: String,
}

pub fn read() -> Vec<Mount> {
    match std::fs::read(MOUNT_INFO) {
        Ok(text) => parse(&text),
        Err(error) => {
            log::warn!("{MOUNT_INFO}: {error}");
            Vec::new()
        }
    }
}

fn parse(text: &[u8]) -> Vec<Mount> {
    text.split(|&b| b == b'\n')
        .filter_map(|line| {
            // Optional fields end with a dash:
            // 36 35 98:0 /root /mnt/point rw,noatime shared:1 - ext4 /dev/sda1 rw
            let mut fields = line.split(|&b| b == b' ');
            let path = fields.nth(4)?;
            fields.find(|field| field == b"-")?;
            let file_system = fields.next()?;
            let source = fields.next()?;
            let text = |field: &[u8]| String::from_utf8_lossy(&unescape(field)).into_owned();
            Some(Mount {
                source: text(source),
                path: OsString::from_vec(unescape(path)).into(),
                file_system: text(file_system),
            })
        })
        .collect()
}

/// Spaces and the like are written as three octal digits after a backslash.
fn unescape(field: &[u8]) -> Vec<u8> {
    let mut result = Vec::with_capacity(field.len());
    let mut rest = field;
    while let [first, tail @ ..] = rest {
        rest = tail;
        if let (b'\\', [a @ b'0'..=b'3', b @ b'0'..=b'7', c @ b'0'..=b'7', tail @ ..]) =
            (first, tail)
        {
            result.push((a - b'0') << 6 | (b - b'0') << 3 | (c - b'0'));
            rest = tail;
        } else {
            result.push(*first);
        }
    }
    result
}

/// Whether people keep files there, as opposed to parts of the system.
pub fn is_of_interest(path: &Path) -> bool {
    const SYSTEM: [&str; 11] = [
        "/boot", "/dev", "/efi", "/etc", "/nix", "/proc", "/run", "/snap", "/sys", "/usr", "/var",
    ];
    path.starts_with("/run/media") || !SYSTEM.iter().any(|folder| path.starts_with(folder))
}

impl Mount {
    pub fn is_network(&self) -> bool {
        matches!(
            self.file_system.as_str(),
            "cifs" | "smb3" | "nfs" | "nfs4" | "fuse.sshfs" | "fuse.rclone" | "davfs" | "9p"
        )
    }

    /// This mount as a volume that cannot be changed, if it is of interest.
    pub fn volume(self) -> Option<Volume> {
        let kind = if self.is_network() {
            Kind::Network
        } else if self.source.starts_with("/dev/") {
            Kind::Fixed
        } else {
            return None;
        };
        is_of_interest(&self.path).then(|| Volume {
            id: self.path.to_string_lossy().into_owned(),
            label: String::new(),
            device: self.source,
            file_system: self.file_system,
            kind,
            size: 0,
            mount_point: Some(self.path),
            protection: Protection::None,
            can_mount: false,
            can_unmount: false,
            can_eject: false,
        })
    }
}

/// Calls `notify` whenever something is mounted or unmounted, by anyone.
pub fn watch(notify: impl Fn()) {
    let file = match File::open(MOUNT_INFO) {
        Ok(file) => file,
        Err(error) => return log::warn!("{MOUNT_INFO}: {error}"),
    };
    loop {
        let mut poll = libc::pollfd {
            fd: file.as_raw_fd(),
            events: libc::POLLPRI,
            revents: 0,
        };
        // SAFETY: the structure outlives the call, and its count is right.
        if unsafe { libc::poll(&mut poll, 1, -1) } < 0 {
            let error = std::io::Error::last_os_error();
            if error.kind() != std::io::ErrorKind::Interrupted {
                return log::warn!("{MOUNT_INFO}: {error}");
            }
        } else {
            notify();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mounts_are_parsed() {
        let text = br"25 1 8:2 / / rw,relatime shared:1 - ext4 /dev/sda2 rw,errors=remount-ro
80 25 8:17 / /media/me/My\040Stick\134 rw,nosuid shared:44 master:1 - vfat /dev/sdb1 rw
81 25 0:50 / /mnt/nas rw - cifs //nas.example/media rw
82 25 0:51 / /proc rw - proc proc rw
broken";
        let mounts = parse(text);
        assert_eq!(mounts.len(), 4);
        assert_eq!(mounts[1].path, Path::new(r"/media/me/My Stick\"));
        assert_eq!(mounts[1].source, "/dev/sdb1");
        assert_eq!(mounts[1].file_system, "vfat");
        let kinds: Vec<_> = mounts
            .into_iter()
            .map(|mount| mount.volume().map(|volume| volume.kind))
            .collect();
        assert_eq!(
            kinds,
            [
                Some(Kind::Fixed),
                Some(Kind::Fixed),
                Some(Kind::Network),
                None
            ]
        );
    }

    #[test]
    fn system_folders_are_left_out() {
        for (path, expected) in [
            ("/", true),
            ("/home", true),
            ("/run/media/me/stick", true),
            ("/boot/efi", false),
            ("/snap/core/1", false),
            ("/variety", true),
        ] {
            assert_eq!(is_of_interest(Path::new(path)), expected, "{path}");
        }
    }
}
