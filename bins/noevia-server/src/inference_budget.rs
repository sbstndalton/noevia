//! The inference memory budget read by the front itself (council p24-4, Platform: a front without Node).
//!
//! Today every reader of the figure core enforces asks core for it (`POST /internal/models/facts
//! {want:'budget'}`, rust-model-facts.cjs answering `inferenceBudget.get()`): the memory watchdog and the
//! admission fence of this front's own loads ([`crate::model_maint::budget_watch::NodeBridge::budget`]),
//! `GET /api/models/inference-budget` and the sizing reads ([`crate::model_state_routes`]). Since track R11 the
//! front saves the row and core reads it on every use, so the same figure can be read here:
//! [`model_writes::budget`] is core's `get()` (the row by storage class, `lastKnown`, the one log line, the
//! host clamp), and [`Reader`] runs it over `cowork.db`'s `settings` row, `INFERENCE_MEMORY_BUDGET_GIB` and
//! `/proc/meminfo`, with one memory per process as core has one `createInferenceBudget`.
//!
//! Switch [`SWITCH`] (`NOEVIA_RUST_INFERENCE_BUDGET`), parsed strictly at startup:
//! - unset, empty, or `0`: off (default), core's answer only. Nothing here runs.
//! - `1`: native mode — this front answers `GET /api/models/inference-budget`, sizing reads, the memory
//!   watchdog, the load admission fence, and Node-free `PUT /api/models/{inference-budget,idle-unload,preset}`
//!   directly without calling Node bridges (`/internal/models/facts`, `/internal/auto-roles/invalidate`).
//! - any other value: refuses startup without echoing the value.
//!
//! `Mode::Shadow` remains available to unit tests comparing core and native figures side by side.
//!
//! Named differences from core's process:
//! - A row whose JSON `JSON.parse` reads but this port cannot hold (a number outside the `f64` range, very
//!   deep nesting, U+10F800..U+10FFFF) gives no figure (the caller's "unavailable"), where core would read
//!   it; the memory is left as it was.
//! - A database the read-only store refuses to open (missing, not yet migrated, a newer schema) counts as
//!   a read that threw: the last known figure, else the deployment's, as core does for a failing read.
//! - Core reads its row once at its start (`savedGib(' at startup')`); here the first read happens when the
//!   switch first asks for a figure.

use js_json::JValue;
use model_writes::budget::{self, Figure, Memory, Saved, Stored};
use server_store::{Store, StoreError};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

/// The switch: `1` enables native inference-budget reads and Node-free model writes; unset, empty
/// or `0` leaves them on the default Core-backed path; any other value refuses startup.
pub const SWITCH: &str = "NOEVIA_RUST_INFERENCE_BUDGET";
/// Startup line printed once when `NOEVIA_RUST_INFERENCE_BUDGET=1` (no secrets).
pub const STARTUP_LOG: &str =
    "noevia-server: Rust owns inference-budget reads and Node-free model writes (NOEVIA_RUST_INFERENCE_BUDGET=1)";
const PROC_MEMINFO: &str = "/proc/meminfo";

/// Where the figure comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Core's answer (default when switch is unset/empty/0).
    Core,
    /// Core's answer, the native figure compared beside it (test/diagnostic mode).
    Shadow,
    /// This front's figure (`NOEVIA_RUST_INFERENCE_BUDGET=1`).
    Native,
}

/// Strict opt-in parser for [`SWITCH`]: unset, empty or `0` is off (`Mode::Core`); `1` is on
/// (`Mode::Native`); any other value refuses startup without echoing the value.
pub fn parse_switch(raw: Option<&str>) -> Result<Mode, String> {
    match raw {
        None | Some("") | Some("0") => Ok(Mode::Core),
        Some("1") => Ok(Mode::Native),
        Some(_) => Err(format!("{SWITCH} must be unset, 0 or 1")),
    }
}

/// True when `source` is enabled in [`Mode::Native`].
pub fn is_native(source: Option<&(Mode, Arc<Reader>)>) -> bool {
    matches!(source, Some((Mode::Native, _)))
}

/// The settings row's source.
pub trait Rows: Send + Sync {
    /// `store.get('inference:memory-budget')` by storage class ([`Stored::Failed`] when it throws).
    fn read(&self) -> Stored;
}

