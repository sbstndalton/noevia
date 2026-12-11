//! `noevia-model add <ref>`: the whole pipeline without a screen, over this service's own API.
//!
//! It reads the repository, plans the placement and, only with `--apply`, downloads the file with
//! that placement and writes its settings. It never starts a tune, loads a model or changes which
//! model is in use: going live stays a person's decision after evaluations.
//!
//! Every step is one JSON line. Running it again for a model that already has settings changes
//! nothing.

use serde_json::{json, Value};
use std::time::Duration;

pub const USAGE: &str =
    "usage: noevia-model add <owner/repo[:QUANT] | owner/repo/file.gguf | Hugging Face URL> \
[--mode single-gpu|all-gpus] [--apply] [--budget-gib N] [--wait-minutes N]";
/// The most files planned while looking for one that fits.
const MAX_TRIES: usize = 8;
const ANSWER_CAP: usize = 8 * 1024 * 1024;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(120);

/// The command line.
#[derive(Clone, Debug, PartialEq)]
pub struct Args {
    pub repo: String,
    pub file: Option<String>,
    pub quant: Option<String>,
    pub mode: String,
    pub apply: bool,
    pub budget_gib: Option<f64>,
    pub wait: Duration,
}

/// `owner/repo`, with an optional file path or `:QUANT`, also as a Hugging Face URL.
fn reference(text: &str) -> Option<(String, Option<String>, Option<String>)> {
    let text = [
        "https://huggingface.co/",
        "https://hf.co/",
        "huggingface.co/",
        "hf.co/",
    ]
    .iter()
    .find_map(|p| text.strip_prefix(p))
    .unwrap_or(text);
    if text.contains("://") || text.contains(['?', '#', ' ', '\n']) {
        return None;
    }
    let (text, quant) = match text.rsplit_once(':') {
        Some((head, quant)) if !quant.is_empty() && !quant.contains('/') => {
            (head, Some(quant.to_owned()))
        }
        _ => (text, None),
    };
    let mut parts = text.trim_end_matches('/').splitn(3, '/');
    let (owner, name) = (parts.next()?, parts.next()?);
    let word = |s: &str| {
        !s.is_empty()
            && s != "."
            && s != ".."
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    };
    if !word(owner) || !word(name) {
        return None;
    }
    let file = match parts.next() {
        None => None,
        Some(rest) => {
            let rest = ["blob/main/", "resolve/main/", "tree/main/"]
                .iter()
                .find_map(|p| rest.strip_prefix(p))
                .unwrap_or(rest);
            let ok = rest.to_ascii_lowercase().ends_with(".gguf")
                && rest.split('/').all(|p| !matches!(p, "" | "." | ".."));
            Some(ok.then(|| rest.to_owned())?)
        }
    };
    Some((format!("{owner}/{name}"), file, quant))
}

pub fn parse(args: &[String]) -> Result<Args, &'static str> {
    let mut args = args.iter();
    if args.next().map(String::as_str) != Some("add") {
        return Err(USAGE);
    }
    let (repo, file, quant) = args.next().and_then(|r| reference(r)).ok_or(USAGE)?;
    let mut out = Args {
        repo,
        file,
        quant,
        mode: "all-gpus".into(),
        apply: false,
        budget_gib: None,
        wait: Duration::from_secs(4 * 3600),
    };
    while let Some(flag) = args.next() {
        match flag.as_str() {
            "--apply" => out.apply = true,
            "--mode" => {
                out.mode = args
                    .next()
                    .filter(|m| matches!(m.as_str(), "single-gpu" | "all-gpus"))
                    .ok_or(USAGE)?
                    .clone();
            }
            "--budget-gib" => {
                out.budget_gib = Some(
                    args.next()
                        .and_then(|n| n.parse::<f64>().ok())
                        .filter(|n| n.is_finite() && *n > 0.0)
                        .ok_or(USAGE)?,
                );
            }
            "--wait-minutes" => {
                let minutes = args
                    .next()
                    .and_then(|n| n.parse::<u64>().ok())
                    .filter(|n| (1..=7 * 24 * 60).contains(n))
                    .ok_or(USAGE)?;
                out.wait = Duration::from_secs(minutes * 60);
            }
            _ => return Err(USAGE),
        }
    }
    Ok(out)
}

/// The service to talk to.
pub struct Service {
    base: String,
    token: String,
    client: reqwest::Client,
    /// Between two looks at a download.
    pub poll: Duration,
}

