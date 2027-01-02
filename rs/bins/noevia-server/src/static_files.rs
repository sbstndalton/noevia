//! The built web client, ported from core server/static-files.cjs and server/spa-routes.cjs.
//!
//! Hashed files under /assets/ and /v2-assets/ ([`named_by_content`]) are immutable for a year
//! and skip per-request `fs::metadata` once cached in memory; .html and /version.json are no-store
//! (iOS standalone shells, noevia#311; the stale-shell guard); everything else is no-cache with an
//! ETag (the first 27 base64url characters of the body's sha256, `-br`/`-gzip` suffixed for an
//! encoded body). Text files over 1 KiB are offered brotli (quality 8) or gzip (level 9),
//! compressed lazily once per requested encoding per file version and kept in memory. A file of the build wins; otherwise a
//! client place (`/c/<id>`, `/settings/<section>`, ... spa-routes.cjs CLIENT_ROUTES) gets
//! index.html; a browser navigation to any other page gets index.html with a 404 (#1469);
//! anything else a JSON 404.
//!
//! `NOEVIA_UI_V2_DEFAULT=1` (config.rs `ui_v2_default`, PB29): the shell the two paragraphs above
//! send is `ui-v2.html` instead of `index.html` (same no-store rule, it is an .html file), and the
//! classic-only paths (`/index.html`, `/ui/classic*`, `/ui/v2*`, an `/assets/*` file the build no
//! longer has) answer a 302 to `/` instead of a 404. A file of the build still wins, so `/ui-v2.html`,
//! `/v2-assets/*` and the manifest are unchanged. 302, not 308: it is a rollback-able switch and a
//! browser keeps a permanent redirect for good, which would outlive the flip back. Without a
//! `ui-v2.html` in the build the switch changes nothing (the classic shell is the only one there is).
//!
//! Only canonical paths are answered here ([`canonical`]); a path whose URL parsing in Node could
//! differ (dot segments, backslashes, characters WHATWG URL would percent-encode, `//`) is left
//! to Node, which stays the authority on those.

use crate::reply;
use axum::body::Body;
use axum::http::{header, HeaderMap, HeaderValue, Method, Response, StatusCode};
use base64::Engine as _;
use bytes::Bytes;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io::Write as _;
use std::path::{Path, PathBuf};
#[cfg(test)]
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::SystemTime;

const IMMUTABLE: &str = "public, max-age=31536000, immutable";
const REVALIDATE: &str = "no-cache";
const NO_STORE: &str = "no-store";
const V2_SHELL: &str = "ui-v2.html";

/// The old classic-only places a GET/HEAD answers with a redirect to `/` under NOEVIA_UI_V2_DEFAULT=1,
/// when no file of the build is at that path: the classic shell, the old `/ui/classic` and `/ui/v2`
/// places (and anything below them), and a classic hashed asset the build no longer has.
fn is_classic_only(path: &str) -> bool {
    let trimmed = path.strip_suffix('/').unwrap_or(path);
    let under = |base: &str| {
        trimmed == base
            || path
                .strip_prefix(base)
                .is_some_and(|rest| rest.starts_with('/'))
    };
    trimmed == "/index.html"
        || under("/ui/classic")
        || under("/ui/v2")
        || path.starts_with("/assets/")
}

/// Whether the name of a file directly in /v2-assets/ was made from its content, so that the same
/// address can never mean another file: `<name>-<8 of A-Z a-z 0-9 _ ->.<ext>` from the bundler or
/// `<name>-<10 hex>.<ext>` from web/scripts/build.cjs. The ending has to hold a digit or a capital:
/// `page-settings.js` has the same shape and no hash. The rare hash without either is asked about
/// each time, as every file was before. Nothing in a folder below counts (the logos have plain names).
/// core/server/static-files.cjs `namedByContent` has the same rule.
fn named_by_content(url_path: &str) -> bool {
    let Some(name) = url_path.strip_prefix("/v2-assets/") else {
        return false;
    };
    let Some((stem, ext)) = name.split_once('.') else {
        return false;
    };
    if name.contains('/') || ext.is_empty() || !ext.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return false;
    }
    // The last `len` bytes, where a name and a dash stand before them.
    let ending = |len: usize| {
        let at = stem.len().checked_sub(len)?;
        let front = stem.get(..at)?.strip_suffix('-')?;
        let hash = stem.get(at..)?;
        (!front.is_empty()).then_some(hash.as_bytes())
    };
    let telling = |hash: &[u8]| {
        hash.iter()
            .any(|b| b.is_ascii_digit() || b.is_ascii_uppercase())
    };
    ending(8).is_some_and(|h| {
        telling(h)
            && h.iter()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
    }) || ending(10).is_some_and(|h| {
        telling(h)
            && h.iter()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(b))
    })
}

fn redirect_to_root() -> Response<Body> {
    let mut res = Response::new(Body::empty());
    *res.status_mut() = StatusCode::FOUND;
    let h = res.headers_mut();
    reply::security_headers(h, false);
    h.insert(header::LOCATION, HeaderValue::from_static("/"));
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static(NO_STORE));
    h.insert(header::CONTENT_LENGTH, HeaderValue::from(0));
    res
}