/// The row in one read transaction: `SELECT value FROM settings WHERE key=?` (features.cjs settingsStore).
pub fn read_row(store: &Store) -> Stored {
    type Cols = (String, Option<Vec<u8>>, Option<i64>, Option<f64>);
    let row: Result<Option<Cols>, StoreError> = store.read(|r| {
        r.row(
            "SELECT typeof(value), \
             CASE WHEN typeof(value) IN ('text','blob') THEN CAST(value AS BLOB) END, \
             CASE WHEN typeof(value)='integer' THEN value END, \
             CASE WHEN typeof(value)='real' THEN value END \
             FROM settings WHERE key=?1",
            [budget::KEY],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
    });
    match row {
        Err(_) => Stored::Failed,
        Ok(None) => Stored::Missing,
        Ok(Some((class, bytes, integer, real))) => match class.as_str() {
            "null" => Stored::Null,
            "integer" => integer.map_or(Stored::Failed, Stored::Integer),
            "real" => real.map_or(Stored::Failed, Stored::Real),
            "text" => Stored::Text(bytes.unwrap_or_default()),
            "blob" => Stored::Blob(bytes.unwrap_or_default()),
            _ => Stored::Failed,
        },
    }
}

/// `UI_DATA_DIR/cowork.db`, opened read-only on first use and again after a failed open.
pub struct DbRows {
    data_dir: Option<PathBuf>,
    store: Mutex<Option<Arc<Store>>>,
}

impl DbRows {
    pub fn new(data_dir: Option<PathBuf>) -> DbRows {
        DbRows {
            data_dir,
            store: Mutex::new(None),
        }
    }

    fn store(&self) -> Option<Arc<Store>> {
        let mut slot = self.store.lock().ok()?;
        if let Some(s) = slot.as_ref() {
            return Some(Arc::clone(s));
        }
        let store = Arc::new(Store::open(self.data_dir.as_deref()?).ok()?);
        *slot = Some(Arc::clone(&store));
        Some(store)
    }
}

impl Rows for DbRows {
    fn read(&self) -> Stored {
        match self.store() {
            Some(store) => read_row(&store),
            None => Stored::Failed,
        }
    }
}

type Log = Arc<dyn Fn(&str) + Send + Sync>;

/// One process's `createInferenceBudget` (read side).
pub struct Reader {
    rows: Box<dyn Rows>,
    default_gib: f64,
    meminfo: PathBuf,
    memory: Mutex<Memory>,
    started: OnceLock<()>,
    log: Log,
    /// The field names the last shadow comparison found different (`None`: none made yet).
    shadow: Mutex<Option<Vec<String>>>,
}

impl std::fmt::Debug for Reader {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Reader")
            .field("default_gib", &self.default_gib)
            .finish_non_exhaustive()
    }
}

impl Reader {
    pub fn new(rows: Box<dyn Rows>, get: &impl Fn(&str) -> Option<String>) -> Reader {
        Reader {
            rows,
            default_gib: budget::default_gib(get("INFERENCE_MEMORY_BUDGET_GIB").as_deref()),
            meminfo: PathBuf::from(PROC_MEMINFO),
            memory: Mutex::new(Memory::default()),
            started: OnceLock::new(),
            // console.warn.
            log: Arc::new(|line: &str| eprintln!("{line}")),
            shadow: Mutex::new(None),
        }
    }

    /// The `/proc/meminfo` text's file (a test's).
    pub fn with_meminfo(mut self, path: &Path) -> Reader {
        self.meminfo = path.to_owned();
        self
    }

    /// Where the log lines go (stderr by default).
    pub fn with_log(mut self, log: Log) -> Reader {
        self.log = log;
        self
    }

    fn saved(&self, when: &str) -> Option<Option<f64>> {
        let stored = self.rows.read();
        let saved = self.memory.lock().ok()?.saved_gib(&stored, when);
        match saved {
            Saved::Figure(figure, line) => {
                if let Some(line) = line {
                    (self.log)(&line);
                }
                Some(figure)
            }
            Saved::Unsupported => None,
        }
    }

    /// `savedGib(' at startup')`, once (the first [`Reader::get`] makes it if nobody did).
    pub fn start(&self) {
        self.started.get_or_init(|| {
            let _ = self.saved(" at startup");
        });
    }

    /// `get()`, blocking (one SQLite read, one small file read). `None`: a row this port cannot hold.
    pub fn get(&self) -> Option<Figure> {
        self.start();
        // `range()` first, then `savedGib()`, as core's `get()`.
        let text = std::fs::read(&self.meminfo).map(|b| String::from_utf8_lossy(&b).into_owned());
        let r = budget::range(budget::host_ram_gib(text.as_deref().map_err(|_| ())));
        let saved = self.saved("")?;
        Some(budget::figure(saved, self.default_gib, r))
    }

    /// [`Reader::get`] off the async workers.
    pub async fn get_async(self: &Arc<Self>) -> Option<Figure> {
        let me = Arc::clone(self);
        tokio::task::spawn_blocking(move || me.get()).await.ok()?
    }

    /// `inferenceBudget.budgetGib()`.
    pub async fn budget_gib(self: &Arc<Self>) -> Option<f64> {
        Some(self.get_async().await?.budget_gib)
    }

