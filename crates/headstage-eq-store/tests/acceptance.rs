//! Acceptance tests for `headstage-eq-store`, written before the implementation. Do not edit.
//!
//! ASSUMED PUBLIC API (crate `headstage_eq_store`, items at the crate root; depends on
//! `headstage-eq` and uses its `Rig`, `Form`, `Curve`, `EqProfile`; no dev-dependencies are
//! used beyond `headstage-eq`, which the tests reach as a normal dependency):
//!
//! ```ignore
//! pub const CLIENT_NAME: &str;                  // generic, e.g. "open-headstage"; sent by the "http" feature
//! #[derive(Debug)] pub struct FetchError(pub String);
//! pub trait Fetch { fn fetch(&self, url: &str) -> Result<Vec<u8>, FetchError>; }
//!
//! #[derive(Clone, Debug, PartialEq)] pub struct Headphone {
//!     pub name: String, pub measurer: String,
//!     pub rig: headstage_eq::Rig, pub form: headstage_eq::Form,
//!     pub path: String,        // folder under results/, not percent-encoded: "oratory1990/over-ear/Sennheiser HD 650"
//! }
//! pub struct Catalogue { pub commit: String, /* private */ }  // 40 hex chars
//! impl Catalogue {
//!     pub fn bundled() -> Catalogue;
//!     pub fn entries(&self) -> &[Headphone];
//!     pub fn search(&self, query: &str, limit: usize) -> Vec<&Headphone>;  // best first, typo tolerant
//! }
//! #[derive(Clone, Debug)] pub struct Entry {
//!     pub profile: headstage_eq::EqProfile, pub measurement: headstage_eq::Curve, pub source_commit: String,
//! }
//! #[derive(Clone, Debug, Default, PartialEq)] pub enum Choice {
//!     #[default] None,         // "my headphone amp already corrects this"
//!     Headphone { headphone: Headphone, target: Option<String> },
//! }
//! #[derive(Debug)] pub struct StoreError;       // any shape; Display (plain language) + std::error::Error
//! pub struct Store<F: Fetch>;
//! impl<F: Fetch> Store<F> {
//!     pub fn open(dir: impl Into<std::path::PathBuf>, fetch: F) -> Result<Self, StoreError>; // creates dir
//!     pub fn catalogue(&self) -> &Catalogue;
//!     // Cache first. Else fetches "<name> ParametricEQ.txt" and "<name>.csv" from
//!     // https://raw.githubusercontent.com/jaakkopasanen/AutoEq/{commit}/results/{path}/...
//!     pub fn get(&self, h: &Headphone) -> Result<Entry, StoreError>;
//!     pub fn refresh(&self, h: &Headphone) -> Result<Entry, StoreError>; // always fetches; failure keeps the old entry
//!     pub fn set_size_cap(&mut self, bytes: u64);   // bounds the folder; never evicts the current choice
//!     pub fn size_bytes(&self) -> u64;
//!     pub fn clear(&self) -> Result<(), StoreError>; // removes cached entries and the choice
//!     pub fn choice(&self) -> Choice;               // unreadable or absent -> Choice::None
//!     pub fn set_choice(&self, choice: &Choice) -> Result<(), StoreError>;
//! }
//! ```

use headstage_eq::{Form, Rig};
use headstage_eq_store::*;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const PEQ: &str =
    include_str!("../../headstage-eq/tests/fixtures/made-up-over-ear-a_ParametricEQ.txt");
const CSV: &str = include_str!("../../headstage-eq/tests/fixtures/made-up-over-ear-a.csv");

// ---------- helpers ----------

/// A fresh sandbox; the cache lives two levels down so that escapes are visible.
struct Sandbox(PathBuf);
impl Sandbox {
    fn new() -> Self {
        static N: AtomicU32 = AtomicU32::new(0);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "headstage-eq-store-{}-{}-{nanos}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(dir.join("a/b")).unwrap();
        Self(dir)
    }
    fn cache(&self) -> PathBuf {
        self.0.join("a/b/cache")
    }
}
impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn files(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return out;
    };
    for e in entries.flatten() {
        if e.file_type().is_ok_and(|t| t.is_dir()) {
            out.extend(files(&e.path()));
        } else {
            out.push(e.path());
        }
    }
    out
}

