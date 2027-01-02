//! `DownloadManager._run`, `_stream`, `_stream_parallel`, `_stream_single`, `_verify_size` and
//! the validator files, with httpx's redirect handling and `_authorize_request` (the token goes
//! only to the token origin, re-decided for every hop).
use super::{pyfmt, Chunk, Control, Downloads, Job};
use futures_util::StreamExt;
use rustix::fs::{AtFlags, Mode, OFlags};
use sha2::{Digest, Sha256};
use std::{
    io::{Read, Seek, SeekFrom, Write},
    os::fd::{AsFd, OwnedFd},
    sync::Arc,
    time::Duration,
};

/// httpx `Timeout(30.0)` for the HEAD, `Timeout(30.0, read=120.0)` for the transfers.
const CONNECT: Duration = Duration::from_secs(30);
const HEAD_READ: Duration = Duration::from_secs(30);
const GET_READ: Duration = Duration::from_secs(120);
/// httpx's `max_redirects`.
const MAX_REDIRECTS: usize = 20;
/// The error body Python quotes is its first 200 characters; this much is read for them.
const ERROR_BODY_CAP: usize = 4096;
const TOO_MANY_REDIRECTS: &str = "TooManyRedirects: Exceeded maximum allowed redirects.";
/// noevia#1960: once a single-stream body has passed the declared size, at most this much more
/// is read (and not written) to report how large it was, as `_verify_size` would.
const OVERFLOW_COUNT_CAP: i64 = 1024 * 1024;
/// noevia#1959: how many `..` steps the containment check takes before giving up.
const MAX_DEPTH: usize = 4096;

/// noevia#1959: the job's directory, opened once when the transfer starts and checked to lie
/// inside the models folder. Every later open, stat, rename and unlink of the destination, the
/// `.download` file and its validator goes through this handle with `O_NOFOLLOW`, so neither a
/// planted symlink nor a parent directory swapped for one while the job waited for a slot can
/// send the bytes (or a truncate, or an unlink) outside the models folder.
pub(super) struct Place {
    dir: OwnedFd,
    dest: String,
    pub(super) temp: String,
    validator: String,
    parallel_validator: String,
}

fn io(e: rustix::io::Errno) -> std::io::Error {
    std::io::Error::from_raw_os_error(e.raw_os_error())
}

fn identity(fd: impl AsFd) -> Result<(u64, u64), std::io::Error> {
    let st = rustix::fs::fstat(fd).map_err(io)?;
    #[allow(clippy::useless_conversion, clippy::unnecessary_cast)]
    Ok((st.st_dev as u64, st.st_ino as u64))
}

const DIR_FLAGS: OFlags = OFlags::RDONLY
    .union(OFlags::DIRECTORY)
    .union(OFlags::CLOEXEC);

/// Whether the opened directory lies inside the folder whose identity is `top`: walk `..` from
/// the handle itself; it is inside iff the walk meets that folder before the filesystem root.
fn within(top: (u64, u64), dir: &OwnedFd) -> Result<bool, std::io::Error> {
    let mut here = identity(dir)?;
    let mut cursor: Option<OwnedFd> = None;
    for _ in 0..MAX_DEPTH {
        if here == top {
            return Ok(true);
        }
        let up = rustix::fs::openat(
            cursor.as_ref().unwrap_or(dir),
            "..",
            DIR_FLAGS | OFlags::NOFOLLOW,
            Mode::empty(),
        )
        .map_err(io)?;
        let next = identity(&up)?;
        if next == here {
            return Ok(false);
        }
        here = next;
        cursor = Some(up);
    }
    Ok(false)
}

/// noevia#1967: `dest.parent.mkdir(parents=True, exist_ok=True)` one level at a time from the
/// models-folder handle. Each level is created with `mkdirat` and opened with `O_NOFOLLOW`; a
/// level that is a link is followed only after its target is checked to lie inside the models
/// folder, so a folder swapped for a link never gets anything created through it. `Ok(false)`:
/// a level leads outside (nothing was created beyond it).
pub(super) fn make_parents(root: &str, dest: &str) -> Result<bool, std::io::Error> {
    let rel = dest
        .strip_prefix(root.trim_end_matches('/'))
        .and_then(|r| r.strip_prefix('/'))
        .unwrap_or_default();
    let Some((parents, _name)) = rel.rsplit_once('/') else {
        return Ok(true); // directly in the models folder
    };
    let base = rustix::fs::open(root, DIR_FLAGS, Mode::empty()).map_err(io)?;
    let top = identity(&base)?;
    let mut stack: Vec<OwnedFd> = vec![base];
    for part in parents.split('/') {
        match part {
            "" | "." => continue,
            ".." => {
                // Every level on the stack is a real folder (links were resolved and checked),
                // so popping is the kernel's `..`; above the models folder is outside.
                if stack.len() <= 1 {
                    return Ok(false);
                }
                stack.pop();
                continue;
            }
            _ => {}
        }
        let here = stack.last().ok_or_else(|| io(rustix::io::Errno::INVAL))?;
        match rustix::fs::mkdirat(here, part, Mode::from_raw_mode(0o777)) {
            Ok(()) | Err(rustix::io::Errno::EXIST) => {}
            Err(e) => return Err(io(e)),
        }
        let next = match rustix::fs::openat(here, part, DIR_FLAGS | OFlags::NOFOLLOW, Mode::empty())
        {
            Ok(fd) => fd,
            // A link (ELOOP; some systems answer ENOTDIR for O_DIRECTORY|O_NOFOLLOW on a link):
            // follow it only when its target is inside.
            Err(rustix::io::Errno::LOOP | rustix::io::Errno::NOTDIR)
                if rustix::fs::statat(here, part, AtFlags::SYMLINK_NOFOLLOW).is_ok_and(|st| {
                    rustix::fs::FileType::from_raw_mode(st.st_mode).is_symlink()
                }) =>
            {
                let fd = rustix::fs::openat(here, part, DIR_FLAGS, Mode::empty()).map_err(io)?;
                if !within(top, &fd)? {
                    return Ok(false);
                }
                fd
            }
            Err(e) => return Err(io(e)),
        };
        stack.push(next);
    }
    Ok(true)
}

impl Place {
    /// `None` when the directory is not inside `root` (or the names cannot be used).
    pub(super) fn open(root: &str, dest: &str) -> Result<Option<Self>, std::io::Error> {
        let path = std::path::Path::new(dest);
        let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
            return Ok(None);
        };
        let Some(name) = name.to_str() else {
            return Ok(None);
        };
        let top = identity(rustix::fs::open(root, DIR_FLAGS, Mode::empty()).map_err(io)?)?;
        let dir = rustix::fs::open(parent, DIR_FLAGS, Mode::empty()).map_err(io)?;
        if !within(top, &dir)? {
            return Ok(None);
        }
        let temp = format!("{name}.download");
        Ok(Some(Self {
            dir,
            dest: name.to_owned(),
            validator: format!("{temp}.validator"),
            parallel_validator: format!("{temp}.parallel.validator"),
            temp,
        }))
    }

    fn file(&self, name: &str, flags: OFlags) -> Result<std::fs::File, std::io::Error> {
        let fd = rustix::fs::openat(
            &self.dir,
            name,
            flags | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::from_raw_mode(0o666),
        )
        .map_err(io)?;
        Ok(std::fs::File::from(fd))
    }

    /// The `.download` file's size, without following a link.
    pub(super) fn temp_len(&self) -> Result<u64, std::io::Error> {
        let st = rustix::fs::statat(&self.dir, self.temp.as_str(), AtFlags::SYMLINK_NOFOLLOW)
            .map_err(io)?;
        #[allow(clippy::cast_sign_loss)]
        Ok(st.st_size as u64)
    }

    pub(super) fn remove(&self, name: &str) {
        let _ = rustix::fs::unlinkat(&self.dir, name, AtFlags::empty());
    }

    pub(super) fn drop_validator(&self) {
        self.remove(&self.validator);
        self.remove(&self.parallel_validator);
    }

    fn install(&self) -> Result<(), std::io::Error> {
        rustix::fs::renameat(&self.dir, self.temp.as_str(), &self.dir, self.dest.as_str())
            .map_err(io)
    }
}

