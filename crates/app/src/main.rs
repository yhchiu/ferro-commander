// Without this, Windows opens a console next to the window.
#![cfg_attr(windows, windows_subsystem = "windows")]

use ferro_app::{
    App, Options, dragging,
    drives::Drives,
    ending,
    placing::{self, Start},
    plugins,
    programs::Installed,
    secrets::Keyring,
    settings::{Settings, Storage},
    system_menu,
    unfinished::Notes,
};
use lexopt::prelude::*;
use raw_window_handle::{HasDisplayHandle, HasWindowHandle};
use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    process::ExitCode,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

#[global_allocator]
static MEMORY: ferro_memory::Watched = ferro_memory::Watched;

const TITLE: &str = "Ferro Commander";
const HELP: &str = "\
Ferro Commander, a dual-pane file manager

Usage: ferrocmd [OPTIONS] [LEFT FOLDER] [RIGHT FOLDER]

Options:
      --renderer <gl|software>  How to draw. By default, OpenGL is used and,
                                where that does not work, software
      --config <FOLDER>         Keep the settings in this folder
      --plugins                 List the plugins, and fail if one cannot be used
  -h, --help                    Show this text
  -V, --version                 Show the version

If the file portable.txt is next to the program, everything is kept in the folder
settings there.

FERRO_PLUGINS names a folder to take plugins from instead of the usual ones.
FERRO_7ZIP and FERRO_UNRAR name programs that read rare archives.
FERRO_LOG=info tells more about what happens.";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Renderer {
    Auto,
    Gl,
    Software,
}

struct Arguments {
    renderer: Renderer,
    storage: Storage,
    folders: Vec<PathBuf>,
    lists_plugins: bool,
}

/// Returns `None` if there is nothing left to do.
fn arguments() -> Result<Option<Arguments>, lexopt::Error> {
    let mut result = Arguments {
        renderer: Renderer::Auto,
        storage: Storage::of_program(std::env::current_exe().ok().as_deref()),
        folders: Vec::new(),
        lists_plugins: false,
    };
    let mut parser = lexopt::Parser::from_env();
    while let Some(argument) = parser.next()? {
        match argument {
            Long("renderer") => {
                result.renderer = match parser.value()?.string()?.as_str() {
                    "gl" => Renderer::Gl,
                    "software" => Renderer::Software,
                    other => return Err(format!("unknown renderer {other:?}").into()),
                }
            }
            Long("config") => result.storage = Storage::new(parser.value()?.into()),
            Long("plugins") => result.lists_plugins = true,
            Short('h') | Long("help") => {
                println!("{HELP}");
                return Ok(None);
            }
            Short('V') | Long("version") => {
                println!("{TITLE} {}", env!("CARGO_PKG_VERSION"));
                return Ok(None);
            }
            Value(folder) if result.folders.len() < 2 => result.folders.push(folder.into()),
            _ => return Err(argument.unexpected()),
        }
    }
    Ok(Some(result))
}

struct Window {
    app: App,
    start: Start,
}

impl Window {
    fn show(&mut self, ui: &mut egui::Ui) {
        // The window exists, but nobody can drop anything on it yet.
        if ui.ctx().cumulative_frame_nr() == 0 {
            dragging::take_files(ui.ctx());
            self.start.correct(ui.ctx());
        }
        self.app.show(ui);
    }
}

impl eframe::App for Window {
    fn logic(&mut self, _context: &egui::Context, _frame: &mut eframe::Frame) {
        self.app.before_frame();
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        // The window appears after its first frame.
        if ui.ctx().cumulative_frame_nr() > 0 {
            IS_SHOWN.store(true, Ordering::Relaxed);
        }
        self.show(ui);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.app.end();
    }
}

impl egui_software_backend::App for Window {
    fn ui(&mut self, ui: &mut egui::Ui, _backend: &mut egui_software_backend::SoftwareBackend) {
        self.show(ui);
    }