fn disk_bytes(dir: &Path) -> u64 {
    files(dir)
        .iter()
        .filter_map(|f| f.metadata().ok())
        .map(|m| m.len())
        .sum()
}

#[derive(Clone)]
enum Server {
    /// Serves these two files.
    Files(Vec<u8>, Vec<u8>),
    /// Every request gets these bytes.
    Always(Vec<u8>),
    /// The measurement request fails.
    NoCsv,
    Offline,
}

#[derive(Clone)]
struct Mock(Arc<(Mutex<Server>, Mutex<Vec<String>>)>);
impl Mock {
    fn new(server: Server) -> Self {
        Self(Arc::new((Mutex::new(server), Mutex::new(Vec::new()))))
    }
    fn good() -> Self {
        Self::new(Server::Files(PEQ.into(), CSV.into()))
    }
    fn set(&self, server: Server) {
        *self.0.0.lock().unwrap() = server;
    }
    fn urls(&self) -> Vec<String> {
        self.0.1.lock().unwrap().clone()
    }
    fn calls(&self) -> usize {
        self.urls().len()
    }
}
impl Fetch for Mock {
    fn fetch(&self, url: &str) -> Result<Vec<u8>, FetchError> {
        self.0.1.lock().unwrap().push(url.to_string());
        let fail = || Err(FetchError("no route to host".into()));
        let peq = url.ends_with("ParametricEQ.txt");
        match &*self.0.0.lock().unwrap() {
            Server::Files(a, b) => Ok(if peq { a.clone() } else { b.clone() }),
            Server::Always(bytes) => Ok(bytes.clone()),
            Server::NoCsv if peq => Ok(PEQ.into()),
            Server::NoCsv | Server::Offline => fail(),
        }
    }
}

fn open(sandbox: &Sandbox, mock: &Mock) -> Store<Mock> {
    Store::open(sandbox.cache(), mock.clone()).expect("open")
}

fn headphone(name: &str) -> Headphone {
    Headphone {
        name: name.into(),
        measurer: "oratory1990".into(),
        rig: Rig::Gras45,
        form: Form::OverEar,
        path: format!("oratory1990/over-ear/{name}"),
    }
}

fn hd650() -> Headphone {
    headphone("Sennheiser HD 650")
}

fn same(a: &Entry, b: &Entry) -> bool {
    a.profile == b.profile && a.measurement == b.measurement && a.source_commit == b.source_commit
}

// ---------- choice ----------

#[test]
fn default_is_no_correction() {
    assert_eq!(Choice::default(), Choice::None);
    let sandbox = Sandbox::new();
    let mock = Mock::new(Server::Offline);
    let store = open(&sandbox, &mock);
    assert_eq!(store.choice(), Choice::None);
    assert_eq!(mock.calls(), 0, "opening used the network");
}

#[test]
fn choice_is_remembered_and_can_be_cleared() {
    let sandbox = Sandbox::new();
    let mock = Mock::good();
    let chosen = Choice::Headphone {
        headphone: hd650(),
        target: Some("my target".into()),
    };
    open(&sandbox, &mock).set_choice(&chosen).unwrap();
    let store = open(&sandbox, &mock);
    assert_eq!(store.choice(), chosen);
    store.set_choice(&Choice::None).unwrap();
    assert_eq!(open(&sandbox, &mock).choice(), Choice::None);
    store.set_choice(&chosen).unwrap();
    store.clear().unwrap();
    assert_eq!(store.choice(), Choice::None);
}

#[test]
fn a_broken_choice_means_no_correction() {
    let sandbox = Sandbox::new();
    let mock = Mock::good();
    let store = open(&sandbox, &mock);
    store
        .set_choice(&Choice::Headphone {
            headphone: hd650(),
            target: None,
        })
        .unwrap();
    for file in files(&sandbox.cache()) {
        std::fs::write(file, b"\0\xffnot a choice{").unwrap();
    }
    assert_eq!(open(&sandbox, &mock).choice(), Choice::None);
}

// ---------- catalogue and search ----------