/// noevia#1960: a redirect may not leave https for plain http, and a redirect from a public
/// host may not land on a loopback, private, link-local or unspecified address (only literal
/// addresses and `localhost` are recognised; a public name that resolves to a private address
/// is not caught here).
pub(crate) fn redirect_refused(from: &reqwest::Url, to: &reqwest::Url) -> Option<String> {
    if from.scheme() == "https" && to.scheme() != "https" {
        return Some(format!("refused a redirect from https to {}", to.scheme()));
    }
    if internal(to) && !internal(from) {
        return Some("refused a redirect to a local or private address".into());
    }
    None
}

fn internal(url: &reqwest::Url) -> bool {
    let Some(host) = url.host_str() else {
        return true;
    };
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    match bare.parse::<std::net::IpAddr>() {
        Ok(std::net::IpAddr::V4(ip)) => internal_v4(ip),
        Ok(std::net::IpAddr::V6(ip)) => {
            let first = ip.segments().first().copied().unwrap_or(0);
            ip.to_ipv4_mapped().is_some_and(internal_v4)
                || ip.is_loopback()
                || ip.is_unspecified()
                || (first & 0xfe00) == 0xfc00
                || (first & 0xffc0) == 0xfe80
        }
        Err(_) => {
            let name = host.trim_end_matches('.').to_ascii_lowercase();
            name == "localhost" || name.ends_with(".localhost")
        }
    }
}

fn internal_v4(ip: std::net::Ipv4Addr) -> bool {
    let [a, b, ..] = ip.octets();
    ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_unspecified()
        || ip.is_broadcast()
        || (a == 100 && (64..128).contains(&b))
}

pub(super) struct Http {
    head: reqwest::Client,
    get: reqwest::Client,
}

impl Http {
    pub(super) fn new() -> Result<Self, &'static str> {
        let build = |read| {
            reqwest::Client::builder()
                .connect_timeout(CONNECT)
                .read_timeout(read)
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .map_err(|_| "download client could not be built")
        };
        Ok(Self {
            head: build(HEAD_READ)?,
            get: build(GET_READ)?,
        })
    }
}

/// How a transfer ended early: the job's cancel/pause/shutdown, or Python's `"{type}: {message}"`.
/// `Fatal` is an exception that is not an `httpx.HTTPError` (the HEAD does not swallow it).
enum Stop {
    Cancelled,
    Paused,
    Shutdown,
    Failed(String),
    Fatal(String),
}

fn control_stop(ctrl: Control) -> Stop {
    match ctrl {
        Control::Pause => Stop::Paused,
        Control::Shutdown => Stop::Shutdown,
        _ => Stop::Cancelled,
    }
}

pub(super) struct HeadInfo {
    pub(super) total: i64,
    pub(super) validator: String,
    pub(super) sha256: Option<String>,
}

/// Extract a strong 64-hex SHA-256 from a header value (rejects weak `W/` tags).
fn parse_sha256_tag(raw: &str) -> Option<String> {
    let s = pyfmt::py_strip(raw);
    if s.starts_with("W/") || s.starts_with("w/") {
        return None;
    }
    let s = s.trim_matches('"');
    if s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()) {
        Some(s.to_ascii_lowercase())
    } else {
        None
    }
}

/// Extract a strong 64-hex SHA-256 from `x-linked-etag` or non-weak `etag`.
fn sha256_from_headers(headers: &reqwest::header::HeaderMap) -> Option<String> {
    for name in ["x-linked-etag", "etag"] {
        if let Some(sha) = header_get(headers, name).and_then(|v| parse_sha256_tag(&v)) {
            return Some(sha);
        }
    }
    None
}

fn same_origin(a: &str, b: &str) -> bool {
    let (Ok(ua), Ok(ub)) = (reqwest::Url::parse(a), reqwest::Url::parse(b)) else {
        return false;
    };
    ua.scheme() == ub.scheme()
        && ua.host_str() == ub.host_str()
        && ua.port_or_known_default() == ub.port_or_known_default()
}

/// Check whether a publisher's current file matches what was saved before pausing/breaking off.
pub(super) fn check_same_file(
    saved_total: i64,
    saved_validator: &str,
    saved_sha: Option<&str>,
    cur_total: i64,
    cur_validator: &str,
    cur_sha: Option<&str>,
) -> Result<(), &'static str> {
    if saved_total > 0 && cur_total > 0 && saved_total != cur_total {
        return Err("size changed");
    }
    if let (Some(a), Some(b)) = (saved_sha, cur_sha) {
        if !a.eq_ignore_ascii_case(b) {
            return Err("sha changed");
        }
    }
    if !saved_validator.is_empty() {
        if cur_validator.is_empty() || saved_validator != cur_validator {
            return Err("validator changed");
        }
        return Ok(());
    }
    // No strong validator saved: require a matching SHA-256 from both sides.
    if let (Some(_), Some(_)) = (saved_sha, cur_sha) {
        return Ok(());
    }
    Err("no strong validator")
}

fn failed(kind: &str, message: impl std::fmt::Display) -> Stop {
    Stop::Failed(format!("{kind}: {message}"))
}

/// `repr(str)` for the characters a header can decode to.
fn py_repr(s: &str) -> String {
    let quote = if s.contains('\'') && !s.contains('"') {
        '"'
    } else {
        '\''
    };
    let mut out = String::from(quote);
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c == quote => {
                out.push('\\');
                out.push(c);
            }
            c if (c as u32) < 0x20 || (0x7f..=0xa0).contains(&(c as u32)) || c == '\u{ad}' => {
                out.push_str(&format!("\\x{:02x}", c as u32));
            }
            c => out.push(c),
        }
    }
    out.push(quote);
    out
}

/// An `OSError` as Python prints it: `"{Class}: [Errno n] {strerror}: '{path}'"`.
fn os_error(e: &std::io::Error, path: &str, other: Option<&str>) -> Stop {
    let Some(errno) = e.raw_os_error() else {
        return failed("OSError", e);
    };
    let kind = match rustix::io::Errno::from_raw_os_error(errno) {
        rustix::io::Errno::NOENT => "FileNotFoundError",
        rustix::io::Errno::ACCESS | rustix::io::Errno::PERM => "PermissionError",
        rustix::io::Errno::ISDIR => "IsADirectoryError",
        rustix::io::Errno::NOTDIR => "NotADirectoryError",
        rustix::io::Errno::EXIST => "FileExistsError",
        _ => "OSError",
    };
    let text = e.to_string();
    let strerror = text
        .rsplit_once(" (os error ")
        .map_or(text.as_str(), |(head, _)| head);
    let mut message = format!("[Errno {errno}] {strerror}: {}", py_repr(path));
    if let Some(other) = other {
        message.push_str(&format!(" -> {}", py_repr(other)));
    }
    failed(kind, message)
}

/// What an httpx error is named as. Connection refusals read as httpx's own text; other
/// transport failures keep the class name with a native description.
fn http_error(e: &reqwest::Error) -> Stop {
    if e.is_connect() {
        return failed("ConnectError", "All connection attempts failed");
    }
    if e.is_timeout() {
        return failed("ReadTimeout", "timed out");
    }
    if e.is_builder() {
        return failed("UnsupportedProtocol", "Request URL is not supported");
    }
    failed("RemoteProtocolError", e)
}

/// httpx `Headers.get`: values of one name joined with `", "`, decoded as httpx decodes the
/// whole header set (ASCII, else UTF-8, else Latin-1).
fn header_get(headers: &reqwest::header::HeaderMap, name: &str) -> Option<String> {
    let all: Vec<&[u8]> = headers
        .iter()
        .flat_map(|(k, v)| [k.as_str().as_bytes(), v.as_bytes()])
        .collect();
    let utf8 = all.iter().all(|b| std::str::from_utf8(b).is_ok());
    let decode = |b: &[u8]| -> String {
        if utf8 {
            String::from_utf8_lossy(b).into_owned()
        } else {
            b.iter().map(|&c| char::from(c)).collect()
        }
    };
    let values: Vec<String> = headers
        .get_all(name)
        .iter()
        .map(|v| decode(v.as_bytes()))
        .collect();
    if values.is_empty() {
        None
    } else {
        Some(values.join(", "))
    }
}