impl Service {
    pub fn new(base: &str, token: &str) -> Result<Self, &'static str> {
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .timeout(REQUEST_TIMEOUT)
            .build()
            .map_err(|_| "the HTTP client is unavailable")?;
        Ok(Self {
            base: base.trim_end_matches('/').to_owned(),
            token: token.to_owned(),
            client,
            poll: Duration::from_secs(5),
        })
    }

    async fn ask(
        &self,
        method: reqwest::Method,
        path: &str,
        body: Option<Value>,
    ) -> Result<(u16, Value), String> {
        let silent = || format!("the model service did not answer {path}");
        let mut request = self.client.request(method, format!("{}{path}", self.base));
        if !self.token.is_empty() {
            request = request.header("x-model-loader-token", &self.token);
        }
        if let Some(body) = body {
            request = request
                .header(reqwest::header::CONTENT_TYPE, "application/json")
                .body(body.to_string());
        }
        let mut response = request.send().await.map_err(|_| silent())?;
        let status = response.status().as_u16();
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|_| silent())? {
            if bytes.len().saturating_add(chunk.len()) > ANSWER_CAP {
                return Err(silent());
            }
            bytes.extend_from_slice(&chunk);
        }
        Ok((
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        ))
    }

    async fn get(&self, path: &str) -> Result<(u16, Value), String> {
        self.ask(reqwest::Method::GET, path, None).await
    }

    async fn post(&self, path: &str, body: Value) -> Result<(u16, Value), String> {
        self.ask(reqwest::Method::POST, path, Some(body)).await
    }
}

fn refusal(what: &str, status: u16, body: &Value) -> String {
    let why = ["detail", "error"]
        .iter()
        .find_map(|k| body.get(*k).and_then(Value::as_str))
        .unwrap_or("no reason given");
    format!("{what} was refused ({status}): {why}")
}

fn segment(text: &str) -> String {
    text.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
                char::from(b).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

/// One downloadable build in the repository.
#[derive(Clone, Debug, PartialEq)]
struct Build {
    file: String,
    /// Set only for a split build: every listed group has a base name, sharded or not.
    shard_set: Option<String>,
    quant: String,
    bytes: u64,
}

fn builds(listing: &Value) -> Vec<Build> {
    let text = |v: &Value, k: &str| {
        v.get(k)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    listing
        .get("groups")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|g| g.get("projector") != Some(&Value::Bool(true)))
        .filter_map(|g| {
            let files = g.get("files")?.as_array()?;
            let file = text(files.first()?, "path");
            let bytes = g.get("bytes").and_then(Value::as_u64).unwrap_or_else(|| {
                files
                    .iter()
                    .filter_map(|f| f.get("bytes").and_then(Value::as_u64))
                    .sum()
            });
            file.to_ascii_lowercase().ends_with(".gguf").then(|| Build {
                file,
                shard_set: g
                    .get("shards")
                    .and_then(Value::as_u64)
                    .map(|_| text(g, "shardBase")),
                quant: text(g, "quant"),
                bytes,
            })
        })
        .collect()
}

/// The builds to try, best first: the named one, or else every build from the largest down.
fn wanted(args: &Args, mut all: Vec<Build>) -> Vec<Build> {
    if let Some(file) = &args.file {
        all.retain(|b| &b.file == file);
    } else if let Some(quant) = &args.quant {
        all.retain(|b| b.quant.eq_ignore_ascii_case(quant));
    }
    all.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.file.cmp(&b.file)));
    all.truncate(MAX_TRIES);
    all
}

fn plan_line(plan: &Value) -> Value {
    let keep = |k: &str| plan.get(k).cloned().unwrap_or(Value::Null);
    json!({
        "step": "plan",
        "file": keep("file"),
        "quant": keep("quant"),
        "mode": keep("mode"),
        "fits": keep("fits"),
        "problem": keep("problem"),
        "devices": keep("devices"),
        "keptFree": keep("keptFree"),
        "estimate": keep("estimate"),
        "preset": keep("preset"),
        "reasons": keep("reasons"),
        "card": keep("card"),
    })
}

fn done(applied: bool, state: &str) -> Value {
    json!({
        "step": "done",
        "state": state,
        "applied": applied,
        "autotune": "never started here: it waits for an owner's OK",
        "promoted": false,
    })
}