#[test]
fn bundled_catalogue_is_complete_and_pinned() {
    let c = Catalogue::bundled();
    assert_eq!(c.commit.len(), 40);
    assert!(c.commit.bytes().all(|b| b.is_ascii_hexdigit()));
    assert!(c.entries().len() > 8000, "{}", c.entries().len());
    for h in c.entries() {
        assert!(!h.name.is_empty() && !h.measurer.is_empty(), "{h:?}");
        assert!(!h.path.starts_with('/') && !h.path.contains(".."), "{h:?}");
        assert!(!h.path.contains('%'), "path is percent-encoded: {h:?}");
    }
}

#[test]
fn catalogue_knows_rig_and_form() {
    let c = Catalogue::bundled();
    let find = |path: &str| {
        c.entries()
            .iter()
            .find(|h| h.path == path)
            .unwrap_or_else(|| panic!("missing {path}"))
    };
    for (path, measurer, rig, form) in [
        (
            "oratory1990/over-ear/Sennheiser HD 650",
            "oratory1990",
            Rig::Gras45,
            Form::OverEar,
        ),
        (
            "crinacle/GRAS 43AG-7 over-ear/Sennheiser HD 650",
            "crinacle",
            Rig::Gras43ag7,
            Form::OverEar,
        ),
        (
            "crinacle/711 in-ear/1Custom SA02",
            "crinacle",
            Rig::Iec711,
            Form::InEar,
        ),
    ] {
        let h = find(path);
        assert_eq!(
            (h.measurer.as_str(), h.rig, h.form),
            (measurer, rig, form),
            "{path}"
        );
    }
    // Rtings entries are in the list file and are not offered: see `HIDDEN_MEASURERS`.
    assert!(c.entries().iter().all(|h| h.measurer != "Rtings"));
    for query in ["Sennheiser HD 650", "Sennheiser HD 600", "Sony WH-1000XM4"] {
        let hits = c.search(query, 100);
        assert!(!hits.is_empty(), "{query}");
        assert!(hits.iter().all(|h| h.measurer != "Rtings"), "{query}");
    }
}

#[test]
fn search_forgives_typos() {
    let c = Catalogue::bundled();
    for (query, want) in [
        ("Sennheiser HD 650", "Sennheiser HD 650"),
        ("sennheiser hd650", "Sennheiser HD 650"),
        ("senheiser hd 650", "Sennheiser HD 650"),
        ("sennhieser HD 600", "Sennheiser HD 600"),
        ("hd 650", "Sennheiser HD 650"),
        ("sony wh1000xm4", "Sony WH-1000XM4"),
        ("sonny wh-1000xm4", "Sony WH-1000XM4"),
        ("akg k371", "AKG K371"),
        ("moondrop arai", "Moondrop Aria"),
        ("beyerdynamik dt 990", "Beyerdynamic DT 990"),
        ("  HIFIMAN   sundara  ", "HIFIMAN Sundara"),
    ] {
        let hits = c.search(query, 20);
        assert!(
            hits.iter().any(|h| h.name.starts_with(want)),
            "{query:?} did not find {want}: {:?}",
            hits.iter().map(|h| &h.name).take(5).collect::<Vec<_>>()
        );
    }
    assert_eq!(
        c.search("Sennheiser HD 650", 5)[0].name,
        "Sennheiser HD 650"
    );
}

#[test]
fn search_is_instant_and_safe() {
    let c = Catalogue::bundled();
    let long = "a ".repeat(100_000);
    for q in [
        "",
        " ",
        "../../etc",
        "\0",
        "é\u{1F3A7}",
        "zzzzqqqqxxxx",
        "%",
        long.as_str(),
    ] {
        assert!(c.search(q, 10).len() <= 10);
    }
    assert!(c.search("a", 7).len() <= 7);
    assert!(c.search("sony", 0).is_empty());
    let queries = [
        "s",
        "se",
        "sen",
        "senn",
        "sennh",
        "senheiser hd 650",
        "sony wh",
        "apple airpods pro",
        "beyerdinamic",
        "moondrop",
    ];
    let start = Instant::now();
    for q in queries {
        c.search(q, 20);
    }
    let each = start.elapsed() / queries.len() as u32;
    let limit = Duration::from_millis(if cfg!(debug_assertions) { 500 } else { 50 });
    assert!(each < limit, "{each:?} per search");
}