    fn on_exit(&mut self, _context: &egui::Context) {
        self.app.end();
    }
}

fn viewport(start: &Start) -> egui::ViewportBuilder {
    let icon = include_bytes!("../../../packaging/icons/128.png");
    let icon = eframe::icon_data::from_png_bytes(icon).expect("the icon is a picture");
    let builder = egui::ViewportBuilder::default()
        .with_title(TITLE)
        .with_icon(icon)
        // Connects the window with its desktop entry.
        .with_app_id("ferro-commander");
    start.apply(builder)
}

fn main() -> ExitCode {
    Logger::install();
    let arguments = match arguments() {
        Ok(Some(arguments)) => arguments,
        Ok(None) => return ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("ferrocmd: {error}\n\n{HELP}");
            return ExitCode::from(2);
        }
    };
    ferro_app::crash::install(&arguments.storage);
    let settings: Settings = arguments.storage.load("settings.json");
    let plugins = plugin_folders(&arguments.storage);
    if arguments.lists_plugins {
        let off = settings.plugins_off.into_keys().collect();
        let (lines, is_fine) = plugins::list(&plugins, &off);
        println!("{}", lines.join("\n"));
        return if is_fine {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        };
    }
    ending::begin(&arguments.storage);
    let temporary = Arc::new(ferro_temporary::Store::default());
    ferro_temporary::install(temporary.clone());
    temporary.choose(settings.temporary());
    let store = temporary.clone();
    // The program does not wait for it, not even at the end.
    std::thread::spawn(move || store.clear_up());
    let unfinished = arguments.storage.folder().map(|folder| {
        let notes = Arc::new(Notes::new(folder.join("unfinished")));
        ferro_vfs::watch_unfinished(notes.clone());
        notes
    });
    let desktop = placing::desktop();
    let screens = desktop.as_ref().map(|desktop| desktop.screens());
    let start = Start::new(&settings.last_window(), &screens.unwrap_or_default());
    let viewport = viewport(&start);
    let options = Options {
        storage: arguments.storage,
        folders: arguments.folders,
        drives: Box::new(Drives::of_this_computer),
        plugins,
        temporary: temporary.clone(),
        unfinished: unfinished.clone(),
        secrets: Arc::new(Keyring),
        programs: Arc::new(Installed),
        // Only the window knows it.
        drag_out: None,
        pointer: None,
        system_menu: system_menu::of_the_system(),
        icons: ferro_app::icons::of_the_system(),
        remarks: ferro_app::remarks::of_the_system(),
        window: desktop,
        desktop: true,
        fonts: ferro_app::fonts::Place::System,
    };
    let renderer = arguments.renderer;
    let result = run(renderer, viewport, start, options);
    // The window is gone, and with it everything that has these files open.
    temporary.close();
    if let Some(notes) = unfinished {
        notes.close();
    }
    ending::close();
    result
}

fn run(
    renderer: Renderer,
    viewport: egui::ViewportBuilder,
    start: Start,
    options: Options,
) -> ExitCode {
    if renderer == Renderer::Software {
        return software(viewport, start, options);
    }
    let native = eframe::NativeOptions {
        viewport,
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };
    let create = Box::new(|creation: &eframe::CreationContext<'_>| {
        let display = creation.display_handle().map(|handle| handle.as_raw());
        let window = creation.window_handle().map(|handle| handle.as_raw());
        let window = display.ok().zip(window.ok());
        let options = Options {
            drag_out: dragging::of_the_system(window, &creation.egui_ctx),
            pointer: dragging::pointer(window),
            ..options
        };
        let app = App::new(&creation.egui_ctx, options);
        Ok(Box::new(Window { app, start }) as Box<dyn eframe::App>)
    });
    if renderer == Renderer::Auto {
        restart_if_opening_panics();
    }
    match eframe::run_native(TITLE, native, create) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) if renderer == Renderer::Auto => {
            if restart_with_software(&error) {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        Err(error) => {
            log::error!("cannot open a window: {error}");
            ExitCode::FAILURE
        }
    }
}