/// `int(x or 0)` for a Content-Length httpx has already validated.
fn length(headers: &reqwest::header::HeaderMap) -> i64 {
    header_get(headers, "content-length")
        .and_then(|v| pyfmt::py_strip(&v).parse().ok())
        .unwrap_or(0)
}

fn is_redirect(status: u16) -> bool {
    matches!(status, 301 | 302 | 303 | 307 | 308)
}

impl Downloads {
    /// Python's `_auth_headers(url)` as the request hook applies it on every hop.
    fn token_for(&self, url: &str) -> Result<Option<reqwest::header::HeaderValue>, Stop> {
        if !self.config.token_origin.allows(url) {
            return Ok(None);
        }
        match super::store::hub_auth(&self.config.database) {
            super::store::HubAuth::Absent => Ok(None),
            super::store::HubAuth::Value(v) => Ok(Some(v)),
            super::store::HubAuth::NotAscii => Err(Stop::Fatal(
                "UnicodeEncodeError: 'ascii' codec can't encode the Hugging Face token".into(),
            )),
            super::store::HubAuth::Refused => {
                Err(failed("LocalProtocolError", "Illegal header value"))
            }
            super::store::HubAuth::Failed => Err(Stop::Fatal(
                "OperationalError: the settings store could not be read".into(),
            )),
        }
    }

    /// One request with httpx's redirect following (`follow_redirects=True`): the final
    /// response, its URL, and any strong 64-hex `x-linked-etag` seen on a trusted redirect hop
    /// (same origin as the initial request or `token_origin`).
    async fn send(
        &self,
        client: &reqwest::Client,
        method: reqwest::Method,
        url: &str,
        extra: &[(&str, String)],
    ) -> Result<(reqwest::Response, String, Option<String>), Stop> {
        let initial_url = url.to_owned();
        let mut url = initial_url.clone();
        let mut method = method;
        let mut redirects = 0;
        let mut linked_sha: Option<String> = None;
        loop {
            let mut request = client.request(method.clone(), &url);
            for (name, value) in extra {
                request = request.header(*name, value);
            }
            if let Some(token) = self.token_for(&url)? {
                request = request.header("authorization", token);
            }
            let response = request.send().await.map_err(|e| http_error(&e))?;
            if linked_sha.is_none()
                && (self.config.token_origin.allows(&url) || same_origin(&initial_url, &url))
            {
                linked_sha =
                    header_get(response.headers(), "x-linked-etag").and_then(|v| parse_sha256_tag(&v));
            }
            let status = response.status().as_u16();
            let location = response.headers().get("location").cloned();
            match location {
                Some(location) if is_redirect(status) => {
                    redirects += 1;
                    if redirects > MAX_REDIRECTS {
                        return Err(Stop::Failed(TOO_MANY_REDIRECTS.into()));
                    }
                    let base = reqwest::Url::parse(&url).map_err(|_| {
                        failed("UnsupportedProtocol", "Request URL is not supported")
                    })?;
                    let target = location
                        .to_str()
                        .ok()
                        .and_then(|l| base.join(l).ok())
                        .ok_or_else(|| {
                            failed("RemoteProtocolError", "Invalid URL in location header")
                        })?;
                    if let Some(reason) = redirect_refused(&base, &target) {
                        return Err(failed("RuntimeError", reason));
                    }
                    if status == 303 && method != reqwest::Method::HEAD {
                        method = reqwest::Method::GET;
                    }
                    url = target.to_string();
                }
                _ => return Ok((response, url, linked_sha)),
            }
        }
    }

    /// Pre-flight `HEAD` used by explicit resume to verify publisher file identity and free space.
    pub(super) async fn preflight_head(&self, job: &Job) -> Result<HeadInfo, String> {
        let (head, _resolved, linked_sha) = self
            .send(&self.http.head, reqwest::Method::HEAD, &job.url, &[])
            .await
            .map_err(|s| match s {
                Stop::Failed(e) | Stop::Fatal(e) => e,
                _ => "canceled".into(),
            })?;
        let status = head.status().as_u16();
        if status >= 400 {
            return Err(format!("HTTP {status} from {}", job.url));
        }
        let headers = head.headers().clone();
        Ok(HeadInfo {
            total: length(&headers),
            validator: pyfmt::validator(&|name| header_get(&headers, name), self.now()),
            sha256: linked_sha.or_else(|| sha256_from_headers(&headers)),
        })
    }

    /// `_run(job)`: one permit of `max_concurrent_downloads`, then the transfer, the size/sha
    /// checks and the rename; cancel ends it and deletes parts, pause/shutdown stop cleanly and
    /// keep parts and progress on disk.
    pub(super) async fn run(self: Arc<Self>, job: Arc<Job>, is_resume: bool) {
        let mut ctrl = job.control.subscribe();
        let outcome = {
            let permit = tokio::select! {
                biased;
                ctrl_res = ctrl.wait_for(|c| *c != Control::Run) => Err(control_stop(ctrl_res.map(|c| *c).unwrap_or(Control::Cancel))),
                p = self.permits.clone().acquire_owned() => p.map_err(|_| failed("RuntimeError", "download slots closed")),
            };
            match permit {
                Err(stop) => Err(stop),
                Ok(_permit) => {
                    if *ctrl.borrow() != Control::Run {
                        Err(control_stop(*ctrl.borrow()))
                    } else {
                        {
                            let mut s = job.state();
                            s.status = "downloading";
                            if s.started_at.is_none() {
                                s.started_at = Some(self.now());
                            }
                            s.resume_on_start = true;
                        }
                        self.persist();
                        let res = self.stream(&job, is_resume, &mut ctrl).await;
                        match res {
                            Ok(place) => {
                                if *ctrl.borrow() != Control::Run {
                                    Err(control_stop(*ctrl.borrow()))
                                } else {
                                    // Size and SHA checks before installing (never listed before both pass).
                                    match self.verify_size(&job, &place) {
                                        Ok(()) => match self
                                            .verify_sha256(&job, place.clone(), &mut ctrl)
                                            .await
                                        {
                                            Ok(checked) => {
                                                if *ctrl.borrow() != Control::Run {
                                                    Err(control_stop(*ctrl.borrow()))
                                                } else {
                                                    place
                                                        .install()
                                                        .map(|()| {
                                                            place.drop_validator();
                                                            checked
                                                        })
                                                        .map_err(|e| {
                                                            os_error(&e, &job.temp, Some(&job.dest))
                                                        })
                                                }
                                            }
                                            Err(e) => Err(e),
                                        },
                                        Err(e) => Err(e),
                                    }
                                }
                            }
                            Err(e) => Err(e),
                        }
                    }
                }
            }
        };
        let now = self.now();
        let mut record_history = true;
        match outcome {
            Ok(checked) => {
                #[cfg(feature = "native-download-plan")]
                self.finish_pending_setup(&job, true, now).await;
                let mut s = job.state();
                s.status = "done";
                s.completed_at = Some(now);
                s.changed = false;
                s.resume_on_start = false;
                s.checksum_checked = Some(checked);
            }
            Err(Stop::Paused) => {
                record_history = false;
                let disk = self.disk_bytes(&job);
                let mut s = job.state();
                s.status = "paused";
                s.downloaded = disk;
                s.resume_on_start = false;
                s.samples.clear();
            }
            Err(Stop::Shutdown) => {
                record_history = false;
                let disk = self.disk_bytes(&job);
                let mut s = job.state();
                s.status = "queued";
                s.downloaded = disk;
                s.resume_on_start = true;
                s.samples.clear();
            }
            Err(Stop::Cancelled) => {
                #[cfg(feature = "native-download-plan")]
                self.finish_pending_setup(&job, false, now).await;
                {
                    let mut s = job.state();
                    s.status = "canceled";
                    s.completed_at = Some(now);
                    s.downloaded = 0;
                    s.chunks.clear();
                    s.validator.clear();
                    s.expected_sha256 = None;
                    s.changed = false;
                    s.resume_on_start = false;
                }
                if !self.other_job_uses_dest(&job.dest, &job.id) {
                    let place = match job.place.get() {
                        Some(place) => Some(place.clone()),
                        None => self.place(&job).ok(),
                    };
                    if let Some(place) = place {
                        place.remove(&place.temp);
                        place.drop_validator();
                    }
                }
            }
            Err(Stop::Failed(e) | Stop::Fatal(e)) => {
                #[cfg(feature = "native-download-plan")]
                self.finish_pending_setup(&job, false, now).await;
                let disk = self.disk_bytes(&job);
                let mut s = job.state();
                if s.status != "canceled" {
                    s.status = "error";
                    if e.starts_with("FileChanged:") {
                        s.changed = true;
                    }
                    s.downloaded = disk;
                    s.error = Some(e);
                    s.completed_at = Some(now);
                    s.resume_on_start = false;
                }
            }
        }
        self.persist();
        job.notify_stopped();
        if !record_history {
            return;
        }
        let (status, error, total, started, completed) = {
            let s = job.state();
            (
                s.status,
                s.error.clone(),
                s.total,
                s.started_at,
                s.completed_at,
            )
        };
        let started = started.filter(|t| *t != 0.0).unwrap_or_else(|| self.now());
        let database = self.config.database.clone();
        let (repo, filename, dest) = (job.repo_id.clone(), job.filename.clone(), job.dest.clone());
        let _ = crate::work::spawn_blocking(move || {
            super::store::record(
                &database,
                &repo,
                &filename,
                &dest,
                total,
                status,
                error.as_deref(),
                started,
                completed,
            )
        })
        .await;
    }