    /// Shadow: compares core's figure object with the native one and logs the names of the fields that
    /// differ, only when that list changes (and once when they agree again). Returns the list.
    pub fn compare(&self, core: Option<&JValue>, native: Option<&Figure>) -> Vec<String> {
        let names = differing_fields(core, native.map(Figure::to_json).as_ref());
        if let Ok(mut last) = self.shadow.lock() {
            if last.as_ref() != Some(&names) {
                if !names.is_empty() {
                    (self.log)(&format!(
                        "[inference-budget] native budget differs from core's in {}",
                        names.join(",")
                    ));
                } else if last.is_some() {
                    (self.log)("[inference-budget] native budget agrees with core's");
                }
                *last = Some(names.clone());
            }
        }
        names
    }

    /// [`Reader::compare`] in the background against core's answer (`None`: core gave none).
    pub fn shadow(self: &Arc<Self>, core: Option<JValue>) {
        let me = Arc::clone(self);
        tokio::spawn(async move {
            let native = me.get_async().await;
            me.compare(core.as_ref(), native.as_ref());
        });
    }
}

/// The names of the fields of core's `get()` object that the native one does not equal (in core's key
/// order). Core gave nothing: `["core"]`; the port has no figure: `["native"]`.
pub fn differing_fields(core: Option<&JValue>, native: Option<&JValue>) -> Vec<String> {
    const FIELDS: [&str; 7] = [
        "budgetGib",
        "source",
        "defaultGib",
        "minGib",
        "maxGib",
        "hostRamGib",
        "limited",
    ];
    let (core, native) = match (core, native) {
        (None, None) => return Vec::new(),
        (None, Some(_)) => return vec!["core".into()],
        (Some(_), None) => return vec!["native".into()],
        (Some(c), Some(n)) => (c, n),
    };
    let show = js_json::wtf16::stringify;
    FIELDS
        .iter()
        .filter(|k| show(core.get(k)) != show(native.get(k)))
        .map(|k| (*k).to_owned())
        .collect()
}

