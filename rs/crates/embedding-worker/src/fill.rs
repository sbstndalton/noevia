//! Hash-bound missing-chunk fill, with Core's batch-to-single refusal isolation.
//! Concrete adapters live in sqlite/http; these interfaces also support synthetic
//! fixtures without real model or production access.
use crate::{Batch, Control, Index, Target, Task};
use prompt_framing::embedding_input::{self, Kind, Profile};
use std::collections::BTreeSet;
#[derive(Clone, Debug)]
pub struct Row {
    pub id: i64,
    pub hash: String,
    pub text: Vec<u16>,
}
pub trait Store: Sync {
    /// None means an unavailable/removed index. Never open with CREATE here.
    fn missing(
        &self,
        index: &Index,
        target: &Target,
        limit: usize,
        exclude: &BTreeSet<i64>,
    ) -> Result<Option<Vec<Row>>, String>;
    fn remaining(&self, index: &Index, target: &Target) -> Result<usize, String>;
    /// Recheck config version, cancellation, tenant/project lifecycle and each
    /// (id, hash) inside the write transaction. Ensure/re-read the model/profile
    /// slot and skip width mismatches. Count only actual published vectors.
    fn publish(
        &self,
        index: &Index,
        target: &Target,
        rows: &[Row],
        vectors: &[Vec<f32>],
        version: u64,
        control: &Control,
    ) -> Result<usize, String>;
    fn current(&self, version: u64, control: &Control) -> bool;
}
pub trait Embed: Sync {
    fn authorize<'a>(&'a self, control: &'a Control) -> Task<'a, Result<(), String>> {
        Box::pin(async move {
            if control.stopped() || control.suspended() {
                Err("embedding work suspended".into())
            } else {
                Ok(())
            }
        })
    }
    /// Holds the vectors of a batch that could not be published because ownership was not
    /// confirmed, so the retry does not embed it again (sbstndalton/noevia#2363).
    fn keep(&self, _target: &Target, _input: &[Vec<u16>], _vectors: Vec<Vec<f32>>) {}
    /// Takes the kept vectors of exactly this target and input.
    fn take_kept(&self, _target: &Target, _input: &[Vec<u16>]) -> Option<Vec<Vec<f32>>> {
        None
    }
    /// Already framed UTF-16 input. HTTP adapter must preserve JS JSON surrogate
    /// semantics, send only to the target endpoint, and never forward inference
    /// credentials to an explicit base URL. It owns ordered/empty-batch fallback
    /// from rag.cjs embedFramed and request cancellation/bounds.
    fn embed<'a>(
        &'a self,
        target: &'a Target,
        input: &'a [Vec<u16>],
        control: &'a Control,
    ) -> Task<'a, Result<Vec<Vec<f32>>, String>>;
}
pub struct Filler<S, E> {
    pub store: S,
    pub embedder: E,
}
impl<S: Store, E: Embed> Filler<S, E> {
    async fn embed_rows(
        &self,
        index: &Index,
        target: &Target,
        rows: &[Row],
        version: u64,
        control: &Control,
    ) -> Result<usize, String> {
        if control.stopped() || !self.store.current(version, control) {
            return Ok(0);
        }
        let profile =
            Profile::try_from(target.profile.as_str()).map_err(|_| "unknownProfile".to_owned())?;
        let input: Vec<_> = rows
            .iter()
            .map(|row| embedding_input::frame(profile, Kind::Document, &row.text, None))
            .collect();
        self.embedder.authorize(control).await?;
        let vectors = match self.embedder.take_kept(target, &input) {
            Some(vectors) => vectors,
            None => self.embedder.embed(target, &input, control).await?,
        };
        if control.stopped() || !self.store.current(version, control) {
            return Ok(0);
        }
        if vectors.len() != rows.len()
            || vectors
                .iter()
                .any(|v| v.is_empty() || v.iter().any(|n| !n.is_finite()))
        {
            return Err("invalidVectors".into());
        }
        let published = match self.embedder.authorize(control).await {
            Ok(()) => self
                .store
                .publish(index, target, rows, &vectors, version, control),
            Err(error) => Err(error),
        };
        if published.is_err() && control.suspended() && !control.stopped() {
            self.embedder.keep(target, &input, vectors);
        }
        published
    }
    pub async fn fill(
        &self,
        index: &Index,
        target: &Target,
        limit: usize,
        exclude: &BTreeSet<i64>,
        version: u64,
        control: &Control,
    ) -> Result<Option<Batch>, String> {
        let Some(rows) = self.store.missing(index, target, limit, exclude)? else {
            return Ok(None);
        };
        let mut embedded = 0;
        let mut refused = vec![];
        if !rows.is_empty() {
            match self
                .embed_rows(index, target, &rows, version, control)
                .await
            {
                Ok(n) => embedded = n,
                Err(error) => {
                    if control.stopped() || control.suspended() {
                        return Err(error);
                    }
                    for row in &rows {
                        match self
                            .embed_rows(index, target, std::slice::from_ref(row), version, control)
                            .await
                        {
                            Ok(n) => embedded += n,
                            Err(_) => refused.push(row.id),
                        }
                    }
                }
            }
        }
        Ok(Some(Batch {
            embedded,
            attempted: rows.len(),
            refused,
            remaining: self.store.remaining(index, target)?,
        }))
    }
}
