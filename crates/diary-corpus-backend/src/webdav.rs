//! `webdav.py`: the WebDAV corpus backend (ETag-guarded writes, MKCOL of missing parents,
//! PROPFIND listings with a strict href-under-base check), as changed by track S1
//! (noevia-services#239): on a space address a create-only write checks first, and a file
//! still being processed (`425` propstat) is listed. The HTTP exchange goes through a
//! caller-supplied [`Transport`]; the retry sleep is injected.

use crate::http::{raise_for_status, refuse_redirect, HttpRequest, HttpResponse, Transport};
use crate::py::{strip, unquote};
use crate::{CorpusBackend, Entry, Error, Put, PutOutcome};
use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use s3_sign::uri_encode;
use serde_json::Value;

pub const DEFAULT_READ_LIMIT: usize = 64 * 1024 * 1024;
const PROPFIND: &str = "<?xml version=\"1.0\"?><d:propfind xmlns:d=\"DAV:\"><d:prop><d:getetag/><d:getlastmodified/><d:resourcetype/></d:prop></d:propfind>";
const DAV: &str = "DAV:";

/// The connection settings `WebDAVCorpusBackend(base_url, username, password)` takes.
#[derive(Clone, Default)]
pub struct WebDavConfig {
    pub base_url: String,
    pub username: String,
    pub password: String,
}

impl std::fmt::Debug for WebDavConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WebDavConfig")
            .field("base_url", &"<redacted>")
            .finish_non_exhaustive()
    }
}

/// `clean_etag`: quoted, with a compression-variant suffix (`-gzip`, `-br`) removed.
pub fn clean_etag(etag: Option<&str>) -> Option<String> {
    match etag {
        None => None,
        Some("") => Some(String::new()),
        Some(e) => {
            let core = strip(e).trim_matches('"');
            let core = if core.ends_with("-gzip") || core.ends_with("-br") {
                core.rsplit_once('-').map_or(core, |(head, _)| head)
            } else {
                core
            };
            Some(format!("\"{core}\""))
        }
    }
}

/// `urlparse(url).path`: the path of an absolute or relative reference, still encoded.
fn url_path(url: &str) -> &str {
    let rest = match url.find(':') {
        Some(i)
            if url.get(..i).is_some_and(|s| {
                s.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
                    && s.chars()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
            }) =>
        {
            url.get(i + 1..).unwrap_or_default()
        }
        _ => url,
    };
    let rest = match rest.strip_prefix("//") {
        Some(after) => after
            .find(['/', '?', '#'])
            .map_or("", |i| after.get(i..).unwrap_or_default()),
        None => rest,
    };
    let end = rest.find(['?', '#']).unwrap_or(rest.len());
    rest.get(..end).unwrap_or_default()
}

/// The space-address rule of S1 (noevia-services#239 `checks_first`): the decoded base path
/// names `/dav/spaces/`.
pub fn space_address(base_path: &str) -> bool {
    base_path.contains("/dav/spaces/")
}

/// One WebDAV folder as a corpus.
pub struct WebDavBackend<T: Transport> {
    base_url: String,
    origin_host: String,
    base_path: String,
    raw_base_path: String,
    authorization: Option<String>,
    checks_first: bool,
    transport: T,
    sleep: Box<dyn Fn(f64) + Send + Sync>,
}

impl<T: Transport> std::fmt::Debug for WebDavBackend<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WebDavBackend")
            .field("checks_first", &self.checks_first)
            .finish_non_exhaustive()
    }
}

impl<T: Transport> WebDavBackend<T> {
    /// Named difference (README D9): the base URL must parse as an absolute http(s) URL (httpx
    /// would fail at the first request otherwise).
    pub fn new(
        config: &WebDavConfig,
        transport: T,
        sleep: Box<dyn Fn(f64) + Send + Sync>,
    ) -> Result<Self, Error> {
        let base_url = format!("{}/", config.base_url.trim_end_matches('/'));
        let base_path = format!("{}/", unquote(url_path(&base_url)).trim_end_matches('/'));
        let parsed = url::Url::parse(&base_url)
            .map_err(|_| Error::Value("WebDAV base_url is not a valid URL".into()))?;
        if !matches!(parsed.scheme(), "http" | "https") {
            return Err(Error::Value(
                "WebDAV base_url must use http or https".into(),
            ));
        }
        let host = parsed
            .host_str()
            .filter(|h| !h.is_empty())
            .ok_or_else(|| Error::Value("WebDAV base_url has no host".into()))?;
        let origin_host = match parsed.port() {
            Some(port) => format!("{host}:{port}"),
            None => host.to_owned(),
        };
        let authorization = (!config.username.is_empty()).then(|| {
            format!(
                "Basic {}",
                STANDARD.encode(format!("{}:{}", config.username, config.password))
            )
        });
        Ok(Self {
            checks_first: space_address(&base_path),
            raw_base_path: url_path(&base_url).to_owned(),
            base_path,
            base_url,
            origin_host,
            authorization,
            transport,
            sleep,
        })
    }

