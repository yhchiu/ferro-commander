//! Files that are only online are not fetched unless somebody agrees.

mod common;

use common::{Remote, Tree, run_job};
use ferro_core::{
    Location, checksum::Kind, duplicates, jobs::*, online::Missing, pattern::Pattern, search,
};
use ferro_vfs::*;
use std::{
    collections::BTreeSet,
    sync::{Arc, Mutex, mpsc},
    time::{Duration, Instant},
};

struct Cloud {
    tree: Tree,
    /// The names of the files that nobody has fetched yet.
    online: Arc<Mutex<BTreeSet<String>>>,
}

impl Cloud {
    fn new(files: &str, online: &[&str]) -> Self {
        let online = online.iter().map(|name| (*name).to_owned()).collect();
        Self {
            tree: Tree::new(files),
            online: Arc::new(Mutex::new(online)),
        }
    }

    fn place(&self, path: &str) -> Location {
        let fs = Remote {
            online: Some(self.online.clone()),
            ..Remote::default()
        };
        Location::new(Arc::new(fs), self.tree.path(path))
    }

    fn online(&self) -> Vec<String> {
        self.online.lock().unwrap().iter().cloned().collect()
    }
}

fn missing(files: u64, bytes: u64) -> Missing {
    Missing { files, bytes }
}