fn content_type(ext: &str) -> &'static str {
    match ext {
        ".html" => "text/html; charset=utf-8",
        ".js" => "text/javascript; charset=utf-8",
        ".css" => "text/css; charset=utf-8",
        ".svg" => "image/svg+xml",
        ".png" => "image/png",
        ".woff2" => "font/woff2",
        ".woff" => "font/woff",
        ".ico" => "image/x-icon",
        ".json" => "application/json",
        ".txt" => "text/plain; charset=utf-8",
        ".webmanifest" => "application/manifest+json",
        _ => "application/octet-stream",
    }
}

fn compressible(ext: &str) -> bool {
    matches!(
        ext,
        ".html" | ".js" | ".css" | ".svg" | ".json" | ".txt" | ".webmanifest"
    )
}

/// Node path.extname: the last `.` of the file name that is not its first character.
fn extname(path: &Path) -> String {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    match name.rfind('.') {
        Some(i) if i > 0 => name.get(i..).unwrap_or("").to_string(),
        _ => String::new(),
    }
}

/// True when Node's WHATWG URL parsing leaves this path exactly as received, so resolving it here
/// gives the file Node would serve.
pub fn canonical(path: &str) -> bool {
    if !path.starts_with('/') || path.starts_with("//") || path.contains("//") {
        return false;
    }
    let ok_byte = |b: u8| b.is_ascii_alphanumeric() || b"-._~!$&'()*+,;=:@/%".contains(&b);
    if !path.bytes().all(ok_byte) {
        return false;
    }
    path.split('/').all(|seg| {
        let s = seg.to_ascii_lowercase().replace("%2e", ".");
        s != "." && s != ".."
    })
}

/// spa-routes.cjs isProtocolPath: endpoints no person navigates to, which keep JSON 404s.
fn is_protocol_path(p: &str) -> bool {
    p == "/api"
        || ["/api/", "/assets/", "/remote.php", "/dav", "/.well-known"]
            .iter()
            .any(|prefix| p.starts_with(prefix))
}

/// spa-routes.cjs isBrowserNavigation: a top-level page load. `Sec-Fetch-Dest` decides where the
/// browser sends it; otherwise an Accept header naming text/html.
fn is_browser_navigation(headers: &HeaderMap) -> bool {
    // Node joins repeated headers with ", " for both (sec-fetch-dest is not a set-cookie style list).
    let joined = |name: &str| -> Option<String> {
        let values: Vec<&str> = headers
            .get_all(name)
            .iter()
            .map(|v| v.to_str().unwrap_or(""))
            .collect();
        (!values.is_empty()).then(|| values.join(", "))
    };
    match joined("sec-fetch-dest") {
        Some(dest) if !dest.is_empty() => dest == "document",
        _ => joined("accept").is_some_and(|a| a.contains("text/html")),
    }
}

/// spa-routes.cjs isClientRoute.
pub fn is_client_route(p: &str) -> bool {
    if p.len() > 700 {
        return false;
    }
    if p.starts_with("/api/") || p == "/api" || p.starts_with("/assets/") {
        return false;
    }
    if p.contains('\\') || p.starts_with("//") {
        return false;
    }
    if p == "/" {
        return true;
    }
    // ^/models/[^/]{1,600}$ (no optional trailing slash).
    if let Some(seg) = p.strip_prefix("/models/") {
        if !seg.is_empty() && seg.chars().count() <= 600 && !seg.contains('/') {
            return true;
        }
    }
    // Every other pattern allows one trailing slash.
    let t = p.strip_suffix('/').unwrap_or(p);
    let Some(t) = t.strip_prefix('/') else {
        return false;
    };
    let segs: Vec<&str> = t.split('/').collect();
    let id = |s: &str| {
        (1..=120).contains(&s.len())
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    };
    let section = |s: &str| {
        let mut b = s.bytes();
        matches!(b.next(), Some(c) if c.is_ascii_lowercase())
            && s.len() <= 40
            && b.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
    };
    const PLACES: &[&str] = &[
        "chat",
        "projects",
        "diary",
        "archived",
        "code",
        "models",
        "settings",
        "customise",
        "customize",
        "plugins",
        "spaces",
        "coworkers",
    ];
    const CUSTOMISE: &[&str] = &["customise", "customize", "plugins"];
    const CUSTOMISE_TABS: &[&str] = &["skills", "connectors", "plugins", "mcp", "connected"];
    const PROJECT_TABS: &[&str] = &["new", "chats", "sources", "research", "code", "browser"];
    match segs.as_slice() {
        [one] => PLACES.contains(one) || *one == "c" || *one == "p" || *one == "device",
        ["c", x] | ["p", x] | ["spaces", x] | ["coworkers", x] => id(x),
        ["spaces", x, page] => id(x) && id(page),
        ["p", x, tab] => id(x) && PROJECT_TABS.contains(tab),
        ["settings", s] => section(s),
        [c, tab] => CUSTOMISE.contains(c) && CUSTOMISE_TABS.contains(tab),
        _ => false,
    }
}

fn is_immutable_path(url_path: &str) -> bool {
    url_path.starts_with("/assets/") || named_by_content(url_path)
}