    /// Persist the deferred placement setup record once every shard in the section completes;
    /// any cancelled or failed shard aborts the record so nothing stale lands on disk.
    #[cfg(feature = "native-download-plan")]
    async fn finish_pending_setup(&self, job: &Job, succeeded: bool, now: f64) {
        let Some(pending) = super::lock(&job.pending_setup).clone() else {
            return;
        };
        let should_save = {
            let mut st = super::lock(&pending.state);
            if !succeeded {
                st.aborted = true;
                false
            } else {
                st.remaining = st.remaining.saturating_sub(1);
                st.remaining == 0 && !st.aborted
            }
        };
        if should_save {
            if let Some(cards) = self.cards() {
                let mut record = pending.setup.clone();
                if now.is_finite() && now > 0.0 {
                    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                    {
                        record.created_at = now as u64;
                    }
                }
                let _ = crate::work::spawn_blocking(move || cards.setups().save(&record)).await;
            }
        }
    }

    /// noevia#1959: `safe_dest` again (the folders may have changed while the job waited),
    /// then the directory handle every file operation of this job goes through.
    fn place(&self, job: &Job) -> Result<Arc<Place>, Stop> {
        let outside = || {
            failed(
                "ValueError",
                "download destination is outside the models folder",
            )
        };
        match pyfmt::safe_dest(&self.config.models_dir, &job.filename) {
            pyfmt::Dest::Inside(dest) if dest == job.dest => {}
            _ => return Err(outside()),
        }
        let parent = std::path::Path::new(&job.dest)
            .parent()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();
        let place = Place::open(&self.config.models_dir, &job.dest)
            .map_err(|e| os_error(&e, &parent, None))?
            .ok_or_else(outside)?;
        let place = Arc::new(place);
        let _ = job.place.set(place.clone());
        Ok(job.place.get().cloned().unwrap_or(place))
    }

    /// `_stream(job)`.
    async fn stream(
        &self,
        job: &Job,
        is_resume: bool,
        ctrl: &mut tokio::sync::watch::Receiver<Control>,
    ) -> Result<Arc<Place>, Stop> {
        let parent = std::path::Path::new(&job.dest).parent();
        if let Some(parent) = parent {
            // Checked before anything is created, and again on the opened folder below.
            if !matches!(
                pyfmt::safe_dest(&self.config.models_dir, &job.filename),
                pyfmt::Dest::Inside(ref d) if *d == job.dest
            ) {
                return Err(failed(
                    "ValueError",
                    "download destination is outside the models folder",
                ));
            }
            // noevia#1967: level by level from the models-folder handle, never through a link
            // that leads outside.
            match make_parents(&self.config.models_dir, &job.dest) {
                Ok(true) => {}
                Ok(false) => {
                    return Err(failed(
                        "ValueError",
                        "download destination is outside the models folder",
                    ))
                }
                Err(e) => return Err(os_error(&e, &parent.to_string_lossy(), None)),
            }
        }
        let place = self.place(job)?;
        let mut total = 0;
        let mut ranges = false;
        let mut resolved = job.url.clone();
        let mut current = String::new();
        let mut head_sha: Option<String> = None;
        let head = tokio::select! {
            biased;
            ctrl_res = ctrl.wait_for(|c| *c != Control::Run) => return Err(control_stop(ctrl_res.map(|c| *c).unwrap_or(Control::Cancel))),
            res = self.send(&self.http.head, reqwest::Method::HEAD, &job.url, &[]) => res,
        };
        let head = match head {
            Ok(head) => Some(head),
            Err(Stop::Fatal(e)) => return Err(Stop::Fatal(e)),
            Err(_) => None,
        };
        if let Some((head, url, linked_sha)) = head {
            if head.status().as_u16() < 400 {
                total = length(head.headers());
                ranges = header_get(head.headers(), "accept-ranges")
                    .is_some_and(|v| v.to_lowercase() == "bytes");
                resolved = url;
                let headers = head.headers().clone();
                current = pyfmt::validator(&|name| header_get(&headers, name), self.now());
                head_sha = linked_sha.or_else(|| sha256_from_headers(&headers));
            }
        }
        let (saved_total, saved_val, saved_sha, had_parallel, has_chunks) = {
            let s = job.state();
            (
                s.total,
                s.validator.clone(),
                s.expected_sha256.clone(),
                s.parallel,
                !s.chunks.is_empty(),
            )
        };
        if is_resume {
            if let Err(_why) = check_same_file(
                saved_total,
                &saved_val,
                saved_sha.as_deref(),
                total,
                &current,
                head_sha.as_deref(),
            ) {
                return Err(failed(
                    "FileChanged",
                    "The file changed at the publisher. Start over to download the new file.",
                ));
            }
        }
        let effective_total = if total > 0 { total } else { saved_total };
        if effective_total > 0 {
            let disk_have = if is_resume { self.disk_bytes(job) } else { 0 };
            let needed = u128::try_from((effective_total - disk_have).max(0)).unwrap_or(0);
            if let Some(free) = self.free_bytes() {
                if needed > 0 && free < needed {
                    return Err(failed(
                        "OSError",
                        "[Errno 28] No space left on device",
                    ));
                }
            }
        }
        {
            let mut s = job.state();
            if total > 0 {
                s.total = total;
            }
            if !current.is_empty() && (!is_resume || s.validator.is_empty()) {
                s.validator = current.clone();
            }
            if head_sha.is_some() && (!is_resume || s.expected_sha256.is_none()) {
                s.expected_sha256 = head_sha.clone();
            }
        }
        if is_resume && had_parallel && has_chunks && !ranges {
            return Err(failed(
                "RangesIgnored",
                "The publisher does not allow continuing from where it stopped.",
            ));
        }
        let use_parallel = if is_resume && had_parallel && has_chunks {
            ranges && effective_total > 0
        } else if is_resume && !had_parallel {
            false
        } else {
            ranges && total >= self.config.parallel_min && super::PARALLEL_CHUNKS > 1
        };
        if use_parallel {
            let val = if current.is_empty() {
                saved_val
            } else {
                current
            };
            self.parallel(job, &place, &resolved, effective_total, &val, is_resume, ctrl)
                .await?;
        } else {
            self.single(job, &place, &current, 0, is_resume, ctrl)
                .await?;
        }
        Ok(place)
    }