/// Waits for something that is neither `None` nor over.
fn wait_for<T>(mut look: impl FnMut() -> Option<T>) -> T {
    let start = Instant::now();
    loop {
        if let Some(found) = look() {
            return found;
        }
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "nothing happened"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
}

struct Searching {
    search: search::Search,
    over: mpsc::Receiver<()>,
}

impl Searching {
    fn start(cloud: &Cloud, query: search::Query, open: Option<search::OpenArchive>) -> Self {
        let (over, wait) = mpsc::channel();
        let notify = move || over.send(()).unwrap_or_default();
        Self {
            search: search::Search::start(cloud.place(""), query, open, notify),
            over: wait,
        }
    }

    fn names(&self) -> Vec<String> {
        let found = self.search.take().into_iter();
        let mut names: Vec<_> = found.map(|found| found.entry.name).collect();
        names.sort();
        names
    }

    fn question(&self) -> Missing {
        wait_for(|| self.search.status().missing)
    }

    fn end(&self) -> search::Status {
        self.over.recv().unwrap();
        let status = self.search.status();
        assert!(status.over && status.missing.is_none());
        status
    }
}

fn word() -> search::Query {
    search::Query {
        text: Some(search::Needle::new("word", false)),
        ..Default::default()
    }
}

#[test]
fn a_search_for_text_asks_before_it_fetches_files() {
    let files = "here.txt=word\na.txt=a word\nfolder/b.txt=nothing\nfolder/c.txt=word";
    let cloud = Cloud::new(files, &["a.txt", "b.txt"]);
    let searching = Searching::start(&cloud, word(), None);
    // What is here comes first.
    assert_eq!(searching.question(), missing(2, 13));
    assert_eq!(searching.names(), ["c.txt", "here.txt"]);
    assert_eq!(cloud.online(), ["a.txt", "b.txt"]);
    searching.search.fetch(false);
    let status = searching.end();
    assert_eq!((status.left_out, status.unreadable), (2, 0));
    assert!(searching.names().is_empty());
    assert_eq!(cloud.online(), ["a.txt", "b.txt"]);

    let searching = Searching::start(&cloud, word(), None);
    searching.question();
    searching.search.fetch(true);
    assert_eq!(searching.end().left_out, 0);
    assert_eq!(searching.names(), ["a.txt", "c.txt", "here.txt"]);
    assert!(cloud.online().is_empty());

    // Now everything is here.
    let searching = Searching::start(&cloud, word(), None);
    searching.end();
    assert_eq!(searching.names().len(), 3);
}

#[test]
fn only_what_has_to_be_read_is_asked_about() {
    let cloud = Cloud::new(
        "a.txt=word\nb.log=word\nc.txt=12",
        &["a.txt", "b.log", "c.txt"],
    );
    // Names are known without the contents.
    let searching = Searching::start(&cloud, search::Query::default(), None);
    searching.end();
    assert_eq!(searching.names().len(), 3);
    let query = search::Query {
        name: Pattern::new("*.log"),
        ..word()
    };
    assert_eq!(
        Searching::start(&cloud, query, None).question(),
        missing(1, 4)
    );
    assert_eq!(cloud.online().len(), 3);
}

#[test]
fn a_search_that_waits_can_be_stopped() {
    let cloud = Cloud::new("a.txt=word", &["a.txt"]);
    let searching = Searching::start(&cloud, word(), None);
    searching.question();
    searching.search.cancel();
    assert_eq!(searching.end().left_out, 0);
    // Dropping it has to end the thread as well.
    let searching = Searching::start(&cloud, word(), None);
    searching.question();
    drop(searching.search);
    searching.over.recv().unwrap();
    assert_eq!(cloud.online(), ["a.txt"]);
}

#[test]
fn archives_are_fetched_to_look_into_them() {
    let cloud = Cloud::new("a.zip=data\nin a.zip/a.txt=x\nb.txt=x", &["a.zip", "b.txt"]);
    let start = || {
        let tree = cloud.tree.path("");
        let open = move |file: &Location| {
            let name = file.path.name()?;
            let is_archive = file.path.parent()? == tree && name.ends_with(".zip");
            let inside = tree.child(&format!("in {name}"));
            is_archive.then(|| Location::new(Arc::new(LocalFs), inside))
        };
        let query = search::Query {
            max_depth: Some(0),
            ..Default::default()
        };
        Searching::start(&cloud, query, Some(Box::new(open)))
    };
    let searching = start();
    assert_eq!(searching.question(), missing(1, 4));
    // The archive itself is found without looking into it.
    let found = searching.names();
    assert_eq!(found, ["a.zip", "b.txt", "in a.zip"]);
    searching.search.fetch(false);
    assert_eq!(searching.end().left_out, 1);
    let searching = start();
    searching.question();
    searching.search.fetch(true);
    searching.end();
    assert_eq!(searching.names(), ["a.txt", "a.zip", "b.txt", "in a.zip"]);
}

/// Looks for duplicates. Returns what there was to fetch, the paths, and the status.
fn duplicates(
    cloud: &Cloud,
    query: duplicates::Query,
    may_fetch: bool,
) -> (Option<Missing>, Vec<Vec<String>>, duplicates::Status) {
    let search = duplicates::Search::start(cloud.place(""), query, || {});
    let status = wait_for(|| {
        let status = search.status();
        (status.over || status.missing.is_some()).then_some(status)
    });
    search.fetch(may_fetch);
    let end = wait_for(|| Some(search.status()).filter(|status| status.over));
    let groups = search.take().into_iter().map(|group| {
        let names = group.copies.into_iter().map(|copy| copy.entry.name);
        names.collect::<Vec<_>>()
    });
    (status.missing, groups.collect(), end)
}

#[test]
fn looking_for_duplicates_asks_before_it_fetches_files() {
    let files = "a=same\nb=same\nc=same\nd=some\ne=unique\nf=22\ng=22";
    let cloud = Cloud::new(files, &["c", "d", "e", "g"]);
    // Sizes are known without the contents.
    let query = duplicates::Query {
        size_only: true,
        ..Default::default()
    };
    let (asked, groups, _) = duplicates(&cloud, query, false);
    assert_eq!((asked, groups.len()), (None, 2));

    // One file has a size of its own, so it need not be read.
    let (asked, groups, status) = duplicates(&cloud, duplicates::Query::default(), false);
    assert_eq!(asked, Some(missing(3, 10)));
    assert_eq!(groups, [["a", "b"]]);
    assert_eq!((status.left_out, status.unreadable), (3, 0));
    assert_eq!((status.bytes_done, status.bytes_total), (8, 8));
    assert_eq!(cloud.online().len(), 4);

    let (_, groups, status) = duplicates(&cloud, duplicates::Query::default(), true);
    assert_eq!(groups, [vec!["a", "b", "c"], vec!["f", "g"]]);
    assert_eq!(status.left_out, 0);
    assert_eq!(cloud.online(), ["e"]);
}

#[test]
fn checksums_ask_before_they_fetch_files() {
    let cloud = Cloud::new("a=abc\nfolder/b=four\nfolder/c=five5", &["b", "c"]);
    let sum = || Action::Sum {
        fs: cloud.place("").fs,
        items: vec![cloud.tree.path("a"), cloud.tree.path("folder")],
        kind: Kind::Sha256,
        save: Save::Together(cloud.place("all.sha256")),
    };
    let (end, asked, job) = run_job(sum(), &[Answer::Skip]);
    assert!(matches!(asked[..], [Question::OnlineOnly(all)] if all == missing(2, 9)));
    assert_eq!((end.progress.items_total, end.progress.skipped), (1, 2));
    assert_eq!(job.sums().len(), 1);
    assert_eq!(cloud.tree.read("all.sha256").lines().count(), 1);
    assert_eq!(cloud.online(), ["b", "c"]);

    std::fs::remove_file(cloud.tree.native("all.sha256")).unwrap();
    let (end, _, job) = run_job(sum(), &[Answer::Retry]);
    assert_eq!((end.progress.skipped, job.sums().len()), (0, 3));
    assert!(cloud.online().is_empty());
}

#[test]
fn files_that_were_not_compared_do_not_count_as_fine() {
    let cloud = Cloud::new("a=abc\nb=four", &[]);
    let sum = Action::Sum {
        fs: cloud.place("").fs,
        items: vec![cloud.tree.path("a"), cloud.tree.path("b")],
        kind: Kind::Sha256,
        save: Save::Together(cloud.place("all.sha256")),
    };
    run_job(sum, &[]);
    cloud.online.lock().unwrap().insert("b".into());
    let verify = || Action::Verify(vec![Proof::List(cloud.place("all.sha256"))]);
    let (_, asked, job) = run_job(verify(), &[Answer::Skip]);
    assert!(matches!(asked[..], [Question::OnlineOnly(all)] if all == missing(1, 4)));
    let problems = job.problems();
    assert_eq!(problems.len(), 1);
    assert_eq!(problems[0].path, cloud.tree.path("b"));
    assert_eq!(problems[0].error, VfsError::online_only());
    let (_, _, job) = run_job(verify(), &[Answer::Retry]);
    assert!(job.problems().is_empty() && cloud.online().is_empty());
}