#[test]
fn search_works_before_any_network() {
    let sandbox = Sandbox::new();
    let mock = Mock::new(Server::Offline);
    let store = open(&sandbox, &mock);
    assert!(!store.catalogue().search("hd 650", 5).is_empty());
    assert_eq!(mock.calls(), 0);
}

// ---------- cache ----------

#[test]
fn downloads_once_from_the_pinned_commit_then_works_offline() {
    let sandbox = Sandbox::new();
    let mock = Mock::good();
    let store = open(&sandbox, &mock);
    let commit = store.catalogue().commit.clone();
    let first = store.get(&hd650()).unwrap();
    assert_eq!(first.source_commit, commit);
    assert_eq!(
        first.profile,
        headstage_eq::parse_parametric_eq(PEQ).unwrap()
    );
    assert_eq!(
        first.measurement,
        headstage_eq::parse_measurement_csv(CSV).unwrap()
    );
    let urls = mock.urls();
    assert!(
        !urls.is_empty() && urls.len() <= 2,
        "one headphone only: {urls:?}"
    );
    let base = format!("https://raw.githubusercontent.com/jaakkopasanen/AutoEq/{commit}/results/");
    for url in &urls {
        assert!(url.starts_with(&base), "{url}");
        assert!(
            url.contains("Sennheiser%20HD%20650") && !url.contains(' '),
            "{url}"
        );
    }
    mock.set(Server::Offline);
    assert!(same(&store.get(&hd650()).unwrap(), &first));
    assert!(same(&open(&sandbox, &mock).get(&hd650()).unwrap(), &first));
    assert_eq!(mock.calls(), urls.len(), "cache was not read first");
    assert!(store.size_bytes() > 0);
}

#[test]
fn special_characters_are_encoded_in_the_url() {
    let sandbox = Sandbox::new();
    let mock = Mock::good();
    open(&sandbox, &mock)
        .get(&headphone("A #1? 50% & more"))
        .unwrap();
    for url in mock.urls() {
        assert!(!url.contains([' ', '#', '?']), "{url}");
        assert!(
            url.contains("%23") && url.contains("%3F") && url.contains("%25"),
            "{url}"
        );
    }
}

#[test]
fn offline_and_not_cached_gives_a_plain_error() {
    let sandbox = Sandbox::new();
    let store = open(&sandbox, &Mock::new(Server::Offline));
    let e = store.get(&hd650()).unwrap_err().to_string();
    let lower = e.to_lowercase();
    assert!(
        [
            "network", "offline", "connect", "download", "internet", "reach"
        ]
        .iter()
        .any(|w| lower.contains(w)),
        "not plain: {e}"
    );
    assert!(!e.contains('{') && !e.contains("Error("), "debug dump: {e}");
}

#[test]
fn refresh_only_when_asked_and_a_failed_refresh_keeps_the_old_entry() {
    let sandbox = Sandbox::new();
    let mock = Mock::good();
    let store = open(&sandbox, &mock);
    let old = store.get(&hd650()).unwrap();
    mock.set(Server::Files(
        PEQ.replace("-6.2", "-5.0").into(),
        CSV.into(),
    ));
    assert!(same(&store.get(&hd650()).unwrap(), &old), "changed unasked");
    for bad in [
        Server::Offline,
        Server::NoCsv,
        Server::Always(b"oops".to_vec()),
    ] {
        mock.set(bad);
        assert!(store.refresh(&hd650()).is_err());
        assert!(same(&store.get(&hd650()).unwrap(), &old), "old entry lost");
    }
    mock.set(Server::Files(
        PEQ.replace("-6.2", "-5.0").into(),
        CSV.into(),
    ));
    assert_eq!(store.refresh(&hd650()).unwrap().profile.preamp_db, -5.0);
    mock.set(Server::Offline);
    assert_eq!(store.get(&hd650()).unwrap().profile.preamp_db, -5.0);
}