    /// `_stream_parallel(job, url, headers, total)`: persists each chunk's progress on disk so
    /// pausing, shutdown, or a broken connection keeps everything already written.
    #[allow(clippy::too_many_arguments)]
    async fn parallel(
        &self,
        job: &Job,
        place: &Place,
        url: &str,
        total: i64,
        validator: &str,
        is_resume: bool,
        ctrl: &mut tokio::sync::watch::Receiver<Control>,
    ) -> Result<(), Stop> {
        let can_resume_chunks = is_resume && {
            let s = job.state();
            let temp_ok = place
                .temp_len()
                .ok()
                .is_some_and(|n| i64::try_from(n).unwrap_or(0) == total);
            s.parallel && !s.chunks.is_empty() && temp_ok && s.total == total
        };
        if is_resume && validator.is_empty() && job.state().expected_sha256.is_none() {
            return Err(failed(
                "FileChanged",
                "The file changed at the publisher. Start over to download the new file.",
            ));
        }
        let now = self.now();
        if !can_resume_chunks {
            // R2-B1: parallel transfers keep their own validator file, never single()'s.
            place.remove(&place.validator);
            if !validator.is_empty() {
                write_validator_file(job, place, &place.parallel_validator, validator, total)?;
            } else {
                place.remove(&place.parallel_validator);
            }
            let file = place
                .file(&place.temp, OFlags::WRONLY | OFlags::CREATE | OFlags::TRUNC)
                .map_err(|e| os_error(&e, &job.temp, None))?;
            file.set_len(u64::try_from(total).unwrap_or(0))
                .map_err(|e| os_error(&e, &job.temp, None))?;
            let mut s = job.state();
            s.downloaded = 0;
            s.samples.push((now, 0));
            s.parallel = true;
            s.validator = validator.to_owned();
            s.chunks = super::plan_chunks(total, super::PARALLEL_CHUNKS)
                .into_iter()
                .enumerate()
                .map(|(i, (start, end))| Chunk {
                    idx: i64::try_from(i).unwrap_or(0),
                    start,
                    end,
                    downloaded: 0,
                    samples: Vec::new(),
                })
                .collect();
        } else {
            let mut s = job.state();
            let total_dl: i64 = s.chunks.iter().map(|c| c.downloaded).sum();
            s.downloaded = total_dl;
            s.samples.push((now, total_dl));
        }
        self.persist();
        let count = job.state().chunks.len();
        let mut workers: futures_util::stream::FuturesUnordered<_> = (0..count)
            .filter(|&i| {
                job.state()
                    .chunks
                    .get(i)
                    .is_some_and(|c| c.downloaded < c.size())
            })
            .map(|i| self.worker(job, place, url, i, total, validator, is_resume, ctrl.clone()))
            .collect();
        let mut outcome = Ok(());
        while let Some(r) = workers.next().await {
            if let Err(e) = r {
                let pausing = matches!(e, Stop::Paused | Stop::Shutdown);
                if outcome.is_ok() || matches!(e, Stop::Cancelled) {
                    outcome = Err(e);
                }
                if !pausing {
                    break;
                }
            }
        }
        drop(workers);
        if let Err(Stop::Cancelled) = outcome {
            if !self.other_job_uses_dest(&job.dest, &job.id) {
                place.remove(&place.temp);
                place.drop_validator();
            }
        } else if let Err(Stop::Failed(ref msg)) = outcome {
            // Keep partial file and chunk state on any drop, timeout, incomplete stream, or resume
            // failure. Only a fresh start where the server rejects the range protocol itself
            // cleans up the empty/unusable allocation (matches legacy oracle tests).
            let fresh_protocol_refusal = !is_resume
                && !job.state().was_resumed
                && (msg.contains(" for range ")
                    && (msg.contains("HTTP 200") || msg.contains("unexpected Content-Range")));
            if fresh_protocol_refusal && !self.other_job_uses_dest(&job.dest, &job.id) {
                place.remove(&place.temp);
                place.drop_validator();
            }
        }
        self.persist();
        outcome
    }

    /// One parallel range (`worker(cs)`), resuming from `c.start + c.downloaded`.
    #[allow(clippy::too_many_arguments)]
    async fn worker(
        &self,
        job: &Job,
        place: &Place,
        url: &str,
        i: usize,
        total: i64,
        validator: &str,
        _is_resume: bool,
        mut ctrl: tokio::sync::watch::Receiver<Control>,
    ) -> Result<(), Stop> {
        let (start, end, size, already) = {
            let s = job.state();
            let c = s
                .chunks
                .get(i)
                .ok_or_else(|| failed("IndexError", "list index out of range"))?;
            (c.start, c.end, c.size(), c.downloaded)
        };
        let resume_start = start + already;
        if resume_start > end {
            return Ok(());
        }
        let range = format!("bytes={resume_start}-{end}");
        let mut extra = vec![("range", range)];
        if !validator.is_empty() {
            extra.push(("if-range", validator.to_owned()));
        }
        let (response, _, linked_sha) = tokio::select! {
            biased;
            ctrl_res = ctrl.wait_for(|c| *c != Control::Run) => return Err(control_stop(ctrl_res.map(|c| *c).unwrap_or(Control::Cancel))),
            res = self.send(&self.http.get, reqwest::Method::GET, url, &extra) => res?,
        };
        let status = response.status().as_u16();
        if status == 200 && !validator.is_empty() {
            return Err(failed(
                "FileChanged",
                "The file changed at the publisher. Start over to download the new file.",
            ));
        }
        if status != 206 {
            return Err(failed(
                "RuntimeError",
                format!("HTTP {status} for range {resume_start}-{end}"),
            ));
        }
        let content_range = header_get(response.headers(), "content-range").unwrap_or_default();
        if parse_range(pyfmt::py_strip(&content_range), false)
            != Some((resume_start, end, Some(total)))
        {
            return Err(failed(
                "RuntimeError",
                format!("unexpected Content-Range for range {resume_start}-{end}"),
            ));
        }
        if !validator.is_empty() {
            let resp_val = pyfmt::validator(&|name| header_get(response.headers(), name), self.now());
            if resp_val.is_empty() || resp_val != validator {
                return Err(failed(
                    "FileChanged",
                    "The file changed at the publisher. Start over to download the new file.",
                ));
            }
        }
        if let Some(saved_sha) = job.state().expected_sha256.clone() {
            if let Some(resp_sha) =
                linked_sha.or_else(|| sha256_from_headers(response.headers()))
            {
                if !saved_sha.eq_ignore_ascii_case(&resp_sha) {
                    return Err(failed(
                        "FileChanged",
                        "The file changed at the publisher. Start over to download the new file.",
                    ));
                }
            }
        }
        let mut file = place
            .file(&place.temp, OFlags::RDWR)
            .map_err(|e| os_error(&e, &job.temp, None))?;
        file.seek(SeekFrom::Start(u64::try_from(resume_start).unwrap_or(0)))
            .map_err(|e| os_error(&e, &job.temp, None))?;
        let declared = length(response.headers());
        let mut received: i64 = 0;
        let mut chunker = Chunker::default();
        let mut body = response.bytes_stream();
        let mut done = false;
        while !done {
            let next = tokio::select! {
                biased;
                ctrl_res = ctrl.wait_for(|c| *c != Control::Run) => {
                    let c = ctrl_res.map(|v| *v).unwrap_or(Control::Cancel);
                    if matches!(c, Control::Pause | Control::Shutdown) {
                        if let Some(tail) = chunker.flush() {
                            let written = self.write_range_bytes(
                                job,
                                i,
                                &mut file,
                                &tail,
                                (start, end, size),
                                0,
                            )?;
                            file.sync_data().map_err(|e| os_error(&e, &job.temp, None))?;
                            self.record_range_progress(job, i, written);
                        } else {
                            file.sync_data().map_err(|e| os_error(&e, &job.temp, None))?;
                        }
                        self.persist();
                    }
                    return Err(control_stop(c));
                }
                item = body.next() => item,
            };
            let pieces = match next {
                Some(piece) => {
                    let piece = match piece {
                        Ok(p) => p,
                        Err(e) => {
                            return Err(body_error(&e, received, declared));
                        }
                    };
                    received += i64::try_from(piece.len()).unwrap_or(i64::MAX);
                    chunker.push(&piece)
                }
                None => {
                    done = true;
                    chunker.flush().into_iter().collect()
                }
            };
            if !pieces.is_empty() {
                let mut written_batch: i64 = 0;
                for piece in pieces {
                    written_batch += self.write_range_bytes(
                        job,
                        i,
                        &mut file,
                        &piece,
                        (start, end, size),
                        written_batch,
                    )?;
                }
                // Data must hit disk before in-memory or persisted offsets advance.
                file.sync_data().map_err(|e| os_error(&e, &job.temp, None))?;
                self.record_range_progress(job, i, written_batch);
                if !done {
                    self.persist_throttled();
                }
            }
        }
        let downloaded = job.state().chunks.get(i).map_or(0, |c| c.downloaded);
        if downloaded != size {
            return Err(failed(
                "RuntimeError",
                format!("incomplete range {resume_start}-{end}: received {downloaded} of {size} bytes"),
            ));
        }
        Ok(())
    }

