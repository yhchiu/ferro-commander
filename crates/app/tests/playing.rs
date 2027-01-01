//! Films and music on servers that other programs play.

mod common;

use common::{CTRL, SHIFT, Window, noise, player::Player, server::Server, tar, zip, zip_with};
use egui::Key;
use ferro_app::{
    i18n::{Language, t},
    keys::Command,
    settings::{Settings, Theme},
};
use std::{
    fs,
    net::TcpStream,
    path::PathBuf,
    sync::{Arc, atomic::Ordering::Relaxed},
    time::Duration,
};

const MB: usize = 1 << 20;

fn settings() -> Settings {
    Settings {
        play_from_servers: true,
        ..Settings::default()
    }
}

/// Shows these files on a server in the left pane.
fn window(settings: Settings, files: &[(&str, &[u8])]) -> (Window, Arc<Server>) {
    let mut window = Window::with_settings(&[], settings);
    for (name, data) in files {
        fs::write(window.path("left").join(name), data).unwrap();
    }
    *window.programs.opened.lock().unwrap() = Some(Vec::new());
    let server = Server::show(&mut window);
    (window, server)
}

fn open(window: &mut Window, name: &str) {
    window.select(name);
    window.press(Key::Enter);
}

/// Opens the menu of a file.
fn menu(window: &mut Window, name: &str) {
    window.right_click_at(window.place_of(name).center());
}

/// Whether there is a way to get a copy of it.
fn offers_copy(window: &Window) -> bool {
    window.text().contains("Copy and open")
}

/// Addresses that programs got since the last time.
fn played(window: &Window) -> Vec<(String, String)> {
    std::mem::take(&mut *window.programs.played.lock().unwrap())
}

/// The address that the usual player got.
fn played_one(window: &Window) -> String {
    let played = played(window);
    let [(program, address)] = played.as_slice() else {
        panic!("{played:?}\n{}", window.text());
    };
    assert_eq!(program, "Cinema");
    address.clone()
}

/// Files that usual programs got since the last time.
fn opened(window: &Window) -> Vec<PathBuf> {
    let mut opened = window.programs.opened.lock().unwrap();
    std::mem::take(opened.as_mut().unwrap())
}

fn assert_copied(window: &Window, data: &[u8]) {
    let files = opened(window);
    let [file] = files.as_slice() else {
        panic!("{files:?}\n{}", window.text());
    };
    assert!(fs::read(file).unwrap() == data);
    assert_eq!(played(window), []);
}

#[test]
fn films_are_copied_until_the_user_wants_something_else() {
    let film = noise(MB);
    let (mut window, server) = window(Settings::default(), &[("film.mkv", &film)]);
    open(&mut window, "film.mkv");
    assert_copied(&window, &film);
    assert!(server.read.load(Relaxed) >= MB as u64);
    assert_eq!(window.app().playing.port(), None, "nothing listens");
    menu(&mut window, "film.mkv");
    assert!(window.text().contains("Open with…") && !offers_copy(&window));
}

#[test]
fn films_are_played_where_they_are() {
    let film = noise(8 * MB);
    let files: &[(&str, &[u8])] = &[
        ("Film 第1集 #1.mkv", &film),
        ("song.MP3", &film[..MB]),
        ("text.txt", b"text"),
        ("nothing.mp4", b""),
    ];
    let (mut window, server) = window(settings(), files);
    assert_eq!(
        window.app().playing.port(),
        None,
        "not before the first film"
    );
    open(&mut window, "Film 第1集 #1.mkv");
    let address = played_one(&window);
    let port = window.app().playing.port().unwrap();
    assert!(
        address.starts_with(&format!("http://127.0.0.1:{port}/")),
        "{address}"
    );
    assert!(
        address.ends_with("/Film%20%E7%AC%AC1%E9%9B%86%20%231.mkv"),
        "{address}"
    );

    // The player goes to some places.
    for from in [0, 5 * MB + 3, 8 * MB - 10] {
        let mut player = Player::start(&address, from as u64).unwrap();
        assert_eq!(player.status, 206);
        let len = (8 * MB - from).min(10_000);
        assert!(player.take(len).unwrap() == film[from..from + len]);
    }
    let rest = Player::start(&address, 1).unwrap().rest();
    assert!(rest == film[1..]);
    assert!(opened(&window).is_empty() && window.app().jobs.list.is_empty());

    // The same film has the same address, unless there is another one in its place.
    open(&mut window, "Film 第1集 #1.mkv");
    assert_eq!(played_one(&window), address);
    fs::write(window.path("left/Film 第1集 #1.mkv"), b"another film").unwrap();
    open(&mut window, "Film 第1集 #1.mkv");
    let other = played_one(&window);
    assert_ne!(other, address);
    assert_eq!(Player::start(&other, 0).unwrap().rest(), b"another film");
    assert_eq!(Player::start(&address, 0).unwrap().status, 404);

    let read = server.read.load(Relaxed);
    open(&mut window, "song.MP3");
    assert!(played_one(&window).ends_with("/song.MP3"));
    let read = server.read.load(Relaxed) - read;
    assert!(read <= 64 << 10, "{read} bytes before anybody plays it");

    // Everything else is as before.
    open(&mut window, "text.txt");
    assert_copied(&window, b"text");
    open(&mut window, "nothing.mp4");
    assert_copied(&window, b"");
}

