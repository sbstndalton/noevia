//! noevia#2979: a failed search is `SearchFailed` (the assembler then builds no context); a diary
//! with nothing to search, or no match, is not a failure. Synthetic data only.

use std::path::Path;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex};

use diary_answer::search::IndexSearch;
use diary_core::assembler::Search;
use diary_retrieval::index::{Embedder, Kind, Options, Retriever};
use diary_retrieval::{NoGuard, Target};

const OK: u8 = 0;
const DOWN: u8 = 1;
const WRONG_WIDTH: u8 = 2;
const OTHER_MODEL: u8 = 3;

struct Fake(Arc<AtomicU8>);

impl Embedder for Fake {
    fn active(&self) -> Target {
        let model = if self.0.load(Ordering::SeqCst) == OTHER_MODEL {
            "qa-embed-b"
        } else {
            "qa-embed-a"
        };
        Target::new(None, model, "embeddinggemma-2")
    }
    fn embed(&self, _: &Target, texts: &[&str], _: Kind) -> Result<Vec<Vec<f64>>, String> {
        match self.0.load(Ordering::SeqCst) {
            DOWN => Err("synthetic outage".into()),
            WRONG_WIDTH => Ok(texts.iter().map(|_| vec![1.0]).collect()),
            _ => Ok(texts.iter().map(|_| vec![1.0, 0.5, 0.25]).collect()),
        }
    }
}

type TestResult = Result<(), Box<dyn std::error::Error>>;

#[test]
fn failures_are_told_apart_from_nothing_to_find() -> TestResult {
    let mode = Arc::new(AtomicU8::new(OK));
    let retriever = Retriever::open(
        Path::new(":memory:"),
        Fake(mode.clone()),
        NoGuard,
        Options::default(),
    )?;
    let index = IndexSearch {
        retriever: Mutex::new(retriever),
    };
    let hits = |min: f64| {
        index
            .search("QA line", 8, min, false)
            .map(|o| o.hits.len())
            .ok()
    };
    assert_eq!(hits(0.0), Some(0), "an empty diary has nothing to search");
    index
        .retriever
        .lock()
        .map_err(|_| "poisoned")?
        .reindex_file(
            "2031-03.md",
            Some("## Monday, March 3, 2031\n\n### 08:10\n\n**Me:** QA line.\n"),
        )?;
    assert_eq!(hits(0.0), Some(1));
    assert_eq!(hits(1.5), Some(0), "no match is not a failure");
    for (failing, why) in [
        (DOWN, "embedding outage"),
        (WRONG_WIDTH, "wrong vector width"),
        (OTHER_MODEL, "no vectors for the active model"),
    ] {
        mode.store(failing, Ordering::SeqCst);
        assert_eq!(hits(0.0), None, "{why}");
    }
    Ok(())
}