/// Runs the pipeline, one JSON line per step. `Ok(2)`: nothing fits.
pub async fn add(
    service: &Service,
    args: &Args,
    mut say: impl FnMut(Value),
) -> Result<i32, String> {
    let (status, listing) = service
        .get(&format!("/api/v1/search/repo?repo={}", segment(&args.repo)))
        .await?;
    if status != 200 || listing.get("error").and_then(Value::as_str).is_some() {
        return Err(refusal("reading the repository", status, &listing));
    }
    let candidates = wanted(args, builds(&listing));
    if candidates.is_empty() {
        return Err("the repository has no GGUF build matching that reference".into());
    }
    let mut chosen = None;
    for build in candidates {
        let mut request = json!({"repo": args.repo, "file": build.file, "mode": args.mode});
        if let (Some(gib), Some(map)) = (args.budget_gib, request.as_object_mut()) {
            map.insert("budgetGib".into(), json!(gib));
        }
        let (status, plan) = service.post("/api/v1/plan", request).await?;
        if status != 200 {
            return Err(refusal("planning", status, &plan));
        }
        say(plan_line(&plan));
        if plan.get("fits") == Some(&Value::Bool(true)) {
            chosen = Some(build);
            break;
        }
    }
    let Some(build) = chosen else {
        say(done(false, "nothing fits this machine in that mode"));
        return Ok(2);
    };
    if !args.apply {
        say(done(
            false,
            "dry run: pass --apply to download and set it up",
        ));
        return Ok(0);
    }
    let name = build.file.rsplit('/').next().unwrap_or(&build.file);
    let section =
        crate::setup::section_for(name).ok_or("that file is not one a model is registered from")?;
    let settings = format!("/api/v1/sections/{}", segment(&section));
    let (status, current) = service.get(&settings).await?;
    if status != 200 {
        return Err(refusal("reading the settings", status, &current));
    }
    if current.get("exists") == Some(&Value::Bool(true)) {
        say(done(false, "already set up: nothing changed"));
        return Ok(0);
    }
    let mut request = json!({"repo": args.repo, "target": "", "placement": args.mode});
    if let Some(map) = request.as_object_mut() {
        match &build.shard_set {
            Some(base) => map.insert("shardBase".into(), json!(base)),
            None => map.insert("path".into(), json!(build.file)),
        };
    }
    let (status, queued) = service.post("/api/v1/downloads", request).await?;
    if status != 200 {
        return Err(refusal("the download", status, &queued));
    }
    say(json!({"step": "download", "section": section, "queued": queued.get("queued")}));
    wait_for(service, args, &queued).await?;
    let body = match args.budget_gib {
        Some(gib) => json!({ "budgetGib": gib }),
        None => json!({}),
    };
    let (status, written) = service
        .post(&format!("{settings}/safe-defaults"), body)
        .await?;
    if status != 200 {
        return Err(refusal("writing the settings", status, &written));
    }
    say(json!({"step": "settings", "section": section, "placement": written.get("placement")}));
    say(done(
        true,
        "downloaded and set up; the engine reads the settings at its next preset reload",
    ));
    Ok(0)
}

/// Waits until every queued file's download is done.
async fn wait_for(service: &Service, args: &Args, queued: &Value) -> Result<(), String> {
    let files: Vec<&str> = queued
        .get("queued")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let started = tokio::time::Instant::now();
    loop {
        let (status, list) = service.get("/api/v1/downloads").await?;
        if status != 200 {
            return Err(refusal("reading the downloads", status, &list));
        }
        let jobs = list.get("jobs").and_then(Value::as_array);
        let mut waiting = 0;
        for file in &files {
            // The newest job of that file.
            let name = file.rsplit('/').next().unwrap_or(file);
            let state = jobs.into_iter().flatten().rfind(|j| {
                j.get("repo").and_then(Value::as_str) == Some(args.repo.as_str())
                    && j.get("filename")
                        .and_then(Value::as_str)
                        .and_then(|f| f.rsplit('/').next())
                        == Some(name)
            });
            match state.and_then(|j| j.get("status")).and_then(Value::as_str) {
                Some("done") => {}
                Some("queued" | "downloading") => waiting += 1,
                other => {
                    return Err(format!(
                        "the download of {name} ended as {}",
                        other.unwrap_or("unknown")
                    ))
                }
            }
        }
        if waiting == 0 {
            return Ok(());
        }
        if started.elapsed() >= args.wait {
            return Err("still downloading at the time limit; run the same command again".into());
        }
        tokio::time::sleep(service.poll).await;
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn line(text: &str) -> Vec<String> {
        text.split_whitespace().map(str::to_owned).collect()
    }

    #[test]
    fn references() {
        let r = |t: &str| reference(t);
        let own = |f: Option<&str>, q: Option<&str>| {
            Some(("o/r".to_owned(), f.map(str::to_owned), q.map(str::to_owned)))
        };
        assert_eq!(r("o/r"), own(None, None));
        assert_eq!(r("o/r:Q4_K_M"), own(None, Some("Q4_K_M")));
        assert_eq!(r("o/r/d/m.gguf"), own(Some("d/m.gguf"), None));
        assert_eq!(
            r("https://huggingface.co/o/r/blob/main/m.gguf"),
            own(Some("m.gguf"), None)
        );
        assert_eq!(r("hf.co/o/r"), own(None, None));
        for bad in [
            "o",
            "o/..",
            "o/r/../x.gguf",
            "o/r/readme.md",
            "https://elsewhere.invalid/o/r",
            "o/r?x=1",
        ] {
            assert_eq!(r(bad), None, "{bad}");
        }
    }

    #[test]
    fn the_default_is_a_dry_run() {
        let args = parse(&line("add o/r")).unwrap();
        assert!(!args.apply);
        assert_eq!(args.mode, "all-gpus");
        let args = parse(&line(
            "add o/r --mode single-gpu --apply --budget-gib 24 --wait-minutes 5",
        ))
        .unwrap();
        assert!(args.apply);
        assert_eq!(args.mode, "single-gpu");
        assert_eq!(args.budget_gib, Some(24.0));
        assert_eq!(args.wait, Duration::from_secs(300));
        for bad in [
            "",
            "add",
            "remove o/r",
            "add o/r --mode both",
            "add o/r --promote",
            "add o/r --budget-gib -1",
        ] {
            assert!(parse(&line(bad)).is_err(), "{bad}");
        }
    }
}
