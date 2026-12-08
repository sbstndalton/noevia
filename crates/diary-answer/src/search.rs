//! The chunk index as the context assembler's vector search: `diary_retrieval`'s `Retriever`
//! behind `diary_core::assembler::Search`. A search that fails (raised, query not embedded, query
//! error, or no vector index for entries that exist) is `SearchFailed`: the assembler then builds
//! no context, so nothing is answered or saved (noevia#2979).

use std::sync::{Arc, Mutex};

use diary_core::assembler::{Hit, Search, SearchFailed, SearchOutcome};
use diary_retrieval::index::{Embedder, Kind, Retriever, SearchStatus};
use diary_retrieval::{Publication, Target};

/// An embedder shared by the index and the migration.
pub struct Shared<E>(pub Arc<E>);

impl<E: Embedder> Embedder for Shared<E> {
    fn active(&self) -> Target {
        self.0.active()
    }
    fn embed(&self, target: &Target, texts: &[&str], kind: Kind) -> Result<Vec<Vec<f64>>, String> {
        self.0.embed(target, texts, kind)
    }
}

pub struct IndexSearch<E: Embedder, P: Publication> {
    pub retriever: Mutex<Retriever<E, P>>,
}

impl<E: Embedder, P: Publication> Search for IndexSearch<E, P> {
    fn search(
        &self,
        query: &str,
        top_k: i64,
        min_score: f64,
        with_ids: bool,
    ) -> Result<SearchOutcome, SearchFailed> {
        let mut r = self
            .retriever
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let found = r.search(query, top_k, min_score, with_ids);
        let failed = match &found {
            Ok((_, None)) => false,
            Ok((_, Some(SearchStatus::IndexUnavailable))) => r.holds_entries().unwrap_or(true),
            Ok((_, Some(_))) | Err(_) => true,
        };
        match found {
            Ok((hits, status)) if !failed => Ok(SearchOutcome {
                hits: hits
                    .into_iter()
                    .map(|h| Hit {
                        id: h.id,
                        day: h.day,
                        header: h.header,
                        text: h.text,
                        score: h.score,
                    })
                    .collect(),
                status: status.map(|s| s.as_str().to_owned()),
            }),
            _ => Err(SearchFailed),
        }
    }
}