fn plugin_folders(storage: &Storage) -> plugins::Folders {
    if let Some(folder) = std::env::var_os("FERRO_PLUGINS") {
        return plugins::Folders {
            own: None,
            shipped: vec![folder.into()],
        };
    }
    let mut folders = Vec::new();
    let program = std::env::current_exe().ok();
    if let Some(folder) = program.as_deref().and_then(Path::parent) {
        folders.push(folder.join("plugins"));
        if cfg!(unix) {
            folders.push(folder.join("../lib/ferro-commander/plugins"));
        }
    }
    plugins::Folders {
        own: storage.folder().map(|folder| folder.join("plugins")),
        shipped: folders,
    }
}

fn software(viewport: egui::ViewportBuilder, start: Start, options: Options) -> ExitCode {
    let configuration = egui_software_backend::SoftwareBackendAppConfiguration {
        viewport_builder: viewport,
        ..egui_software_backend::SoftwareBackendAppConfiguration::new()
    };
    let mut options = Some(options);
    let create = |context: egui::Context| {
        let mut options = options.take().expect("there is one window");
        options.drag_out = dragging::of_the_system(None, &context);
        options.pointer = dragging::pointer(None);
        let app = App::new(&context, options);
        Window { app, start }
    };
    match egui_software_backend::run_app_with_software_backend(configuration, create) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            log::error!("cannot open a window: {error}");
            ExitCode::FAILURE
        }
    }
}

/// Whether the window that OpenGL draws is on the screen.
static IS_SHOWN: AtomicBool = AtomicBool::new(false);

/// OpenGL can also fail in a way that the window library does not expect. The
/// Mesa of Debian 10 does without a graphics card.
fn restart_if_opening_panics() {
    let main = std::thread::current().id();
    let usual = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |panic| {
        if std::thread::current().id() != main || IS_SHOWN.load(Ordering::Relaxed) {
            return usual(panic);
        }
        let is_success = restart_with_software(panic);
        std::process::exit(i32::from(!is_success));
    }));
}

/// Starts the program again, because the window library works only once per
/// process. Returns whether it succeeded.
fn restart_with_software(reason: &dyn std::fmt::Display) -> bool {
    log::warn!("OpenGL does not work, drawing with software: {reason}");
    ending::close();
    let mut arguments: Vec<OsString> = vec!["--renderer".into(), "software".into()];
    arguments.extend(std::env::args_os().skip(1));
    let result = std::env::current_exe().and_then(|program| {
        let mut command = std::process::Command::new(program);
        command.args(arguments);
        // Takes the place of this process, so that nothing of it remains.
        #[cfg(unix)]
        return Err::<std::process::ExitStatus, _>(std::os::unix::process::CommandExt::exec(
            &mut command,
        ));
        #[cfg(not(unix))]
        command.status()
    });
    match result {
        Ok(status) => status.success(),
        Err(error) => {
            log::error!("cannot start again: {error}");
            false
        }
    }
}

/// Writes warnings, or what `FERRO_LOG` asks for, to the standard error output.
struct Logger;

impl Logger {
    fn install() {
        let level = std::env::var("FERRO_LOG")
            .ok()
            .and_then(|level| level.parse().ok())
            .unwrap_or(log::LevelFilter::Warn);
        if log::set_logger(&Logger).is_ok() {
            log::set_max_level(level);
        }
    }
}

impl log::Log for Logger {
    fn enabled(&self, _: &log::Metadata) -> bool {
        true
    }

    fn log(&self, record: &log::Record) {
        // Libraries have a lot to say that only matters to their authors.
        let is_ours = record.target().starts_with("ferro");
        if is_ours || record.level() <= log::Level::Error {
            eprintln!("{}: {}", record.level(), record.args());
        }
    }

    fn flush(&self) {}
}