    pub fn checks_first(&self) -> bool {
        self.checks_first
    }

    pub fn base_path(&self) -> &str {
        &self.base_path
    }

    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    /// `_path`: each segment percent-encoded, `/` kept.
    fn rel(remote: &str) -> String {
        remote
            .trim_start_matches('/')
            .split('/')
            .map(uri_encode)
            .collect::<Vec<_>>()
            .join("/")
    }

    fn request(
        &self,
        method: &str,
        remote: &str,
        extra: &[(&str, &str)],
        body: &[u8],
        read_limit: Option<usize>,
    ) -> Result<HttpResponse, Error> {
        let mut headers = vec![
            ("host".to_owned(), self.origin_host.clone()),
            ("accept-encoding".to_owned(), "identity".to_owned()),
        ];
        if let Some(auth) = &self.authorization {
            headers.push(("authorization".into(), auth.clone()));
        }
        headers.extend(
            extra
                .iter()
                .map(|(k, v)| (k.to_lowercase(), (*v).to_owned())),
        );
        let request = HttpRequest {
            method: method.into(),
            path: format!("{}{}", self.raw_base_path, Self::rel(remote)),
            query: Vec::new(),
            headers,
            body: body.to_vec(),
        };
        self.transport.send(&request, read_limit)
    }

    fn read(&self, remote: &str, limit: usize) -> Result<Option<(Vec<u8>, Option<String>)>, Error> {
        let response = self.request("GET", remote, &[("Accept", "*/*")], b"", Some(limit))?;
        if response.status == 404 {
            return Ok(None);
        }
        refuse_redirect(&response)?;
        raise_for_status(&response)?;
        if response.body.len() > limit {
            return Err(Error::Value("File exceeds its safety limit".into()));
        }
        let etag = clean_etag(response.header("etag"));
        Ok(Some((response.body, etag)))
    }

    /// `_ensure_parent_dirs`: MKCOL each missing collection, shallowest first (405 = exists).
    fn ensure_parent_dirs(&self, remote: &str) -> Result<(), Error> {
        let parts: Vec<&str> = remote.trim_matches('/').split('/').collect();
        let parents = parts.len().saturating_sub(1);
        for index in 1..=parents {
            let directory = parts.get(..index).unwrap_or_default().join("/");
            let response = self.request("MKCOL", &format!("{directory}/"), &[], b"", None)?;
            refuse_redirect(&response)?;
            if matches!(response.status, 201 | 405) {
                continue;
            }
            raise_for_status(&response)?;
        }
        Ok(())
    }

    /// `_occupied` (S1): whether anything is at the path (HEAD; a 425 file still being
    /// processed counts as present).
    fn occupied(&self, remote: &str) -> Result<bool, Error> {
        let response = self.request("HEAD", remote, &[], b"", Some(0))?;
        refuse_redirect(&response)?;
        match response.status {
            200 | 425 => Ok(true),
            404 => Ok(false),
            _ => raise_for_status(&response).map(|()| true),
        }
    }
}

fn dav_child<'a, 'b>(
    node: roxmltree::Node<'a, 'b>,
    local: &str,
) -> Option<roxmltree::Node<'a, 'b>> {
    node.children().find(|c| {
        c.is_element() && c.tag_name().namespace() == Some(DAV) && c.tag_name().name() == local
    })
}

/// ElementTree `.text`: the character data before the first child element.
fn text(node: roxmltree::Node<'_, '_>) -> String {
    let mut out = String::new();
    for child in node.children() {
        if child.is_element() {
            break;
        }
        if child.is_text() {
            out.push_str(child.text().unwrap_or_default());
        }
    }
    out
}

/// `findtext(tag)`: `None` when no such child, its text (maybe empty) otherwise.
fn find_text(node: roxmltree::Node<'_, '_>, local: &str) -> Option<String> {
    dav_child(node, local).map(text)
}

fn reply(message: &str) -> Error {
    Error::StorageReply(message.into())
}

impl<T: Transport> CorpusBackend for WebDavBackend<T> {
    fn get(&self, path: &str) -> Result<Option<(Vec<u8>, Option<String>)>, Error> {
        self.read(path, DEFAULT_READ_LIMIT)
    }

    fn bounded(&self) -> bool {
        true
    }

    fn get_bounded(
        &self,
        path: &str,
        limit: i64,
    ) -> Result<Option<(Vec<u8>, Option<String>)>, Error> {
        self.read(path, usize::try_from(limit).unwrap_or(0))
    }