#[test]
fn every_program_gets_what_it_can_open() {
    let film = noise(MB);
    let (mut window, _server) = window(settings(), &[("film.mkv", &film)]);
    let open_with = |window: &mut Window, program: &str| {
        window.select("film.mkv");
        window.press_with(SHIFT, Key::Enter);
        window.click(program);
        window.answer("Open");
    };
    open_with(&mut window, "Cinema");
    let address = played_one(&window);
    open_with(&mut window, "Projector");
    assert_eq!(played(&window), []);
    let started = window.programs.started.lock().unwrap().clone();
    let [(program, copy)] = started.as_slice() else {
        panic!("{started:?}");
    };
    assert_eq!(program, "Projector");
    assert!(fs::read(copy).unwrap() == film);

    // Now there is a copy, which is as good for all of them.
    open(&mut window, "film.mkv");
    assert_eq!(opened(&window), std::slice::from_ref(copy));
    assert_eq!(played(&window), []);
    // If the usual program only takes files, it gets one.
    fs::remove_file(copy).unwrap();
    window.programs.players.lock().unwrap().reverse();
    open(&mut window, "film.mkv");
    assert_copied(&window, &film);
    assert!(Player::start(&address, 0).unwrap().rest() == film);
}

#[test]
fn there_is_a_way_to_a_copy() {
    let film = noise(MB);
    let files: &[(&str, &[u8])] = &[("film.mkv", &film), ("text.txt", b"text")];
    let (mut window, _server) = window(settings(), files);
    window.select("text.txt");
    menu(&mut window, "text.txt");
    assert!(!offers_copy(&window), "there is always one of these");
    window.press(Key::Escape);
    window.select("film.mkv");
    menu(&mut window, "film.mkv");
    window.picture("playing-menu");
    window.click_menu("Copy and open");
    assert_copied(&window, &film);
    // Files of this computer are opened as always.
    window.press(Key::Tab);
    fs::write(window.path("right/film.mkv"), b"film").unwrap();
    window.wait("the file", |window| window.names(1) == ["film.mkv"]);
    window.select("film.mkv");
    window.right_click_last("film.mkv");
    assert!(!offers_copy(&window));
    window.press(Key::Escape);
    window.press(Key::Enter);
    assert_eq!(opened(&window), [window.path("right/film.mkv")]);
}

#[test]
fn films_in_archives_are_played_if_they_are_not_packed() {
    let film = noise(MB);
    let stored =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    let files: &[(&str, &[u8])] = &[("film.mkv", &film)];
    let inner = zip_with(files, stored);
    let packed = zip(files);
    let archives: &[(&str, &[u8])] = &[
        ("stored.zip", &inner),
        ("packed.zip", &packed),
        ("films.tar", &tar(files)),
        ("outer.zip", &zip_with(&[("inner.zip", &inner)], stored)),
    ];
    let (mut window, server) = window(settings(), archives);
    for (path, is_played) in [
        (&["stored.zip"] as &[&str], true),
        (&["packed.zip"], false),
        (&["films.tar"], true),
        (&["outer.zip", "inner.zip"], true),
    ] {
        for archive in path {
            open(&mut window, archive);
        }
        let read = server.read.load(Relaxed);
        open(&mut window, "film.mkv");
        if is_played {
            let address = played_one(&window);
            let read = server.read.load(Relaxed) - read;
            assert!(read < 300 << 10, "{path:?}: {read} bytes");
            let from = 700_000;
            let rest = Player::start(&address, from).unwrap().rest();
            assert!(rest == film[from as usize..], "{path:?}");
        } else {
            assert_copied(&window, &film);
        }
        for _ in path {
            window.press(Key::Backspace);
        }
    }
}