#[test]
fn wrong_content_from_the_server_is_not_cached() {
    let mut big = PEQ.as_bytes().to_vec();
    big.resize(64 * 1024 * 1024, b'\n');
    let bad = [
        Server::Always(Vec::new()),
        Server::Always(b"<!DOCTYPE html><html>Sign in to this network</html>".to_vec()),
        Server::Always(b"404: Not Found".to_vec()),
        Server::Always(vec![0xff; 4096]),
        Server::Always(PEQ.into()),
        Server::Always(CSV.into()),
        Server::Files(PEQ.replace("-6.2", "NaN").into(), CSV.into()),
        Server::Files(PEQ.into(), b"frequency,raw\n100,NaN\n".to_vec()),
        Server::Files(big, CSV.into()),
        Server::NoCsv,
    ];
    for (i, server) in bad.into_iter().enumerate() {
        let sandbox = Sandbox::new();
        let mock = Mock::new(server);
        let store = open(&sandbox, &mock);
        assert!(store.get(&hd650()).is_err(), "case {i} accepted");
        assert!(disk_bytes(&sandbox.cache()) < 100_000, "case {i} left junk");
        mock.set(Server::Offline);
        assert!(store.get(&hd650()).is_err(), "case {i} was cached");
        mock.set(Server::Files(PEQ.into(), CSV.into()));
        assert!(
            store.get(&hd650()).is_ok(),
            "case {i} blocks a good download"
        );
    }
}

/// Damages every file in the cache, then expects a refetch online and no wrong data offline.
fn survives(damage: impl Fn(Vec<u8>) -> Vec<u8>) {
    let sandbox = Sandbox::new();
    let mock = Mock::good();
    let store = open(&sandbox, &mock);
    let good = store.get(&hd650()).unwrap();
    let harm = || {
        for file in files(&sandbox.cache()) {
            let bytes = std::fs::read(&file).unwrap();
            std::fs::write(&file, damage(bytes)).unwrap();
        }
    };
    harm();
    mock.set(Server::Offline);
    for s in [&store, &open(&sandbox, &mock)] {
        if let Ok(entry) = s.get(&hd650()) {
            assert!(same(&entry, &good), "damaged data was returned");
        }
    }
    mock.set(Server::Files(PEQ.into(), CSV.into()));
    let again = open(&sandbox, &mock).get(&hd650()).unwrap();
    assert!(same(&again, &good), "not fetched again");
    mock.set(Server::Offline);
    assert!(same(&open(&sandbox, &mock).get(&hd650()).unwrap(), &good));
}

#[test]
fn garbage_entries_are_fetched_again() {
    survives(|_| vec![0xa5; 300]);
}

#[test]
fn empty_entries_are_fetched_again() {
    survives(|_| Vec::new());
}

#[test]
fn half_written_entries_are_fetched_again() {
    survives(|mut b| {
        b.truncate(b.len() / 2);
        b
    });
    survives(|mut b| {
        b.truncate(b.len().saturating_sub(3));
        b
    });
}

#[test]
fn a_single_changed_digit_is_detected() {
    for at in [3, 5, 7] {
        survives(move |mut b| {
            let start = b.len() * at / 10;
            if let Some(d) = b.iter_mut().skip(start).find(|c| c.is_ascii_digit()) {
                *d = if *d == b'9' { b'8' } else { *d + 1 };
            }
            b
        });
    }
}

#[test]
fn leftover_temporary_files_are_ignored() {
    let sandbox = Sandbox::new();
    let mock = Mock::good();
    let store = open(&sandbox, &mock);
    let good = store.get(&hd650()).unwrap();
    for file in files(&sandbox.cache()) {
        let mut name = file.clone().into_os_string();
        name.push(".tmp");
        let bytes = std::fs::read(&file).unwrap();
        std::fs::write(name, &bytes[..bytes.len() / 3]).unwrap();
    }
    mock.set(Server::Offline);
    assert!(same(&open(&sandbox, &mock).get(&hd650()).unwrap(), &good));
    store.clear().unwrap();
    assert!(store.get(&hd650()).is_err());
}

#[test]
fn clear_removes_entries_but_not_the_catalogue() {
    let sandbox = Sandbox::new();
    let mock = Mock::good();
    let store = open(&sandbox, &mock);
    store.get(&hd650()).unwrap();
    let full = disk_bytes(&sandbox.cache());
    store.clear().unwrap();
    assert!(disk_bytes(&sandbox.cache()) < full / 2);
    mock.set(Server::Offline);
    assert!(store.get(&hd650()).is_err());
    assert!(!store.catalogue().search("hd 650", 5).is_empty());
}

