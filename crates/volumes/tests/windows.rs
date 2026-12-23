//! What can be tested on any Windows computer without changing its drives.
#![cfg(windows)]

use ferro_volumes::{Kind, Volumes};

#[test]
fn the_system_drive_is_listed_and_protected() {
    let volumes = Volumes::new(|| {}).list();
    let system = std::env::var("SystemDrive").unwrap();
    let volume = volumes
        .iter()
        .find(|volume| volume.device == system)
        .unwrap_or_else(|| panic!("no {system} in {volumes:#?}"));
    assert_eq!(volume.kind, Kind::Fixed);
    assert!(volume.size > 0 && !volume.can_unmount && !volume.can_eject);
    let root = volume.mount_point.as_ref().unwrap();
    assert!(root.join("Windows").exists() || root.join("windows").exists());
}

#[test]
fn unknown_drives_are_errors() {
    let volumes = Volumes::new(|| {});
    assert!(volumes.eject("Q:").is_err());
    assert!(volumes.unmount("Q:").is_err());
    assert!(
        volumes
            .mount(r"\\?\Volume{00000000-0000-0000-0000-000000000000}")
            .is_err()
    );
}