#[test]
fn servers_that_are_not_up_to_it_are_noticed() {
    let film = noise(MB);
    let (mut window, server) = window(settings(), &[("film.mkv", &film)]);
    server.is_one_way.store(true, Relaxed);
    open(&mut window, "film.mkv");
    assert_copied(&window, &film);
    assert_eq!(window.app().playing.port(), None);
}

#[test]
fn nobody_waits_long_for_a_slow_server() {
    let film = noise(MB);
    let (mut window, server) = window(settings(), &[("film.mkv", &film)]);
    window.app().playing.patience.server = Duration::from_millis(300);
    server.is_slow.store(true, Relaxed);
    window.select("film.mkv");
    // Impatient users get one player, or one copy.
    for _ in 0..3 {
        window.queue(Key::Enter);
        (0..3).for_each(|_| window.step());
    }
    window.wait("the copy", |window| !window.app().jobs.list.is_empty());
    server.is_slow.store(false, Relaxed);
    assert_eq!(window.app().jobs.list.len(), 1);
    window.settle();
    assert_copied(&window, &film);
}

#[test]
fn players_that_do_nothing_are_noticed() {
    for language in [Language::English, Language::TraditionalChinese] {
        let film = noise(MB);
        let settings = Settings {
            language,
            theme: Theme::Dark,
            ..settings()
        };
        let (mut window, _server) = window(settings, &[("film.mkv", &film)]);
        let title = |window: &Window| window.has(&t().unplayed_title.replace("{0}", "film.mkv"));
        window.app().playing.patience.player = Duration::from_millis(300);
        open(&mut window, "film.mkv");
        let address = played_one(&window);
        assert!(!title(&window));
        window.wait("the message", |window| title(window));
        window.picture(&format!("playing-nothing-{language:?}"));
        window.answer(t().cmd_open_copy);
        let started = window.programs.started.lock().unwrap().clone();
        assert!(matches!(&*started, [(program, copy)]
            if program == "Cinema" && fs::read(copy).unwrap() == film));
        drop(Player::start(&address, 0).unwrap());
    }
}

/// Lets a player read a part, and then something happens.
fn play(window: &mut Window, film: &[u8]) -> (String, Player) {
    window.app().playing.patience.breaks = [Duration::ZERO; 3];
    open(window, "film.mkv");
    let address = played_one(window);
    let mut player = Player::start(&address, 0).unwrap();
    assert!(player.take(MB).unwrap() == film[..MB]);
    window.settle();
    (address, player)
}

#[test]
fn players_do_not_notice_short_breaks() {
    let film = noise(32 * MB);
    let (mut window, server) = window(settings(), &[("film.mkv", &film)]);
    let (_, player) = play(&mut window, &film);
    let read = server.read.load(Relaxed);
    *server.breaks.lock().unwrap() = [9, 9, 3].map(|part| read + part * MB as u64).into();
    let opened = server.reads.load(Relaxed);
    assert!(player.rest() == film[MB..]);
    assert_eq!(server.reads.load(Relaxed), opened + 3);
    window.settle();
    assert!(!window.has("“film.mkv” has stopped"), "{}", window.text());
}

