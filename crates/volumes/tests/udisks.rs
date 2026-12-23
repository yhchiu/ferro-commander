//! Uses real UDisks2 with a disk image. Run with `scripts/volume-tests.sh`.
#![cfg(target_os = "linux")]

use ferro_vfs::ErrorKind;
use ferro_volumes::{Kind, Volume, Volumes};
use std::{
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
