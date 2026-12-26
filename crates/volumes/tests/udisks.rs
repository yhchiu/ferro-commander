//! Uses real UDisks2 with a disk image. Run with `scripts/volume-tests.sh`.
#![cfg(target_os = "linux")]

use ferro_vfs::ErrorKind;
use ferro_volumes::{Kind, Protection, Volume, Volumes};
use std::{
    collections::BTreeSet,
    ffi::OsString,
    path::Path,
    process::Command,
    sync::mpsc,
    time::{Duration, Instant},
};

fn run(program: &str, arguments: &[&str]) -> String {
    let output = Command::new(program).args(arguments).output().unwrap();
    assert!(
        output.status.success(),
        "{program} {arguments:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

/// Plugs in a "drive" with this label and returns its device.
fn plug_in(image: &Path, label: &str) -> String {
    let file = std::fs::File::create(image).unwrap();
    file.set_len(32 << 20).unwrap();
    let image = image.to_str().unwrap();
    run("mkfs.ext4", &["-q", "-L", label, image]);
    run("losetup", &["--find", "--show", image])
}

struct Watched {
    volumes: Volumes,
    news: mpsc::Receiver<()>,
}

impl Watched {
    /// Waits until a notification leads to a list that satisfies `condition`.
    fn wait_for<T>(&self, condition: impl Fn(&[Volume]) -> Option<T>) -> T {
        let start = Instant::now();
        loop {
            let list = self.volumes.list();
            if let Some(result) = condition(&list) {
                return result;
            }
            let left = Duration::from_secs(10).checked_sub(start.elapsed());
            let news = self.news.recv_timeout(left.unwrap_or_default());
            assert!(news.is_ok(), "no news after this list: {list:#?}");
        }
    }

    fn find(&self, label: &str, mounted: bool) -> Volume {
        self.wait_for(|list| {
            list.iter()
                .find(|v| v.label == label && v.mount_point.is_some() == mounted)
                .cloned()
        })
    }
}

#[test]
#[ignore = "needs UDisks2 and root"]
fn a_drive_comes_and_goes() {
    let (tell, news) = mpsc::channel();
    let watched = Watched {
        volumes: Volumes::new(move || {
            let _ = tell.send(());
        }),
        news,
    };
    let before = watched.volumes.list();
    assert!(!before.iter().any(|volume| volume.label == "FERRO"));

    let folder = tempfile::tempdir().unwrap();
    let device = plug_in(&folder.path().join("disk.img"), "FERRO");
    let volume = watched.find("FERRO", false);
    assert_eq!(volume.device, device);
    assert_eq!(volume.kind, Kind::Removable);
    assert_eq!(volume.file_system, "ext4");
    assert_eq!(volume.size, 32 << 20);
    assert!(volume.can_mount && !volume.can_unmount && volume.can_eject);

    let place = watched.volumes.mount(&volume.id).unwrap();
    std::fs::write(place.join("file.txt"), "data").unwrap();
    let mounted = watched.find("FERRO", true);
    assert_eq!(mounted.mount_point.as_deref(), Some(&*place));
    assert!(!mounted.can_mount && mounted.can_unmount);
    assert_eq!(
        watched.volumes.mount(&volume.id).unwrap(),
        place,
        "mounting twice is no problem"
    );

    let open = std::fs::File::open(place.join("file.txt")).unwrap();
    let refusal = watched.volumes.unmount(&volume.id).unwrap_err();
    assert_eq!(refusal.kind, ErrorKind::InUse, "{refusal}");
    drop(open);
    watched.volumes.unmount(&volume.id).unwrap();
    watched.find("FERRO", false);
    assert!(!place.join("file.txt").exists());

    // Unplugging and plugging in again shows the same data.
    let place = watched.volumes.mount(&volume.id).unwrap();
    assert_eq!(std::fs::read(place.join("file.txt")).unwrap(), b"data");
    watched.volumes.eject(&volume.id).unwrap();
    watched.wait_for(|list| {
        let gone = !list.iter().any(|volume| volume.label == "FERRO");
        gone.then_some(())
    });
    let refusal = watched.volumes.mount(&volume.id).unwrap_err();
    assert_ne!(refusal.kind, ErrorKind::InUse);
}

/// The slow part of LUKS makes it hard to guess passwords, which is no matter here.
const QUICK: [&str; 5] = [
    "--batch-mode",
    "--pbkdf",
    "pbkdf2",
    "--pbkdf-force-iterations",
    "1000",
];

/// The drives that are unlocked now, among others that computers may have for themselves.
fn mapped() -> BTreeSet<OsString> {
    let list = std::fs::read_dir("/dev/mapper").unwrap();
    list.map(|file| file.unwrap().file_name()).collect()
}

#[test]
#[ignore = "needs UDisks2, root, and a kernel with dm-crypt"]
fn a_password_opens_a_locked_drive() {
    let before = mapped();
    let (tell, news) = mpsc::channel();
    let watched = Watched {
        volumes: Volumes::new(move || {
            let _ = tell.send(());
        }),
        news,
    };
    let folder = tempfile::tempdir().unwrap();
    let image = folder.path().join("disk.img");
    let file = std::fs::File::create(&image).unwrap();
    file.set_len(48 << 20).unwrap();
    let image = image.to_str().unwrap();
    let password = folder.path().join("password");
    std::fs::write(&password, "correct horse").unwrap();
    let password = password.to_str().unwrap();
    let format = ["luksFormat", "--type", "luks2", image, password];
    run("cryptsetup", &[&QUICK[..], &format].concat());
    let device = run("losetup", &["--find", "--show", image]);
    let is_ours = |volume: &&Volume| volume.device == device;
    let find = |protection: Protection| {
        watched.wait_for(|list| {
            let mut list = list.iter();
            let volume = match protection {
                Protection::Unlocked => list.find(|volume| volume.label == "INSIDE"),
                _ => list.find(is_ours),
            };
            let volume = volume.filter(|volume| volume.protection == protection);
            volume.cloned()
        })
    };
    let locked = find(Protection::Locked);
    assert_eq!(locked.kind, Kind::Removable);
    assert_eq!(locked.file_system, "crypto_LUKS");
    assert_eq!(locked.mount_point, None);
    assert!(!locked.can_mount && !locked.can_unmount && locked.can_eject);

    // It does not stay open if there is nothing to see in it.
    let refusal = watched.volumes.unlock(&locked.id, "correct horse");
    let refusal = refusal.unwrap_err();
    assert_eq!(refusal.kind, ErrorKind::Unsupported, "{refusal}");
    find(Protection::Locked);
    let open = ["open", "--key-file", password, &device, "ferro-test"];
    run("cryptsetup", &open);
    run(
        "mkfs.ext4",
        &["-q", "-L", "INSIDE", "/dev/mapper/ferro-test"],
    );
    run("cryptsetup", &["close", "ferro-test"]);
    find(Protection::Locked);

    let refusal = watched.volumes.unlock(&locked.id, "wrong").unwrap_err();
    assert_eq!(refusal.kind, ErrorKind::AuthFailed, "{refusal}");
    let place = watched.volumes.unlock(&locked.id, "correct horse").unwrap();
    std::fs::write(place.join("file.txt"), "data").unwrap();
    let inside = find(Protection::Unlocked);
    assert_eq!(inside.kind, Kind::Removable);
    assert_eq!(inside.file_system, "ext4");
    assert_eq!(inside.mount_point.as_deref(), Some(&*place));
    assert!(!inside.can_mount && inside.can_unmount && inside.can_eject);
    let list = watched.volumes.list();
    assert!(
        !list.iter().any(|volume| is_ours(&volume)),
        "it is there only once"
    );

    // A program that uses it keeps it open.
    let file = std::fs::File::open(place.join("file.txt")).unwrap();
    let refusal = watched.volumes.unmount(&inside.id).unwrap_err();
    assert_eq!(refusal.kind, ErrorKind::InUse, "{refusal}");
    drop(file);
    watched.volumes.unmount(&inside.id).unwrap();
    find(Protection::Locked);
    assert!(!place.join("file.txt").exists());

    // Other programs may only unmount it. It can be opened and locked after that, too.
    let place = watched.volumes.unlock(&locked.id, "correct horse").unwrap();
    run("umount", &[place.to_str().unwrap()]);
    let inside = watched.find("INSIDE", false);
    assert_eq!(inside.protection, Protection::Unlocked);
    assert!(inside.can_mount && inside.can_unmount);
    let place = watched.volumes.mount(&inside.id).unwrap();
    assert_eq!(std::fs::read(place.join("file.txt")).unwrap(), b"data");
    run("umount", &[place.to_str().unwrap()]);
    watched.volumes.unmount(&inside.id).unwrap();
    find(Protection::Locked);

    // Ejecting it locks it first.
    watched.volumes.unlock(&locked.id, "correct horse").unwrap();
    let inside = find(Protection::Unlocked);
    watched.volumes.eject(&inside.id).unwrap();
    watched.wait_for(|list| (!list.iter().any(|volume| is_ours(&volume))).then_some(()));
    assert_eq!(mapped(), before, "nothing stays unlocked");
}

#[test]
#[ignore = "needs UDisks2 and root"]
fn other_peoples_mounts_are_noticed() {
    let (tell, news) = mpsc::channel();
    let watched = Watched {
        volumes: Volumes::new(move || {
            let _ = tell.send(());
        }),
        news,
    };
    let folder = tempfile::tempdir().unwrap();
    let device = plug_in(&folder.path().join("disk.img"), "OTHER");
    watched.find("OTHER", false);
    // The name has a space, which the kernel writes in a special way.
    let place = folder.path().join("a place");
    std::fs::create_dir(&place).unwrap();
    run("mount", &[&device, place.to_str().unwrap()]);
    let volume = watched.find("OTHER", true);
    assert_eq!(volume.mount_point.as_deref(), Some(&*place));
    run("umount", &[place.to_str().unwrap()]);
    let volume = watched.find("OTHER", false);
    watched.volumes.eject(&volume.id).unwrap();
}