#[test]
fn long_breaks_have_a_message() {
    for (language, picture) in [
        (Language::English, "playing-broken"),
        (Language::TraditionalChinese, "playing-broken-chinese"),
    ] {
        let film = noise(32 * MB);
        let settings = Settings {
            language,
            theme: Theme::Dark,
            ..settings()
        };
        let (mut window, server) = window(settings, &[("film.mkv", &film)]);
        let title = t().stopped_playing_title.replace("{0}", "film.mkv");
        let (address, player) = play(&mut window, &film);
        server.is_broken.store(true, Relaxed);
        assert!(player.rest().len() < 31 * MB, "it is not complete");
        window.wait("the message", |window| window.has(&title));
        let text = window.text();
        assert!(
            text.contains("server.example") && text.contains("Cinema"),
            "{text}"
        );
        window.picture(picture);
        server.is_broken.store(false, Relaxed);
        window.answer(t().try_again);
        assert_eq!(played_one(&window), address);
        assert!(Player::start(&address, 0).unwrap().rest() == film);

        // Nobody has to know if the player has ended meanwhile.
        let (_, player) = play(&mut window, &film);
        window.app().playing.patience.breaks = [Duration::from_millis(200); 3];
        server.is_broken.store(true, Relaxed);
        drop(player);
        window.wait("the end", |window| {
            window.app().playing.read_now(|_| true).is_empty()
        });
        window.settle();
        assert!(!window.has(&title));
    }
}

#[test]
fn two_films_do_not_become_one() {
    let film = noise(32 * MB);
    let (mut window, server) = window(settings(), &[("film.mkv", &film)]);
    let (address, player) = play(&mut window, &film);
    fs::write(window.path("left/film.mkv"), b"another film").unwrap();
    server.breaks.lock().unwrap().push(0);
    assert!(player.rest().len() < 31 * MB);
    window.wait("the message", |window| window.has("“film.mkv” has stopped"));
    window.picture("playing-changed");
    window.click("Copy and open");
    let started = window.programs.started.lock().unwrap().clone();
    assert!(matches!(&*started, [(program, copy)]
        if program == "Cinema" && fs::read(copy).unwrap() == b"another film"));
    assert!(Player::start(&address, 0).unwrap().status >= 400);
}

#[test]
fn quitting_while_something_plays_asks_first() {
    let question = "Quit while something is playing?";
    let film = noise(32 * MB);
    let (mut window, _server) = window(settings(), &[("film.mkv", &film)]);
    let (address, player) = play(&mut window, &film);
    for _ in 0..2 {
        window.close();
        assert!(
            !window.is_closed && window.has(question),
            "{}",
            window.text()
        );
    }
    assert!(window.text().contains("film.mkv"));
    window.picture("playing-quit");
    window.answer("Cancel");
    assert!(player.rest() == film[MB..]);
    window.settle();

    // A player that has stopped does not count.
    drop(Player::start(&address, 0).unwrap());
    window.wait("the end", |window| {
        window.app().playing.read_now(|_| true).is_empty()
    });
    window.close();
    assert!(window.is_closed && !window.has(question));
}

#[test]
fn disconnecting_while_something_plays_asks_first() {
    let question = "Disconnect while something is playing?";
    let film = noise(16 * MB);
    let mut window = Window::with_settings(&[], settings());
    fs::write(window.path("left/film.mkv"), &film).unwrap();
    window.press_with(CTRL, Key::R);
    window.press(Key::Tab);
    window.press_with(CTRL, Key::N);
    window.click("Memory");
    window.type_text("films");
    window.press(Key::Enter);
    window.press(Key::Tab);
    window.select("film.mkv");
    window.press(Key::F5);
    window.press(Key::Enter);
    window.wait("the copy", |window| window.names(1) == ["film.mkv"]);
    window.press(Key::Tab);
    for answer in ["Cancel", "Disconnect"] {
        let (_, player) = play(&mut window, &film);
        window.click("Disconnect Memory");
        assert!(window.has(question), "{}", window.text());
        window.answer(answer);
        let is_connected = window.has("Disconnect Memory");
        assert_eq!(is_connected, answer == "Cancel");
        assert_eq!(player.rest() == film[MB..], is_connected);
        window.settle();
    }
    assert!(!window.has(question) && !window.has("“film.mkv” has stopped"));
}

