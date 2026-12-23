use ferro_plugin::host::LoadedPlugin;
use std::{path::PathBuf, sync::Arc};

/// Cargo builds the library next to the test because it is a dev-dependency.
pub fn library(name: &str) -> PathBuf {
    use std::env::consts::{DLL_PREFIX, DLL_SUFFIX};
    let folder = std::env::current_exe()
        .unwrap()
        .parent()
        .unwrap()
        .to_owned();
    folder.join(format!("{DLL_PREFIX}{name}{DLL_SUFFIX}"))
}

pub fn plugin() -> Arc<LoadedPlugin> {
    // SAFETY: the library was built from this repository.
    unsafe { LoadedPlugin::load(&library("ferro_plugin_memory")) }.unwrap()
}