#[test]
fn size_cap_holds_and_never_drops_the_current_choice() {
    let sandbox = Sandbox::new();
    let mock = Mock::good();
    let mut store = open(&sandbox, &mock);
    let good = store.get(&hd650()).unwrap();
    let one = store.size_bytes();
    store
        .set_choice(&Choice::Headphone {
            headphone: hd650(),
            target: None,
        })
        .unwrap();
    let cap = one * 7 / 2;
    store.set_size_cap(cap);
    for i in 0..12 {
        // Distinct modification times for oldest-first eviction.
        std::thread::sleep(Duration::from_millis(20));
        store.get(&headphone(&format!("Model {i}"))).unwrap();
        assert!(store.size_bytes() <= cap, "{} > {cap}", store.size_bytes());
        assert!(disk_bytes(&sandbox.cache()) <= cap + 4096);
    }
    mock.set(Server::Offline);
    assert!(same(&store.get(&hd650()).unwrap(), &good), "choice evicted");
    assert!(store.get(&headphone("Model 11")).is_ok(), "newest evicted");
    assert!(
        store.get(&headphone("Model 0")).is_err(),
        "nothing was evicted"
    );
}

// ---------- hostile names ----------

#[test]
fn path_tricks_stay_inside_the_cache() {
    let sandbox = Sandbox::new();
    let mock = Mock::good();
    let store = open(&sandbox, &mock);
    let absolute = sandbox.0.join("absolute-escape").display().to_string();
    let traversal = [
        ("../../escape", "oratory1990/over-ear/../../escape"),
        ("escape", "../../../escape"),
        ("..", "oratory1990/over-ear/.."),
        ("../../../escape", "oratory1990/over-ear/x"),
        ("..\\..\\escape", "oratory1990\\..\\..\\escape"),
        (absolute.as_str(), absolute.as_str()),
        ("nul\0name", "oratory1990/over-ear/nul\0name"),
    ];
    for (name, path) in traversal {
        let mut h = headphone("x");
        h.name = name.into();
        h.path = path.into();
        assert!(store.get(&h).is_err(), "accepted {name:?} {path:?}");
        assert!(store.refresh(&h).is_err());
        let _ = store.set_choice(&Choice::Headphone {
            headphone: h,
            target: Some("../../../target".into()),
        });
        let _ = store.choice();
    }
    for url in mock.urls() {
        assert!(!url.contains("..") && !url.contains('\\'), "{url}");
    }
    let long = headphone(&"long".repeat(5000));
    let _ = store.get(&long);
    for file in files(&sandbox.0) {
        assert!(
            file.starts_with(sandbox.cache()),
            "escaped: {}",
            file.display()
        );
    }
}

#[test]
fn different_headphones_do_not_collide() {
    let sandbox = Sandbox::new();
    let mock = Mock::good();
    let store = open(&sandbox, &mock);
    let names = ["A B", "A_B", "A-B", "a b", "A  B", "A.B"];
    for (i, name) in names.iter().enumerate() {
        mock.set(Server::Files(
            PEQ.replace("-6.2", &format!("-{i}.5")).into(),
            CSV.into(),
        ));
        store.get(&headphone(name)).unwrap();
    }
    let mut other_measurer = headphone("A B");
    other_measurer.measurer = "crinacle".into();
    other_measurer.path = "crinacle/GRAS 43AG-7 over-ear/A B".into();
    mock.set(Server::Files(
        PEQ.replace("-6.2", "-9.5").into(),
        CSV.into(),
    ));
    store.get(&other_measurer).unwrap();
    mock.set(Server::Offline);
    let mut got = BTreeMap::new();
    for name in names {
        got.insert(name, store.get(&headphone(name)).unwrap().profile.preamp_db);
    }
    for (i, name) in names.iter().enumerate() {
        assert_eq!(got[name], -(i as f32) - 0.5, "{name}");
    }
    assert_eq!(store.get(&other_measurer).unwrap().profile.preamp_db, -9.5);
}

// ---------- two processes, interrupted writes ----------

const CHILD: &str = "HEADSTAGE_TEST_CHILD_DIR";

