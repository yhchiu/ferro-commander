//! Gives the Windows program its icon, version and manifest.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=../../packaging/windows/ferrocmd.manifest");
    println!("cargo:rerun-if-changed=../../packaging/icons/ferro-commander.ico");
    if std::env::var_os("CARGO_CFG_WINDOWS").is_none() {
        return;
    }
    let mut resource = winresource::WindowsResource::new();
    resource
        .set_icon("../../packaging/icons/ferro-commander.ico")
        .set_manifest_file("../../packaging/windows/ferrocmd.manifest")
        .set("ProductName", "Ferro Commander")
        .set("FileDescription", "Ferro Commander")
        .set(
            "LegalCopyright",
            "Copyright (C) 2026 Arthur Chiu, GPL-3.0-only",
        );
    if cfg!(unix) {
        let arch = match std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
            Ok("x86") => "i686".to_owned(),
            arch => arch.unwrap().to_owned(),
        };
        resource
            .set_windres_path(&format!("{arch}-w64-mingw32-windres"))
            .set_ar_path(&format!("{arch}-w64-mingw32-ar"));
    }
    resource.compile().expect("the resource compiler works");
}