    /// Write one piece of a parallel range without yet advancing persisted progress.
    fn write_range_bytes(
        &self,
        job: &Job,
        i: usize,
        file: &mut std::fs::File,
        piece: &[u8],
        (start, end, size): (i64, i64, i64),
        pending: i64,
    ) -> Result<i64, Stop> {
        let n = i64::try_from(piece.len()).unwrap_or(i64::MAX);
        let downloaded = job.state().chunks.get(i).map_or(0, |c| c.downloaded);
        if downloaded + pending + n > size {
            return Err(failed(
                "RuntimeError",
                format!("too many bytes for range {start}-{end}"),
            ));
        }
        file.write_all(piece)
            .map_err(|e| os_error(&e, &job.temp, None))?;
        Ok(n)
    }

    /// Advance chunk and job progress ONLY after `sync_data()` succeeded.
    fn record_range_progress(&self, job: &Job, i: usize, n: i64) {
        if n <= 0 {
            return;
        }
        let now = self.now();
        let mut s = job.state();
        if let Some(c) = s.chunks.get_mut(i) {
            c.downloaded += n;
            if c.samples
                .last()
                .is_none_or(|(t, _)| now - t >= super::SPEED_SAMPLE_INTERVAL_S)
            {
                c.samples.push((now, c.downloaded));
                if c.samples.len() > 12 {
                    let cut = c.samples.len() - 12;
                    c.samples.drain(..cut);
                }
            }
        }
        s.progress(n, now);
    }

    /// `_verify_size(job)`.
    fn verify_size(&self, job: &Job, place: &Place) -> Result<(), Stop> {
        let total = job.state().total;
        if total <= 0 {
            return Ok(());
        }
        let size = place
            .temp_len()
            .map_err(|e| os_error(&e, &job.temp, None))?;
        let size = i64::try_from(size).unwrap_or(i64::MAX);
        if size == total {
            return Ok(());
        }
        if size > total {
            return Err(oversized(place, size, total, false));
        }
        Err(failed(
            "RuntimeError",
            format!("download incomplete: {size} of {total} bytes; nothing was installed (retry to resume)"),
        ))
    }

    /// Verify the finished `.download` file's SHA-256 on a blocking thread when the publisher
    /// provided one. Returns `Ok(true)` if verified, `Ok(false)` if no SHA-256 was provided.
    async fn verify_sha256(
        &self,
        job: &Job,
        place: Arc<Place>,
        ctrl: &mut tokio::sync::watch::Receiver<Control>,
    ) -> Result<bool, Stop> {
        let Some(expected) = job.state().expected_sha256.clone() else {
            return Ok(false);
        };
        let temp_path = job.temp.clone();
        let ctrl_watch = ctrl.clone();
        let actual = crate::work::spawn_blocking(move || {
            let mut file = place
                .file(&place.temp, OFlags::RDONLY)
                .map_err(|e| os_error(&e, &temp_path, None))?;
            let mut hasher = Sha256::new();
            let mut buf = vec![0u8; 256 * 1024];
            loop {
                let c = *ctrl_watch.borrow();
                if c != Control::Run {
                    return Err(control_stop(c));
                }
                let n = file
                    .read(&mut buf)
                    .map_err(|e| os_error(&e, &temp_path, None))?;
                if n == 0 {
                    break;
                }
                if let Some(slice) = buf.get(..n) {
                    hasher.update(slice);
                }
            }
            Ok(format!("{:x}", hasher.finalize()))
        })
        .await
        .map_err(|_| failed("RuntimeError", "sha256 check worker failed"))??;
        if actual.eq_ignore_ascii_case(&expected) {
            return Ok(true);
        }
        {
            let mut s = job.state();
            s.chunks.clear();
            s.downloaded = 0;
        }
        if !self.other_job_uses_dest(&job.dest, &job.id) {
            if let Some(place) = job.place.get() {
                place.remove(&place.temp);
                place.drop_validator();
            }
        }
        Err(failed(
            "RuntimeError",
            format!("sha256 mismatch: expected {expected}, got {actual}; discarded it, nothing was installed"),
        ))
    }