#[test]
fn films_have_their_subtitles() {
    let film = noise(MB);
    let files: &[(&str, &[u8])] = &[
        ("film.mkv", &film),
        ("film.srt", b"first"),
        ("film.zh-TW.srt", b"second"),
        ("other.mkv", &film),
        ("third.srt", b"third"),
    ];
    let (mut window, _server) = window(settings(), files);
    let stored =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    let archive = zip_with(files, stored);
    fs::write(window.path("left/all.zip"), archive).unwrap();
    window.press_with(CTRL, Key::R);

    let read = |window: &Window| {
        let subtitles = window.programs.subtitles.lock().unwrap().clone();
        let read = |address: &String| {
            let name = address.rsplit('/').next().unwrap().to_owned();
            let text = Player::start(address, 0).unwrap().rest();
            format!("{name}: {}", String::from_utf8(text).unwrap())
        };
        let texts: Vec<_> = subtitles.iter().map(read).collect();
        (texts.join(", "), subtitles)
    };
    let both = "film.srt: first, film.zh-TW.srt: second";
    open(&mut window, "film.mkv");
    let (texts, addresses) = read(&window);
    assert_eq!(texts, both);
    open(&mut window, "other.mkv");
    assert_eq!(read(&window).0, "");
    // The same ones as before, except for those that are new.
    fs::write(window.path("left/film.srt"), b"better").unwrap();
    window.press_with(CTRL, Key::R);
    open(&mut window, "film.mkv");
    let (texts, now) = read(&window);
    assert_eq!(texts, "film.srt: better, film.zh-TW.srt: second");
    assert!(now[1] == addresses[1] && !addresses.contains(&now[0]));

    // All files of a folder and those below it in one list.
    fs::create_dir(window.path("left/more")).unwrap();
    for name in ["a.mkv", "a.srt"] {
        fs::write(window.path("left/more").join(name), name).unwrap();
    }
    window.app().run(Command::Flat);
    window.settle();
    open(&mut window, "more/a.mkv");
    assert_eq!(read(&window).0, "a.srt: a.srt");
    window.app().run(Command::Flat);
    window.settle();

    open(&mut window, "all.zip");
    open(&mut window, "film.mkv");
    assert_eq!(read(&window).0, both);
}

/// A player that has the address asks at once, and again after a while.
#[test]
fn players_that_play_are_left_alone() {
    let film = noise(MB);
    let (mut window, _server) = window(settings(), &[("film.mkv", &film)]);
    window.app().playing.patience.player = Duration::from_millis(300);
    for _ in 0..2 {
        open(&mut window, "film.mkv");
        let address = played_one(&window);
        assert!(Player::start(&address, 0).unwrap().rest() == film);
        let start = std::time::Instant::now();
        window.wait("nothing", |_| start.elapsed() > Duration::from_millis(600));
        assert!(!window.has("“film.mkv” is not playing"));
    }
    // The second time, it has to ask again.
    open(&mut window, "film.mkv");
    window.wait("the message", |window| {
        window.has("“film.mkv” is not playing")
    });
    window.press(Key::Escape);
    assert!(!window.has("“film.mkv” is not playing"));
}

#[test]
fn nothing_listens_after_it_is_turned_off() {
    let film = noise(64 * MB);
    let settings = Settings {
        theme: Theme::Dark,
        ..Settings::default()
    };
    let (mut window, _server) = window(settings, &[("film.mkv", &film)]);
    let setting = "Play films and music on servers without copying them";
    let turn = |window: &mut Window, picture: &str| {
        window.app().run(Command::Settings);
        window.settle();
        window.click_last("Network");
        window.click_check_box(setting);
        window.picture(picture);
        let is_on = window.is_checked(setting);
        window.answer("Close");
        is_on
    };
    assert!(turn(&mut window, "playing-setting"));
    assert_eq!(
        window.app().playing.port(),
        None,
        "not before the first film"
    );
    open(&mut window, "film.mkv");
    let address = played_one(&window);
    let port = window.app().playing.port().unwrap();
    let mut player = Player::start(&address, 0).unwrap();
    assert!(player.take(MB).unwrap() == film[..MB]);

    assert!(!turn(&mut window, "playing-setting-off"));
    assert_eq!(window.app().playing.port(), None);
    assert!(player.rest().len() < 32 * MB);
    window.wait("a closed door", |_| {
        TcpStream::connect(("127.0.0.1", port)).is_err()
    });
    open(&mut window, "film.mkv");
    assert_copied(&window, &film);
}

#[test]
fn the_setting_says_what_it_starts() {
    let settings = Settings {
        language: Language::TraditionalChinese,
        theme: Theme::Dark,
        ..settings()
    };
    let (mut window, _server) = window(settings, &[]);
    assert!(t().play_from_servers_note.contains("HTTP"));
    window.app().run(Command::Settings);
    window.settle();
    window.click_last(t().network);
    assert!(window.has(t().play_from_servers_note));
    window.picture("playing-setting-chinese");
}