struct Entry {
    mtime: Option<SystemTime>,
    size: u64,
    body: Bytes,
    ext: String,
    etag: String,
    can_compress: bool,
    br: OnceLock<Option<Bytes>>,
    gzip: OnceLock<Option<Bytes>>,
}

impl Entry {
    fn compressed(&self) -> bool {
        self.can_compress
    }

    fn encoded(&self, enc: Encoding) -> Option<Bytes> {
        if !self.can_compress {
            return None;
        }
        match enc {
            Encoding::Br => self.br.get_or_init(|| brotli(&self.body)).clone(),
            Encoding::Gzip => self.gzip.get_or_init(|| gzip(&self.body)).clone(),
        }
    }

    #[cfg(test)]
    fn has_br(&self) -> bool {
        self.br.get().is_some()
    }

    #[cfg(test)]
    fn has_gzip(&self) -> bool {
        self.gzip.get().is_some()
    }
}

fn etag_of(body: &[u8]) -> String {
    let digest = Sha256::digest(body);
    let b64 = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(digest);
    format!("\"{}\"", b64.get(..27).unwrap_or(&b64))
}

fn brotli(body: &[u8]) -> Option<Bytes> {
    let mut out = Vec::with_capacity(body.len() / 3);
    {
        let mut w = brotli::CompressorWriter::new(&mut out, 4096, 8, 22);
        w.write_all(body).ok()?;
        w.flush().ok()?;
    }
    Some(Bytes::from(out))
}

fn gzip(body: &[u8]) -> Option<Bytes> {
    let mut e = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::new(9));
    e.write_all(body).ok()?;
    e.finish().ok().map(Bytes::from)
}

#[derive(Clone)]
pub struct StaticFiles {
    root: PathBuf,
    /// NOEVIA_UI_V2_DEFAULT=1: serve `ui-v2.html` as the shell (see the module docs).
    v2_default: bool,
    cache: Arc<Mutex<HashMap<PathBuf, Arc<Entry>>>>,
    #[cfg(test)]
    stat_calls: Arc<AtomicUsize>,
}

#[derive(Clone, Copy)]
enum Encoding {
    Br,
    Gzip,
}

/// static-files.cjs encodingFor: a coding is accepted unless its first `q=` parameter is 0.
fn accepted(headers: &HeaderMap) -> (bool, bool) {
    let raw = headers
        .get_all(header::ACCEPT_ENCODING)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .collect::<Vec<_>>()
        .join(", ");
    let (mut br, mut gz) = (false, false);
    for part in raw.split(',') {
        let mut items = part.split(';').map(|s| s.trim().to_ascii_lowercase());
        let name = items.next().unwrap_or_default();
        let q_zero = items
            .find(|p| p.starts_with("q="))
            .map(|q| {
                let v = q.get(2..).unwrap_or("").trim();
                v.is_empty() || v.parse::<f64>().is_ok_and(|n| n == 0.0)
            })
            .unwrap_or(false);
        if name.is_empty() || q_zero {
            continue;
        }
        if name == "br" {
            br = true;
        }
        if name == "gzip" {
            gz = true;
        }
    }
    (br, gz)
}

impl StaticFiles {
    pub fn new(root: PathBuf) -> Self {
        // Node joins onto an absolute DIST_DIR; a relative one is taken from the working dir.
        let root = std::path::absolute(&root).unwrap_or(root);
        StaticFiles {
            root,
            v2_default: false,
            cache: Arc::new(Mutex::new(HashMap::new())),
            #[cfg(test)]
            stat_calls: Arc::new(AtomicUsize::new(0)),
        }
    }

    fn metadata(&self, file: &Path) -> std::io::Result<std::fs::Metadata> {
        #[cfg(test)]
        self.stat_calls.fetch_add(1, Ordering::SeqCst);
        std::fs::metadata(file)
    }

    fn cached_immutable(&self, file: &Path) -> Option<Arc<Entry>> {
        self.cache.lock().ok()?.get(file).cloned()
    }

    /// NOEVIA_UI_V2_DEFAULT: make the new UI the shell the front serves (off by default).
    #[must_use]
    pub fn with_v2_default(mut self, on: bool) -> Self {
        self.v2_default = on;
        self
    }