    fn put(&self, path: &str, data: &[u8], put: &Put) -> Result<PutOutcome, Error> {
        let condition = match put.if_match.as_deref() {
            Some(m) => ("If-Match", m),
            None => {
                self.ensure_parent_dirs(path)?;
                ("If-None-Match", put.if_none_match.as_str())
            }
        };
        let headers = [("Content-Type", "text/markdown; charset=utf-8"), condition];
        let check = put.if_match.is_none() && put.if_none_match == "*" && self.checks_first;
        let mut status = 0u16;
        for attempt in 0..put.max_retries {
            // Before every attempt, retries included: that server would not refuse an overwrite.
            if check && self.occupied(path)? {
                return Ok(PutOutcome {
                    ok: false,
                    version: None,
                    status: 412,
                });
            }
            let response = self.request("PUT", path, &headers, data, None)?;
            refuse_redirect(&response)?;
            if matches!(response.status, 200 | 201 | 204) {
                return Ok(PutOutcome {
                    ok: true,
                    version: clean_etag(response.header("etag")),
                    status: response.status,
                });
            }
            status = response.status;
            if matches!(status, 412 | 409) || (put.if_match.is_none() && status == 405) {
                (self.sleep)(0.2 * f64::from(attempt + 1));
                continue;
            }
            raise_for_status(&response)?;
        }
        // Named difference (README D9): max_retries=0 answers (False, None, 0); Python raises
        // UnboundLocalError there.
        Ok(PutOutcome {
            ok: false,
            version: None,
            status,
        })
    }

    fn exists(&self, path: &str) -> Result<bool, Error> {
        let response = self.request("HEAD", path, &[], b"", Some(0))?;
        refuse_redirect(&response)?;
        match response.status {
            200 => Ok(true),
            404 => Ok(false),
            _ => raise_for_status(&response).map(|()| false),
        }
    }

    fn list_dir(&self, path: &str) -> Result<Vec<Entry>, Error> {
        let target = format!("{}/", path.trim_end_matches('/'));
        let headers = [("Depth", "1"), ("Content-Type", "application/xml")];
        let response = self.request(
            "PROPFIND",
            &target,
            &headers,
            PROPFIND.as_bytes(),
            Some(DEFAULT_READ_LIMIT),
        )?;
        if response.status == 404 {
            return Ok(Vec::new());
        }
        refuse_redirect(&response)?;
        raise_for_status(&response)?;
        // httpx's `.text`: the declared charset is not consulted here (UTF-8 with replacement).
        let body = String::from_utf8_lossy(&response.body);
        let doc = roxmltree::Document::parse(&body)
            .map_err(|_| reply("Invalid WebDAV directory response"))?;
        let root = doc.root_element();
        if root.tag_name().namespace() != Some(DAV) || root.tag_name().name() != "multistatus" {
            return Err(reply("Invalid WebDAV directory response"));
        }
        let wanted = path.trim_matches('/');
        let mut entries = Vec::new();
        for item in root.children().filter(|c| {
            c.is_element()
                && c.tag_name().namespace() == Some(DAV)
                && c.tag_name().name() == "response"
        }) {
            let href = find_text(item, "href").unwrap_or_default();
            if href.is_empty() {
                return Err(reply("WebDAV directory response omitted a path"));
            }
            let href_path = unquote(url_path(&href));
            let Some(rest) = href_path.strip_prefix(self.base_path.as_str()) else {
                return Err(reply("WebDAV directory response escaped its root"));
            };
            let rel = rest.trim_end_matches('/');
            if rel == wanted {
                continue;
            }
            let parent = rel.rsplit_once('/').map_or("", |(p, _)| p);
            if parent != wanted {
                return Err(reply(
                    "WebDAV directory response contained an unrelated path",
                ));
            }
            // A 200 propstat wins; else a 425 one (a file the server is still processing).
            let mut props = None;
            for status in [" 200 ", " 425 "] {
                for propstat in item.children().filter(|c| {
                    c.is_element()
                        && c.tag_name().namespace() == Some(DAV)
                        && c.tag_name().name() == "propstat"
                }) {
                    if find_text(propstat, "status")
                        .unwrap_or_default()
                        .contains(status)
                    {
                        props = dav_child(propstat, "prop");
                        break;
                    }
                }
                if props.is_some() {
                    break;
                }
            }
            let Some(props) = props else {
                return Err(reply("WebDAV directory properties could not be read"));
            };
            let is_dir = dav_child(props, "resourcetype")
                .is_some_and(|r| dav_child(r, "collection").is_some());
            entries.push(Entry {
                name: rel.rsplit('/').next().unwrap_or_default().to_owned(),
                path: rel.to_owned(),
                is_dir,
                etag: clean_etag(find_text(props, "getetag").as_deref()),
                lastmod: find_text(props, "getlastmodified").map_or(Value::Null, Value::String),
            });
        }
        Ok(entries)
    }

    fn close(&self) {}
}