/// Builds the per-server figure source from `get` (one [`Reader`] per `Config`/`Maint`, with its
/// own `lastKnown` memory and `UI_DATA_DIR`). Returns `Ok(None)` when [`SWITCH`] is off, `Ok(Some)`
/// when `1`, and `Err` on any other value.
pub fn build_source(
    get: &impl Fn(&str) -> Option<String>,
) -> Result<Option<(Mode, Arc<Reader>)>, String> {
    let mode = parse_switch(get(SWITCH).as_deref())?;
    if mode == Mode::Core {
        return Ok(None);
    }
    let dir = get("UI_DATA_DIR")
        .filter(|d| !d.is_empty())
        .map(PathBuf::from);
    Ok(Some((
        mode,
        Arc::new(Reader::new(Box::new(DbRows::new(dir)), get)),
    )))
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing
    )]
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct Script(Mutex<Vec<Stored>>, AtomicUsize);
    impl Rows for Script {
        fn read(&self) -> Stored {
            self.1.fetch_add(1, Ordering::SeqCst);
            let mut rows = self.0.lock().unwrap();
            if rows.len() > 1 {
                rows.remove(0)
            } else {
                rows.first().cloned().unwrap_or(Stored::Missing)
            }
        }
    }

    fn text(s: &str) -> Stored {
        Stored::Text(s.as_bytes().to_vec())
    }

    fn reader(
        rows: Vec<Stored>,
        env: Option<&str>,
        meminfo: &str,
    ) -> (Reader, Arc<Mutex<Vec<String>>>, tempdir::Dir) {
        let dir = tempdir::Dir::new();
        let file = dir.path().join("meminfo");
        std::fs::write(&file, meminfo).unwrap();
        let logs = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&logs);
        let env = env.map(str::to_owned);
        let r = Reader::new(
            Box::new(Script(Mutex::new(rows), AtomicUsize::new(0))),
            &move |k: &str| {
                (k == "INFERENCE_MEMORY_BUDGET_GIB")
                    .then(|| env.clone())
                    .flatten()
            },
        )
        .with_meminfo(&file)
        .with_log(Arc::new(move |l: &str| {
            sink.lock().unwrap().push(l.to_owned())
        }));
        (r, logs, dir)
    }

    /// A throwaway directory (std only).
    mod tempdir {
        pub struct Dir(std::path::PathBuf);
        impl Dir {
            pub fn new() -> Dir {
                use std::sync::atomic::{AtomicUsize, Ordering};
                static N: AtomicUsize = AtomicUsize::new(0);
                let p = std::env::temp_dir().join(format!(
                    "qa-inference-budget-{}-{}",
                    std::process::id(),
                    N.fetch_add(1, Ordering::SeqCst)
                ));
                std::fs::create_dir_all(&p).unwrap();
                Dir(p)
            }
            pub fn path(&self) -> &std::path::Path {
                &self.0
            }
        }
        impl Drop for Dir {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
    }

    const HOST_64: &str = "MemTotal:       67108864 kB\n";

    #[test]
    fn the_switch_is_strict_and_defaults_to_core() {
        assert_eq!(parse_switch(None).unwrap(), Mode::Core);
        assert_eq!(parse_switch(Some("")).unwrap(), Mode::Core);
        assert_eq!(parse_switch(Some("0")).unwrap(), Mode::Core);
        assert_eq!(parse_switch(Some("1")).unwrap(), Mode::Native);
        for bad in [
            "true",
            "on",
            "yes",
            "native",
            "Native",
            "shadow",
            "2",
            " 1",
            "1 ",
            "secret-val",
        ] {
            let err = parse_switch(Some(bad)).unwrap_err();
            assert!(err.contains(SWITCH), "{bad:?}: {err}");
            assert!(
                !err.contains("secret-val"),
                "error must not echo value: {err}"
            );
        }
    }

    #[test]
    fn the_first_get_makes_the_startup_read_then_one_read_per_get() {
        let (r, logs, _dir) = reader(
            vec![Stored::Failed, text(r#"{"budgetGib":24}"#), Stored::Failed],
            Some("8"),
            HOST_64,
        );
        let f = r.get().unwrap();
        assert_eq!((f.budget_gib, f.admin, f.default_gib), (24.0, true, 8.0));
        assert_eq!(
            logs.lock().unwrap().as_slice(),
            ["[inference-budget] saved budget could not be read at startup; using deployment limit."]
        );
        // The script repeats its last row: a failing read keeps the last known figure, logged once.
        assert_eq!(r.get().unwrap().budget_gib, 24.0);
        assert_eq!(r.get().unwrap().budget_gib, 24.0);
        assert_eq!(logs.lock().unwrap().len(), 2);
        assert_eq!(
            logs.lock().unwrap()[1],
            "[inference-budget] saved budget could not be read; using the last known figure."
        );
    }

    #[test]
    fn start_reads_once() {
        let (r, _logs, _dir) = reader(
            vec![text(r#"{"budgetGib":30}"#), Stored::Missing],
            None,
            HOST_64,
        );
        r.start();
        r.start();
        // The start-up read took the first row; the get reads the second.
        let f = r.get().unwrap();
        assert_eq!((f.budget_gib, f.admin), (16.0, false));
    }

    #[test]
    fn an_unreadable_meminfo_is_the_wide_range() {
        let (r, _logs, dir) = reader(vec![text(r#"{"budgetGib":100}"#)], None, HOST_64);
        let r = r.with_meminfo(&dir.path().join("qa-no-such-file"));
        let f = r.get().unwrap();
        assert_eq!(
            (f.budget_gib, f.range.max_gib, f.range.host_ram_gib),
            (100.0, 1_000_000.0, None)
        );
    }

    #[test]
    fn a_row_the_port_cannot_hold_is_no_figure() {
        let (r, _logs, _dir) = reader(
            vec![Stored::Missing, text(r#"{"budgetGib":1e999}"#)],
            None,
            HOST_64,
        );
        assert!(r.get().is_none());
    }

    #[test]
    fn shadow_names_fields_and_logs_on_change_only() {
        let (r, logs, _dir) = reader(vec![Stored::Missing], None, HOST_64);
        let native = r.get().unwrap();
        let same = native.to_json();
        assert!(r.compare(Some(&same), Some(&native)).is_empty());
        assert!(
            logs.lock().unwrap().is_empty(),
            "agreement from the start is not logged"
        );
        let core = JValue::obj([
            ("budgetGib", JValue::Num(12.0)),
            ("source", JValue::from("admin")),
            ("defaultGib", JValue::Num(16.0)),
            ("minGib", JValue::Num(2.0)),
            ("maxGib", JValue::Num(1_000_000.0)),
            ("hostRamGib", JValue::Num(64.0)),
            ("limited", JValue::Bool(false)),
        ]);
        assert_eq!(
            r.compare(Some(&core), Some(&native)),
            ["budgetGib", "source"]
        );
        r.compare(Some(&core), Some(&native));
        assert!(r.compare(None, Some(&native)) == ["core"]);
        assert!(r.compare(Some(&same), None) == ["native"]);
        assert!(r.compare(Some(&same), Some(&native)).is_empty());
        let logs = logs.lock().unwrap();
        assert_eq!(
            logs.as_slice(),
            [
                "[inference-budget] native budget differs from core's in budgetGib,source",
                "[inference-budget] native budget differs from core's in core",
                "[inference-budget] native budget differs from core's in native",
                "[inference-budget] native budget agrees with core's",
            ]
        );
        // Field names only: never a figure.
        assert!(logs.iter().all(|l| !l.contains("12") && !l.contains("16")));
    }
}