    /// The name of the shell file: `ui-v2.html` when the switch is on and the build has it.
    fn shell(&self) -> &'static str {
        if self.v2_default && self.root.join(V2_SHELL).is_file() {
            V2_SHELL
        } else {
            "index.html"
        }
    }

    /// The file of the build a canonical URL path names, if it is one.
    pub fn resolve(&self, url_path: &str) -> Option<PathBuf> {
        let rel = if url_path == "/" {
            self.shell()
        } else {
            // A trailing slash never names a file (Node's stat of `file/` fails).
            if url_path.ends_with('/') {
                return None;
            }
            url_path.trim_start_matches('/')
        };
        let file = self.root.join(rel);
        match self.metadata(&file) {
            Ok(m) if m.is_file() => Some(file),
            _ => None,
        }
    }

    fn entry(&self, file: &Path) -> std::io::Result<Arc<Entry>> {
        self.entry_for(file, false)
    }

    fn entry_for(&self, file: &Path, immutable: bool) -> std::io::Result<Arc<Entry>> {
        if immutable {
            if let Some(e) = self.cached_immutable(file) {
                return Ok(e);
            }
        }
        let meta = self.metadata(file)?;
        let mtime = meta.modified().ok();
        if let Ok(cache) = self.cache.lock() {
            if let Some(e) = cache.get(file) {
                if e.mtime == mtime && e.size == meta.len() {
                    return Ok(Arc::clone(e));
                }
            }
        }
        let body = Bytes::from(std::fs::read(file)?);
        let ext = extname(file);
        let can_compress = compressible(&ext) && body.len() > 1024;
        let entry = Arc::new(Entry {
            mtime,
            size: meta.len(),
            etag: etag_of(&body),
            body,
            ext,
            can_compress,
            br: OnceLock::new(),
            gzip: OnceLock::new(),
        });
        if let Ok(mut cache) = self.cache.lock() {
            cache.insert(file.to_path_buf(), Arc::clone(&entry));
        }
        Ok(entry)
    }

    fn send(
        &self,
        method: &Method,
        headers: &HeaderMap,
        file: &Path,
        url_path: &str,
        status: StatusCode,
    ) -> std::io::Result<Response<Body>> {
        let entry = self.entry_for(file, is_immutable_path(url_path))?;
        Ok(self.send_entry(method, headers, &entry, url_path, status))
    }

    fn send_entry(
        &self,
        method: &Method,
        headers: &HeaderMap,
        entry: &Entry,
        url_path: &str,
        status: StatusCode,
    ) -> Response<Body> {
        let hashed = is_immutable_path(url_path);
        let (br_ok, gz_ok) = accepted(headers);
        let requested_encoding = if entry.can_compress {
            if br_ok {
                Some(Encoding::Br)
            } else if gz_ok {
                Some(Encoding::Gzip)
            } else {
                None
            }
        } else {
            None
        };
        let candidate_encoding = match requested_encoding {
            Some(Encoding::Br) if matches!(entry.br.get(), Some(None)) => None,
            Some(Encoding::Gzip) if matches!(entry.gzip.get(), Some(None)) => None,
            other => other,
        };
        let cache_control = if hashed {
            IMMUTABLE
        } else if entry.ext == ".html" || url_path == "/version.json" {
            NO_STORE
        } else {
            REVALIDATE
        };
        let etag_for = |enc: Option<Encoding>| match enc {
            Some(Encoding::Br) => format!("{}-br\"", entry.etag.trim_end_matches('"')),
            Some(Encoding::Gzip) => format!("{}-gzip\"", entry.etag.trim_end_matches('"')),
            None => entry.etag.clone(),
        };
        let candidate_etag = etag_for(candidate_encoding);
        let mut res = Response::new(Body::empty());
        let h = res.headers_mut();
        reply::security_headers(h, false);
        h.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static(content_type(&entry.ext)),
        );
        h.insert(
            header::CACHE_CONTROL,
            HeaderValue::from_static(cache_control),
        );
        if let Ok(v) = HeaderValue::from_str(&candidate_etag) {
            h.insert(header::ETAG, v);
        }
        if entry.compressed() {
            h.insert(header::VARY, HeaderValue::from_static("Accept-Encoding"));
        }
        let tags: Vec<String> = headers
            .get_all(header::IF_NONE_MATCH)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .collect::<Vec<_>>()
            .join(",")
            .split(',')
            .map(|t| {
                let t = t.trim();
                t.strip_prefix("W/").unwrap_or(t).to_string()
            })
            .collect();
        // The app's not-found page is the shell sent as a 404 (#1469): a 304 would drop the status.
        if status == StatusCode::OK && tags.iter().any(|t| *t == candidate_etag || t == "*") {
            *res.status_mut() = StatusCode::NOT_MODIFIED;
            return res;
        }
        let (encoding, body) = match candidate_encoding {
            Some(enc) => match entry.encoded(enc) {
                Some(b) => (Some(enc), b),
                None => (None, entry.body.clone()),
            },
            None => (None, entry.body.clone()),
        };
        let h = res.headers_mut();
        if encoding.is_none() && candidate_encoding.is_some() {
            if let Ok(v) = HeaderValue::from_str(&entry.etag) {
                h.insert(header::ETAG, v);
            }
        }
        match encoding {
            Some(Encoding::Br) => {
                h.insert(header::CONTENT_ENCODING, HeaderValue::from_static("br"));
            }
            Some(Encoding::Gzip) => {
                h.insert(header::CONTENT_ENCODING, HeaderValue::from_static("gzip"));
            }
            None => {}
        }
        h.insert(header::CONTENT_LENGTH, HeaderValue::from(body.len()));
        *res.status_mut() = status;
        if method != Method::HEAD {
            *res.body_mut() = Body::from(body);
        }
        res
    }

    /// spa-routes.cjs createStaticFallback for a canonical GET/HEAD path.
    pub fn serve(&self, method: &Method, headers: &HeaderMap, path: &str) -> Response<Body> {
        // Warm immutable hashed assets skip both `self.shell()` and `fs::metadata`.
        if is_immutable_path(path) && !path.ends_with('/') && canonical(path) {
            let file = self.root.join(path.trim_start_matches('/'));
            if let Some(entry) = self.cached_immutable(&file) {
                return self.send_entry(method, headers, &entry, path, StatusCode::OK);
            }
        }
        let shell = self.shell();
        let v2 = shell == V2_SHELL;
        // PB29: the classic shell itself is never served once v2 is the default (a file of the
        // build still wins for every other path, so the removal commit can delete classic assets).
        let found = if v2 && path.trim_end_matches('/') == "/index.html" {
            None
        } else {
            self.resolve(path)
        };
        if v2 && found.is_none() && is_classic_only(path) {
            return redirect_to_root();
        }
        if found.is_none() && !is_client_route(path) {
            // #1469: a browser navigation to an unknown page gets the shell with a 404, so the app
            // shows its own not-found page; a script's fetch, a tool, or a protocol path keeps the
            // JSON 404.
            if !is_protocol_path(path) && is_browser_navigation(headers) {
                let index = self.root.join(shell);
                if let Ok(res) = self.send(method, headers, &index, "/", StatusCode::NOT_FOUND) {
                    return res;
                }
            }
            return reply::error(StatusCode::NOT_FOUND, "not found", false);
        }
        let (file, url_path) = match found {
            Some(f) => (f, path),
            None => (self.root.join(shell), "/"),
        };
        match self.send(method, headers, &file, url_path, StatusCode::OK) {
            Ok(res) => res,
            Err(_) => reply::error(StatusCode::INTERNAL_SERVER_ERROR, "read error", false),
        }
    }

    /// Load the build and pre-warm brotli in the background so modern browsers do not wait;
    /// gzip is still populated lazily only if a gzip-only client asks for it.
    pub fn warm(&self) {
        let me = self.clone();
        tokio::task::spawn_blocking(move || me.walk(&me.root.clone()));
    }

    fn walk(&self, dir: &Path) {
        let Ok(items) = std::fs::read_dir(dir) else {
            return;
        };
        for item in items.flatten() {
            let Ok(kind) = item.file_type() else { continue };
            if kind.is_dir() {
                self.walk(&item.path());
            } else if kind.is_file() {
                if let Ok(entry) = self.entry(&item.path()) {
                    let _ = entry.encoded(Encoding::Br);
                }
            }
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn client_routes_match_spa_routes_cjs() {
        for p in [
            "/",
            "/chat",
            "/chat/",
            "/projects",
            "/c",
            "/c/",
            "/c/abc_1-2",
            "/p",
            "/p/x",
            "/p/x/chats",
            "/p/x/browser/",
            "/settings/models",
            "/settings/a-1",
            "/customise/skills",
            "/plugins/connected/",
            "/models/foo",
            "/models/a%2Fb",
            "/device",
            "/device/",
            "/spaces",
            "/spaces/",
            "/spaces/abc_1-2",
            "/spaces/abc/def/",
            "/coworkers",
            "/coworkers/abc-1/",
        ] {
            assert!(is_client_route(p), "{p}");
        }
        for p in [
            "/api/x",
            "/api",
            "/assets/a.js",
            "/nope",
            "/c/a/b",
            "/p/x/other",
            "/settings/Models",
            "/settings/1a",
            "/models/a/",
            "//c",
            "/c\\x",
            "/customise/other",
            "/chat//",
            "/x/skills",
            "/spaces/a b",
            "/spaces/a.b",
            "/spaces/a/b/c",
            "/coworkers/a/b",
            "/coworkers//a",
        ] {
            assert!(!is_client_route(p), "{p}");
        }
        assert!(!is_client_route(&format!("/c/{}", "a".repeat(121))));
        assert!(is_client_route(&format!("/settings/a{}", "b".repeat(39))));
        assert!(!is_client_route(&format!("/settings/a{}", "b".repeat(40))));
        assert!(!is_client_route(&format!("/models/{}", "a".repeat(701))));
    }

    /// tests/fixtures/client-routes.json is spa-routes.cjs isClientRoute's answer for each path
    /// (generated with node from noevia-core at contracts/http/core.ref).
    #[test]
    fn client_routes_agree_with_node_fixture() {
        let raw = include_str!("../tests/fixtures/client-routes.json");
        let cases: Vec<(String, bool)> = serde_json::from_str(raw).unwrap();
        assert!(cases.len() > 60);
        for (p, want) in cases {
            assert_eq!(is_client_route(&p), want, "{p}");
        }
    }

    #[test]
    fn canonical_paths() {
        for p in [
            "/",
            "/assets/a-1.js",
            "/c/x",
            "/models/a%2Fb",
            "/.well-known/x",
        ] {
            assert!(canonical(p), "{p}");
        }
        for p in [
            "/../x",
            "/a/./b",
            "/a/%2e%2E/b",
            "/a/%2E",
            "//x",
            "/a//b",
            "/a\\b",
            "/a b",
            "/a{b",
            "/a\"b",
            "x",
            "/a|b",
            "/é",
        ] {
            assert!(!canonical(p), "{p}");
        }
    }

    #[test]
    fn accept_encoding_parse() {
        let h = |v: &str| {
            let mut m = HeaderMap::new();
            m.insert(header::ACCEPT_ENCODING, HeaderValue::from_str(v).unwrap());
            accepted(&m)
        };
        assert_eq!(h("gzip, deflate, br"), (true, true));
        assert_eq!(h("br;q=0, gzip"), (false, true));
        assert_eq!(h("br;q=0.0, gzip;q="), (false, false));
        assert_eq!(h("BR;q=0.5"), (true, false));
        assert_eq!(h("*"), (false, false));
        assert_eq!(accepted(&HeaderMap::new()), (false, false));
    }

    #[test]
    fn etag_shape() {
        // Node: '"' + sha256(body).base64url.slice(0, 27) + '"'
        assert_eq!(etag_of(b"hello"), "\"LPJNul-wow4m6DsqxbninhsWHlw\"");
    }

    #[test]
    fn classic_only_paths() {
        for p in [
            "/index.html",
            "/index.html/",
            "/ui/classic",
            "/ui/classic/x",
            "/ui/v2",
            "/ui/v2/",
            "/ui/v2/chat",
            "/assets/a-1.js",
            "/assets/",
        ] {
            assert!(is_classic_only(p), "{p}");
        }
        for p in [
            "/",
            "/ui-v2.html",
            "/ui/v22",
            "/ui/classical",
            "/ui",
            "/v2-assets/a.js",
            "/api/x",
            "/dav/x",
            "/index.html.bak",
            "/c/abc",
            "/assetsx",
        ] {
            assert!(!is_classic_only(p), "{p}");
        }
    }

    /// The same list as core/server/static-files.test.cjs.
    #[test]
    fn named_by_content_only_where_the_name_holds_a_hash() {
        for p in [
            "/v2-assets/v2-DQWTtMpP.js",
            "/v2-assets/v2--av9g06C.css",
            "/v2-assets/Agents-DB-pCW3m.js",
            "/v2-assets/NovieChat-ennZ_B22.js",
            "/v2-assets/onest-latin-wght-BXvespbm.woff2",
            "/v2-assets/v2-boot-c611003436.js",
        ] {
            assert!(named_by_content(p), "{p}");
        }
        for p in [
            "/v2-assets/logo/planet/icon-180.png",
            "/v2-assets/logo/planet/mark-BXvespbm.svg",
            "/v2-assets/page-settings.js",
            "/v2-assets/app.js",
            "/v2-assets/icon-180.png",
            "/v2-assets/-BXvespbm.js",
            "/v2-assets/v2-BXvespbm",
            "/v2-assets/v2-BXvespbm.",
            "/v2-assets/v2-BXvespbm.js.map",
            "/v2-assets/v2-boot-c61100343z.js",
            "/v2-assets/",
            "/v2-boot-c611003436.js",
            "/x/v2-assets/v2-BXvespbm.js",
        ] {
            assert!(!named_by_content(p), "{p}");
        }
    }

    #[test]
    fn extname_like_node() {
        assert_eq!(extname(Path::new("/a/b.c.js")), ".js");
        assert_eq!(extname(Path::new("/a/.hidden")), "");
        assert_eq!(extname(Path::new("/a/noext")), "");
    }

    fn req_headers(accept_encoding: Option<&str>, if_none_match: Option<&str>) -> HeaderMap {
        let mut h = HeaderMap::new();
        if let Some(ae) = accept_encoding {
            h.insert(header::ACCEPT_ENCODING, HeaderValue::from_str(ae).unwrap());
        }
        if let Some(inm) = if_none_match {
            h.insert(header::IF_NONE_MATCH, HeaderValue::from_str(inm).unwrap());
        }
        h
    }

    async fn read_body(res: Response<Body>) -> Bytes {
        use http_body_util::BodyExt as _;
        res.into_body().collect().await.unwrap().to_bytes()
    }

    fn decode_br(data: &[u8]) -> Vec<u8> {
        use std::io::Read as _;
        let mut out = Vec::new();
        brotli::Decompressor::new(data, 4096)
            .read_to_end(&mut out)
            .unwrap();
        out
    }

    fn decode_gzip(data: &[u8]) -> Vec<u8> {
        use std::io::Read as _;
        let mut out = Vec::new();
        flate2::read::GzDecoder::new(data)
            .read_to_end(&mut out)
            .unwrap();
        out
    }

    #[tokio::test]
    async fn lazy_per_encoding_compression_and_byte_exact_parity() {
        let dir = tempfile::tempdir().unwrap();
        let v2_assets = dir.path().join("v2-assets");
        std::fs::create_dir_all(&v2_assets).unwrap();

        let js_a = format!("export const a = '{}';\n", "alpha-beta-gamma-".repeat(120));
        let js_b = format!("export const b = '{}';\n", "delta-epsilon-zeta-".repeat(120));
        let js_c = format!("export const c = '{}';\n", "eta-theta-iota-".repeat(120));
        let file_a = v2_assets.join("app-1234abcd.js");
        let file_b = v2_assets.join("mod-5678efab.js");
        let file_c = v2_assets.join("warm-90abcdef.js");
        std::fs::write(&file_a, &js_a).unwrap();
        std::fs::write(&file_b, &js_b).unwrap();
        std::fs::write(&file_c, &js_c).unwrap();

        let sf = StaticFiles::new(dir.path().to_path_buf());
        let base_etag_a = etag_of(js_a.as_bytes());
        let br_etag_a = format!("{}-br\"", base_etag_a.trim_end_matches('"'));
        let gz_etag_a = format!("{}-gzip\"", base_etag_a.trim_end_matches('"'));

        // 1. Cold `br` request computes ONLY brotli — gzip stays uninitialized.
        let res = sf.serve(
            &Method::GET,
            &req_headers(Some("br, gzip"), None),
            "/v2-assets/app-1234abcd.js",
        );
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(
            res.headers().get(header::CONTENT_ENCODING).unwrap(),
            "br"
        );
        assert_eq!(
            res.headers().get(header::VARY).unwrap(),
            "Accept-Encoding"
        );
        assert_eq!(res.headers().get(header::ETAG).unwrap(), br_etag_a.as_str());
        assert_eq!(
            res.headers().get(header::CACHE_CONTROL).unwrap(),
            IMMUTABLE
        );
        assert!(res.headers().contains_key(header::CONTENT_SECURITY_POLICY));
        let cached_a = sf.cached_immutable(&file_a).unwrap();
        assert!(cached_a.has_br());
        assert!(!cached_a.has_gzip());
        let br_bytes = read_body(res).await;
        assert_eq!(decode_br(&br_bytes), js_a.as_bytes());

        // 2. Subsequent `gzip`-only request lazily computes gzip without touching br.
        let res_gz = sf.serve(
            &Method::GET,
            &req_headers(Some("gzip"), None),
            "/v2-assets/app-1234abcd.js",
        );
        assert_eq!(res_gz.status(), StatusCode::OK);
        assert_eq!(
            res_gz.headers().get(header::CONTENT_ENCODING).unwrap(),
            "gzip"
        );
        assert_eq!(
            res_gz.headers().get(header::ETAG).unwrap(),
            gz_etag_a.as_str()
        );
        assert!(cached_a.has_br());
        assert!(cached_a.has_gzip());
        let gz_bytes = read_body(res_gz).await;
        assert_eq!(decode_gzip(&gz_bytes), js_a.as_bytes());

        // 3. Reverse order: cold `gzip` request computes ONLY gzip — br stays uninitialized.
        let res_b_gz = sf.serve(
            &Method::GET,
            &req_headers(Some("gzip"), None),
            "/v2-assets/mod-5678efab.js",
        );
        assert_eq!(res_b_gz.status(), StatusCode::OK);
        let cached_b = sf.cached_immutable(&file_b).unwrap();
        assert!(!cached_b.has_br());
        assert!(cached_b.has_gzip());
        assert_eq!(decode_gzip(&read_body(res_b_gz).await), js_b.as_bytes());

        // 304 on `br` before `br` is computed returns NOT_MODIFIED without running brotli.
        let br_etag_b = format!("{}-br\"", etag_of(js_b.as_bytes()).trim_end_matches('"'));
        let res_b_304 = sf.serve(
            &Method::GET,
            &req_headers(Some("br"), Some(&br_etag_b)),
            "/v2-assets/mod-5678efab.js",
        );
        assert_eq!(res_b_304.status(), StatusCode::NOT_MODIFIED);
        assert!(!cached_b.has_br());

        // Now full `br` request computes brotli lazily and matches byte-for-byte.
        let res_b_br = sf.serve(
            &Method::GET,
            &req_headers(Some("br"), None),
            "/v2-assets/mod-5678efab.js",
        );
        assert_eq!(res_b_br.status(), StatusCode::OK);
        assert!(cached_b.has_br());
        assert!(cached_b.has_gzip());
        assert_eq!(decode_br(&read_body(res_b_br).await), js_b.as_bytes());

        // HEAD keeps encoded Content-Length with empty body.
        let res_head = sf.serve(
            &Method::HEAD,
            &req_headers(Some("br"), None),
            "/v2-assets/app-1234abcd.js",
        );
        assert_eq!(res_head.status(), StatusCode::OK);
        assert_eq!(
            res_head
                .headers()
                .get(header::CONTENT_LENGTH)
                .unwrap()
                .to_str()
                .unwrap()
                .parse::<usize>()
                .unwrap(),
            br_bytes.len()
        );
        assert!(read_body(res_head).await.is_empty());

        // `walk()` pre-warms brotli ONLY; gzip remains uninitialized until requested.
        let sf_warm = StaticFiles::new(dir.path().to_path_buf());
        sf_warm.walk(dir.path());
        let cached_c = sf_warm.cached_immutable(&file_c).unwrap();
        assert!(cached_c.has_br());
        assert!(!cached_c.has_gzip());
        let res_c_id = sf_warm.serve(
            &Method::GET,
            &req_headers(None, None),
            "/v2-assets/warm-90abcdef.js",
        );
        assert_eq!(res_c_id.status(), StatusCode::OK);
        assert!(res_c_id.headers().get(header::CONTENT_ENCODING).is_none());
        assert_eq!(
            res_c_id.headers().get(header::VARY).unwrap(),
            "Accept-Encoding"
        );
        assert_eq!(read_body(res_c_id).await.as_ref(), js_c.as_bytes());
        assert!(!cached_c.has_gzip());
    }

    #[tokio::test]
    async fn warm_immutable_assets_skip_metadata_while_mutable_paths_refresh() {
        let dir = tempfile::tempdir().unwrap();
        let v2_assets = dir.path().join("v2-assets");
        let legacy_assets = dir.path().join("assets");
        std::fs::create_dir_all(&v2_assets).unwrap();
        std::fs::create_dir_all(&legacy_assets).unwrap();

        let hashed_js = v2_assets.join("bundle-1a2b3c4d.js");
        let legacy_js = legacy_assets.join("old-1.js");
        let plain_js = v2_assets.join("page-settings.js");
        let html_file = dir.path().join(V2_SHELL);
        let version_file = dir.path().join("version.json");

        std::fs::write(&hashed_js, "console.log('immutable-v2');\n").unwrap();
        std::fs::write(&legacy_js, "console.log('immutable-legacy');\n").unwrap();
        std::fs::write(&plain_js, "console.log('mutable-v1');\n").unwrap();
        std::fs::write(&html_file, "<!doctype html><title>v1</title>").unwrap();
        std::fs::write(&version_file, "{\"version\":\"1.0.0\"}").unwrap();

        let sf = StaticFiles::new(dir.path().to_path_buf()).with_v2_default(true);

        // Cold hits populate the cache.
        assert_eq!(
            sf.serve(
                &Method::GET,
                &req_headers(Some("br"), None),
                "/v2-assets/bundle-1a2b3c4d.js",
            )
            .status(),
            StatusCode::OK
        );
        assert_eq!(
            sf.serve(
                &Method::GET,
                &req_headers(Some("br"), None),
                "/assets/old-1.js",
            )
            .status(),
            StatusCode::OK
        );

        // Remove immutable files from disk AND reset stat counter -> warm hits still succeed with 0 stats.
        std::fs::remove_file(&hashed_js).unwrap();
        std::fs::remove_file(&legacy_js).unwrap();
        sf.stat_calls.store(0, Ordering::SeqCst);

        let res_hashed = sf.serve(
            &Method::GET,
            &req_headers(Some("br"), None),
            "/v2-assets/bundle-1a2b3c4d.js",
        );
        assert_eq!(res_hashed.status(), StatusCode::OK);
        assert_eq!(
            res_hashed.headers().get(header::CACHE_CONTROL).unwrap(),
            IMMUTABLE
        );
        assert_eq!(
            read_body(res_hashed).await.as_ref(),
            b"console.log('immutable-v2');\n"
        );
        let res_legacy = sf.serve(
            &Method::GET,
            &req_headers(Some("br"), None),
            "/assets/old-1.js",
        );
        assert_eq!(res_legacy.status(), StatusCode::OK);
        assert_eq!(
            read_body(res_legacy).await.as_ref(),
            b"console.log('immutable-legacy');\n"
        );
        assert_eq!(sf.stat_calls.load(Ordering::SeqCst), 0);

        // Uncached missing /assets/* path under v2_default still redirects to `/`.
        let res_missing = sf.serve(&Method::GET, &HeaderMap::new(), "/assets/gone-9.js");
        assert_eq!(res_missing.status(), StatusCode::FOUND);
        assert_eq!(res_missing.headers().get(header::LOCATION).unwrap(), "/");

        // .html, /version.json, and non-content-hashed /v2-assets/page-settings.js stat on every hit
        // and immediately reflect on-disk updates.
        let r1_html = sf.serve(&Method::GET, &HeaderMap::new(), "/");
        assert_eq!(r1_html.headers().get(header::CACHE_CONTROL).unwrap(), NO_STORE);
        assert_eq!(
            read_body(r1_html).await.as_ref(),
            b"<!doctype html><title>v1</title>"
        );
        let r1_ver = sf.serve(&Method::GET, &HeaderMap::new(), "/version.json");
        assert_eq!(r1_ver.headers().get(header::CACHE_CONTROL).unwrap(), NO_STORE);
        assert_eq!(read_body(r1_ver).await.as_ref(), b"{\"version\":\"1.0.0\"}");
        let r1_plain = sf.serve(&Method::GET, &HeaderMap::new(), "/v2-assets/page-settings.js");
        assert_eq!(
            r1_plain.headers().get(header::CACHE_CONTROL).unwrap(),
            REVALIDATE
        );
        assert_eq!(read_body(r1_plain).await.as_ref(), b"console.log('mutable-v1');\n");

        std::fs::write(&html_file, "<!doctype html><title>v2-updated</title>").unwrap();
        std::fs::write(&version_file, "{\"version\":\"2.0.0-updated\"}").unwrap();
        std::fs::write(&plain_js, "console.log('mutable-v2-updated');\n").unwrap();
        sf.stat_calls.store(0, Ordering::SeqCst);

        let r2_html = sf.serve(&Method::GET, &HeaderMap::new(), "/");
        assert_eq!(
            read_body(r2_html).await.as_ref(),
            b"<!doctype html><title>v2-updated</title>"
        );
        let r2_ver = sf.serve(&Method::GET, &HeaderMap::new(), "/version.json");
        assert_eq!(
            read_body(r2_ver).await.as_ref(),
            b"{\"version\":\"2.0.0-updated\"}"
        );
        let r2_plain = sf.serve(&Method::GET, &HeaderMap::new(), "/v2-assets/page-settings.js");
        assert_eq!(
            read_body(r2_plain).await.as_ref(),
            b"console.log('mutable-v2-updated');\n"
        );
        assert!(sf.stat_calls.load(Ordering::SeqCst) >= 3);
    }
}