    /// `_stream_single(job, url, headers, current)`; `depth` bounds the one restart Python can
    /// make (a 416, or a 206 for another upload) on a fresh start. On explicit resume, mismatches
    /// and ignored ranges fail safely and keep the part on disk.
    async fn single(
        &self,
        job: &Job,
        place: &Place,
        current: &str,
        depth: usize,
        is_resume: bool,
        ctrl: &mut tokio::sync::watch::Receiver<Control>,
    ) -> Result<(), Stop> {
        let mut start = place
            .temp_len()
            .map_or(0, |n| i64::try_from(n).unwrap_or(i64::MAX));
        let (stored, stored_total) = read_validator(job, place)?;
        let (total, saved_downloaded, saved_sha) = {
            let s = job.state();
            (s.total, s.downloaded, s.expected_sha256.clone())
        };
        // R2-B1: only accept a 100%-complete part when the job's own downloaded byte count also
        // equals total (never trust a sparse preallocated file full of zeros).
        if is_resume && total > 0 && start == total && saved_downloaded == total {
            let has_identity = !stored.is_empty() || saved_sha.is_some();
            if has_identity
                && (stored.is_empty() || current.is_empty() || current == stored)
                && (stored_total == 0 || stored_total == total)
            {
                return Ok(());
            }
            return Err(failed(
                "FileChanged",
                "The file changed at the publisher. Start over to download the new file.",
            ));
        }
        if start != 0
            && (stored.is_empty()
                || (!current.is_empty() && current != stored)
                || (stored_total != 0 && total != 0 && stored_total != total)
                || (total != 0 && start >= total))
        {
            if is_resume {
                return Err(failed(
                    "FileChanged",
                    "The file changed at the publisher. Start over to download the new file.",
                ));
            }
            start = 0;
        }
        let mut extra = Vec::new();
        if start > 0 {
            extra.push(("range", format!("bytes={start}-")));
            extra.push(("if-range", stored.clone()));
        }
        {
            let now = self.now();
            let mut s = job.state();
            s.downloaded = start;
            let d = s.downloaded;
            s.samples.push((now, d));
        }
        let (response, _, linked_sha) = tokio::select! {
            biased;
            ctrl_res = ctrl.wait_for(|c| *c != Control::Run) => return Err(control_stop(ctrl_res.map(|c| *c).unwrap_or(Control::Cancel))),
            res = self.send(&self.http.get, reqwest::Method::GET, &job.url, &extra) => res?,
        };
        let status = response.status().as_u16();
        let restart = |job: &Job| {
            place.remove(&place.temp);
            place.drop_validator();
            let now = self.now();
            job.state().restart(now);
        };
        if status == 416 && start > 0 {
            if is_resume {
                return Err(failed(
                    "FileChanged",
                    "The file changed at the publisher. Start over to download the new file.",
                ));
            }
            if depth == 0 {
                restart(job);
                drop(response);
                return Box::pin(self.single(job, place, current, depth + 1, false, ctrl)).await;
            }
        }
        if status != 200 && status != 206 {
            let text = error_text(response).await;
            return Err(failed(
                "RuntimeError",
                format!("HTTP {status} from {}: {text}", job.url),
            ));
        }
        let headers = response.headers().clone();
        let get_sha = linked_sha.or_else(|| sha256_from_headers(&headers));
        let append = if status == 206 {
            if start == 0 {
                return Err(failed(
                    "RuntimeError",
                    format!("HTTP 206 from {} for a request without a Range", job.url),
                ));
            }
            if is_resume {
                let resp_val = pyfmt::validator(&|name| header_get(&headers, name), self.now());
                if !stored.is_empty() && (resp_val.is_empty() || resp_val != stored) {
                    return Err(failed(
                        "FileChanged",
                        "The file changed at the publisher. Start over to download the new file.",
                    ));
                }
                if let (Some(saved_sha), Some(resp_sha)) = (
                    job.state().expected_sha256.clone(),
                    get_sha.clone(),
                ) {
                    if !saved_sha.eq_ignore_ascii_case(&resp_sha) {
                        return Err(failed(
                            "FileChanged",
                            "The file changed at the publisher. Start over to download the new file.",
                        ));
                    }
                }
            }
            let raw = header_get(&headers, "content-range").unwrap_or_default();
            let parsed = parse_range(pyfmt::py_strip(&raw), true);
            let Some((first, _, remote)) = parsed.filter(|(first, _, _)| *first == start) else {
                return Err(failed(
                    "RuntimeError",
                    format!(
                        "unexpected Content-Range {} resuming at byte {start}",
                        py_repr(&raw)
                    ),
                ));
            };
            let _ = first;
            match remote {
                Some(remote) => {
                    let total = job.state().total;
                    let expected: Vec<i64> = [stored_total, total]
                        .into_iter()
                        .filter(|t| *t != 0)
                        .collect();
                    if !expected.is_empty() && expected.iter().any(|t| *t != remote) {
                        if is_resume {
                            return Err(failed(
                                "FileChanged",
                                "The file changed at the publisher. Start over to download the new file.",
                            ));
                        }
                        if depth == 0 {
                            restart(job);
                            drop(response);
                            return Box::pin(
                                self.single(job, place, current, depth + 1, false, ctrl),
                            )
                            .await;
                        }
                    }
                    job.state().total = remote;
                }
                None => {
                    let mut s = job.state();
                    if s.total == 0
                        && header_get(&headers, "content-length").is_some_and(|v| !v.is_empty())
                    {
                        s.total = start + length(&headers);
                    }
                }
            }
            true
        } else {
            if is_resume && start > 0 {
                let resp_val = pyfmt::validator(&|name| header_get(&headers, name), self.now());
                let resp_total = length(&headers);
                if check_same_file(
                    stored_total,
                    &stored,
                    job.state().expected_sha256.as_deref(),
                    resp_total,
                    &resp_val,
                    get_sha.as_deref(),
                )
                .is_err()
                {
                    return Err(failed(
                        "FileChanged",
                        "The file changed at the publisher. Start over to download the new file.",
                    ));
                }
                return Err(failed(
                    "RangesIgnored",
                    "The publisher does not allow continuing from where it stopped.",
                ));
            }
            if start != 0 {
                let now = self.now();
                job.state().restart(now);
            }
            let declared = length(&headers);
            {
                let mut s = job.state();
                if s.total == 0 && declared != 0 {
                    s.total = declared;
                }
                if s.expected_sha256.is_none() && get_sha.is_some() {
                    s.expected_sha256 = get_sha;
                }
            }
            place.drop_validator();
            false
        };
        let mode = if append {
            OFlags::APPEND
        } else {
            OFlags::TRUNC
        };
        let mut file = place
            .file(&place.temp, OFlags::WRONLY | OFlags::CREATE | mode)
            .map_err(|e| os_error(&e, &job.temp, None))?;
        if !append {
            let value = pyfmt::validator(&|name| header_get(&headers, name), self.now());
            let total = job.state().total;
            write_validator(job, place, &value, total)?;
            job.state().validator = value;
        }
        self.persist();
        // noevia#1960: the body is bounded. Past a declared size nothing more is written and
        // the transfer ends as `_verify_size` would end it; without one, past `unknown_cap`.
        let total = job.state().total;
        let mut size = start;
        let declared = length(&headers);
        let mut received: i64 = 0;
        let mut chunker = Chunker::default();
        let mut body = response.bytes_stream();
        let mut done = false;
        while !done {
            let next = tokio::select! {
                biased;
                ctrl_res = ctrl.wait_for(|c| *c != Control::Run) => {
                    let c = ctrl_res.map(|v| *v).unwrap_or(Control::Cancel);
                    if matches!(c, Control::Pause | Control::Shutdown) {
                        if let Some(tail) = chunker.flush() {
                            let n = i64::try_from(tail.len()).unwrap_or(i64::MAX);
                            let allow = if total > 0 {
                                (total - size).max(0)
                            } else {
                                n
                            };
                            let take = usize::try_from(allow.min(n)).unwrap_or(0);
                            if take > 0 {
                                if let Some(slice) = tail.get(..take) {
                                    file.write_all(slice)
                                        .map_err(|e| os_error(&e, &job.temp, None))?;
                                    file.sync_data()
                                        .map_err(|e| os_error(&e, &job.temp, None))?;
                                    let now = self.now();
                                    job.state().progress(i64::try_from(take).unwrap_or(0), now);
                                }
                            }
                        } else {
                            file.sync_data().map_err(|e| os_error(&e, &job.temp, None))?;
                        }
                        self.persist();
                    }
                    return Err(control_stop(c));
                }
                item = body.next() => item,
            };
            let pieces = match next {
                Some(piece) => {
                    let piece = match piece {
                        Ok(p) => p,
                        Err(e) => {
                            return Err(body_error(&e, received, declared));
                        }
                    };
                    received += i64::try_from(piece.len()).unwrap_or(i64::MAX);
                    chunker.push(&piece)
                }
                None => {
                    done = true;
                    chunker.flush().into_iter().collect()
                }
            };
            if !pieces.is_empty() {
                let mut wrote_any = false;
                let mut batch_progress: i64 = 0;
                let mut overflow: Option<Stop> = None;
                for piece in pieces {
                    let n = i64::try_from(piece.len()).unwrap_or(i64::MAX);
                    size = size.saturating_add(n);
                    if total <= 0 && size > self.config.unknown_cap {
                        place.remove(&place.temp);
                        place.drop_validator();
                        return Err(failed(
                            "RuntimeError",
                            format!(
                                "download passed {} bytes without a declared size; discarded it, nothing was installed",
                                self.config.unknown_cap
                            ),
                        ));
                    }
                    // Past a declared size the bytes are counted (as Python's progress counts
                    // them) but never written.
                    if total <= 0 || size <= total {
                        file.write_all(&piece)
                            .map_err(|e| os_error(&e, &job.temp, None))?;
                        wrote_any = true;
                    }
                    batch_progress = batch_progress.saturating_add(n);
                    if total > 0 && size > total.saturating_add(OVERFLOW_COUNT_CAP) {
                        overflow = Some(oversized(place, size, total, true));
                        break;
                    }
                }
                if wrote_any {
                    // Data must hit disk before in-memory or persisted progress advances.
                    file.sync_data().map_err(|e| os_error(&e, &job.temp, None))?;
                }
                if batch_progress > 0 {
                    let now = self.now();
                    job.state().progress(batch_progress, now);
                }
                if let Some(stop) = overflow {
                    return Err(stop);
                }
                if wrote_any && !done {
                    self.persist_throttled();
                }
            }
        }
        if total > 0 && size > total {
            return Err(oversized(place, size, total, false));
        }
        Ok(())
    }
}