fn variant(which: usize) -> (Vec<u8>, Vec<u8>) {
    if which == 0 {
        (PEQ.into(), CSV.into())
    } else {
        // Both files differ, so a mixed pair can be told apart.
        let mut csv = String::from("frequency,raw\n10.0,1.25\n");
        csv.push_str(CSV.split_once('\n').unwrap().1);
        (PEQ.replace("-6.2", "-5.0").into(), csv.into_bytes())
    }
}

fn assert_whole(entry: &Entry) {
    let preamp = entry.profile.preamp_db;
    let first = entry.measurement.points[0].0;
    assert_eq!(entry.profile.bands.len(), 10);
    assert!(
        (preamp == -6.2 && first == 20.0 && entry.measurement.points.len() == 695)
            || (preamp == -5.0 && first == 10.0 && entry.measurement.points.len() == 696),
        "mixed or partial entry: {preamp} {first} {}",
        entry.measurement.points.len()
    );
}

/// Does nothing on its own; the tests below run it in other processes.
#[test]
fn child_process_writer() {
    let Ok(dir) = std::env::var(CHILD) else {
        return;
    };
    let rounds: usize = std::env::var("HEADSTAGE_TEST_ROUNDS")
        .unwrap()
        .parse()
        .unwrap();
    let mock = Mock::good();
    let store = Store::open(PathBuf::from(dir), mock.clone()).unwrap();
    for i in 0..rounds {
        let (peq, csv) = variant(i % 2);
        mock.set(Server::Files(peq, csv));
        store.refresh(&hd650()).unwrap();
        store
            .set_choice(&Choice::Headphone {
                headphone: hd650(),
                target: None,
            })
            .unwrap();
    }
}

fn spawn_writer(dir: &Path, rounds: usize) -> std::process::Child {
    std::process::Command::new(std::env::current_exe().unwrap())
        .args(["child_process_writer", "--exact", "--test-threads=1"])
        .env(CHILD, dir)
        .env("HEADSTAGE_TEST_ROUNDS", rounds.to_string())
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap()
}

#[test]
fn two_processes_writing_never_show_a_partial_entry() {
    let sandbox = Sandbox::new();
    let mock = Mock::good();
    let store = open(&sandbox, &mock);
    store.get(&hd650()).unwrap();
    mock.set(Server::Offline);
    let mut children = [
        spawn_writer(&sandbox.cache(), 150),
        spawn_writer(&sandbox.cache(), 150),
    ];
    let deadline = Instant::now() + Duration::from_secs(120);
    let mut running = true;
    while running {
        assert!(Instant::now() < deadline, "writers hung");
        assert_whole(&store.get(&hd650()).expect("entry vanished during a write"));
        running = children.iter_mut().any(|c| c.try_wait().unwrap().is_none());
    }
    for c in &mut children {
        assert!(c.wait().unwrap().success(), "a writer failed");
    }
    assert_whole(&store.get(&hd650()).unwrap());
    assert!(matches!(store.choice(), Choice::Headphone { .. }));
    assert!(
        disk_bytes(&sandbox.cache()) < 500_000,
        "temporary files pile up"
    );
}

#[test]
fn killing_a_writer_leaves_a_usable_cache() {
    let sandbox = Sandbox::new();
    let mock = Mock::good();
    let store = open(&sandbox, &mock);
    store.get(&hd650()).unwrap();
    for delay in [15, 25, 40, 60, 90, 130] {
        let mut child = spawn_writer(&sandbox.cache(), 100_000);
        std::thread::sleep(Duration::from_millis(delay));
        child.kill().unwrap();
        child.wait().unwrap();
        mock.set(Server::Offline);
        assert_whole(
            &open(&sandbox, &mock)
                .get(&hd650())
                .expect("entry lost by a kill"),
        );
        let _ = open(&sandbox, &mock).choice();
        mock.set(Server::Files(PEQ.into(), CSV.into()));
        assert_whole(&open(&sandbox, &mock).refresh(&hd650()).unwrap());
    }
}

#[test]
fn client_name_is_generic() {
    assert!(!CLIENT_NAME.is_empty() && CLIENT_NAME.len() <= 40);
    assert!(CLIENT_NAME.is_ascii() && !CLIENT_NAME.contains(['@', '/', '\\', ':']));
}