/// httpx's `aiter_bytes(1024 * 1024)` (`ByteChunker`): the body is handed on in whole MiB
/// pieces, and the remainder only when the body ends cleanly. A body that fails part way loses
/// what was buffered, exactly as Python's partial file does.
const PIECE: usize = 1024 * 1024;

#[derive(Default)]
struct Chunker {
    buffer: Vec<u8>,
}

impl Chunker {
    fn push(&mut self, data: &[u8]) -> Vec<Vec<u8>> {
        self.buffer.extend_from_slice(data);
        let mut out = Vec::new();
        while self.buffer.len() >= PIECE {
            let rest = self.buffer.split_off(PIECE);
            out.push(std::mem::replace(&mut self.buffer, rest));
        }
        out
    }

    fn flush(&mut self) -> Option<Vec<u8>> {
        (!self.buffer.is_empty()).then(|| std::mem::take(&mut self.buffer))
    }
}

/// A body that ended early reads as httpx's text for a closed connection.
fn body_error(e: &reqwest::Error, received: i64, declared: i64) -> Stop {
    if e.is_timeout() {
        return failed("ReadTimeout", "timed out");
    }
    if declared > 0 && received < declared {
        return failed(
            "RemoteProtocolError",
            format!(
                "peer closed connection without sending complete message body (received {received} bytes, expected {declared})"
            ),
        );
    }
    failed("RemoteProtocolError", e)
}

/// `(await resp.aread()).decode(errors="replace")[:200]`, or `""` when reading fails.
async fn error_text(response: reqwest::Response) -> String {
    let mut body = response.bytes_stream();
    let mut bytes = Vec::new();
    while let Some(piece) = body.next().await {
        let Ok(piece) = piece else {
            return String::new();
        };
        bytes.extend_from_slice(&piece);
        if bytes.len() >= ERROR_BODY_CAP {
            break;
        }
    }
    String::from_utf8_lossy(&bytes).chars().take(200).collect()
}

/// `bytes (\d+)-(\d+)/(\d+)` (or `\*` for the total when `star`), matched in full.
fn parse_range(text: &str, star: bool) -> Option<(i64, i64, Option<i64>)> {
    let rest = text.strip_prefix("bytes ")?;
    let (first, rest) = rest.split_once('-')?;
    let (last, total) = rest.split_once('/')?;
    let number = |s: &str| -> Option<i64> {
        if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        s.parse().ok()
    };
    let total = if star && total == "*" {
        None
    } else {
        Some(number(total)?)
    };
    Some((number(first)?, number(last)?, total))
}

/// `_verify_size`'s refusal of a body larger than declared: the file and validator go.
fn oversized(place: &Place, size: i64, total: i64, more: bool) -> Stop {
    place.remove(&place.temp);
    place.drop_validator();
    let over = if more { "over " } else { "" };
    failed(
        "RuntimeError",
        format!(
            "downloaded file is {over}{size} bytes, expected {total}; discarded it, nothing was installed"
        ),
    )
}

/// `_read_validator(job)`: `("", 0)` when there is none.
fn read_validator(job: &Job, place: &Place) -> Result<(String, i64), Stop> {
    let _ = job;
    let mut bytes = Vec::new();
    let read = place
        .file(&place.validator, OFlags::RDONLY)
        .and_then(|mut f| f.read_to_end(&mut bytes));
    if read.is_err() {
        return Ok((String::new(), 0));
    }
    let text = String::from_utf8(bytes).map_err(|_| {
        failed(
            "UnicodeDecodeError",
            "'utf-8' codec can't decode the validator file",
        )
    })?;
    let text = text.trim_matches(|c| c == '\r' || c == '\n');
    let (value, total) = text.split_once('\t').unwrap_or((text, ""));
    let total = pyfmt::py_strip(total);
    let total = if !total.is_empty() && total.bytes().all(|b| b.is_ascii_digit()) {
        total.parse().unwrap_or(0)
    } else {
        0
    };
    Ok((pyfmt::py_strip(value).to_owned(), total))
}

/// Write a validator file at `name` (`single` and `parallel` keep separate files).
fn write_validator_file(
    job: &Job,
    place: &Place,
    name: &str,
    value: &str,
    total: i64,
) -> Result<(), Stop> {
    if !value.is_empty() && !value.contains(['\t', '\r', '\n']) {
        let path = format!("{}.validator", job.temp);
        place
            .file(name, OFlags::WRONLY | OFlags::CREATE | OFlags::TRUNC)
            .and_then(|mut f| f.write_all(format!("{value}\t{}", total.max(0)).as_bytes()))
            .map_err(|e| os_error(&e, &path, None))
    } else {
        place.remove(name);
        Ok(())
    }
}

/// `_write_validator(job, value, total)` for single-stream transfers.
fn write_validator(job: &Job, place: &Place, value: &str, total: i64) -> Result<(), Stop> {
    let _ = pyfmt::validator_path(&job.temp);
    write_validator_file(job, place, &place.validator, value, total)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn the_chunker_hands_on_whole_mib_pieces() {
        let mut c = Chunker::default();
        assert!(c.push(&[1; 10]).is_empty());
        let out = c.push(&vec![2; PIECE * 2]);
        assert_eq!(out.iter().map(Vec::len).collect::<Vec<_>>(), [PIECE, PIECE]);
        assert_eq!(c.flush().map(|b| b.len()), Some(10));
        assert_eq!(c.flush(), None);
    }

    #[test]
    fn ranges_are_matched_in_full() {
        assert_eq!(parse_range("bytes 0-9/10", false), Some((0, 9, Some(10))));
        assert_eq!(parse_range("bytes 5-9/*", true), Some((5, 9, None)));
        assert_eq!(parse_range("bytes 5-9/*", false), None);
        assert_eq!(parse_range("bytes 0-9/10 ", false), None);
        assert_eq!(parse_range("bytes -1-9/10", false), None);
    }

    #[test]
    fn repr_follows_python() {
        assert_eq!(py_repr("bytes 0-30/31"), "'bytes 0-30/31'");
        assert_eq!(py_repr("a'b"), "\"a'b\"");
        assert_eq!(py_repr("a\tb\u{a0}é"), "'a\\tb\\xa0é'");
    }

    /// noevia#1960: no https-to-http downgrade, and no hop from a public host to a local one.
    #[test]
    fn redirects_may_not_downgrade_or_turn_inward() {
        let u = |s: &str| reqwest::Url::parse(s).unwrap();
        let hub = u("https://huggingface.co/o/r/resolve/main/x.gguf");
        assert_eq!(
            redirect_refused(&hub, &u("https://cdn-lfs.example.test/x")),
            None
        );
        assert!(redirect_refused(&hub, &u("http://cdn-lfs.example.test/x")).is_some());
        for inward in [
            "https://127.0.0.1:8090/x",
            "https://localhost/x",
            "https://10.0.0.5/x",
            "https://192.168.1.2/x",
            "https://172.16.0.1/x",
            "https://169.254.169.254/latest",
            "https://100.64.0.1/x",
            "https://0.0.0.0/x",
            "https://[::1]/x",
            "https://[fd00::1]/x",
            "https://[fe80::1]/x",
            "https://[::ffff:127.0.0.1]/x",
        ] {
            assert!(redirect_refused(&hub, &u(inward)).is_some(), "{inward}");
        }
        // A download that already starts on a local address may stay there.
        let local = u("http://127.0.0.1:9000/x");
        assert_eq!(
            redirect_refused(&local, &u("http://127.0.0.1:9001/y")),
            None
        );
        assert_eq!(
            redirect_refused(&u("http://example.test/x"), &u("http://example.test/y")),
            None
        );
    }
}
