//! Whether a tool call can touch the Diary folder, or a folder that was it before. Such a call marks its chat before
//! it runs (`tool_runner.rs`), as a Diary tool does.
//!
//! Classification is decided by the tool's **source** (not its name) using the single table shared with Node:
//! `core/contracts/diary-tool-sources.v1.json`. Every source not explicitly listed as `public` (or explicitly marked
//! `public` by an administrator with a verified public, non-storage address) defaults to `sees_files`. For a
//! `sees_files` source, any call that touches the Diary folder, a former Diary folder, a folder above it, or anything
//! that cannot be judged as a path marks the chat.
//!
//! Node's executor asks the same (`core/server/diary-place.cjs`); both are held to
//! `core/contracts/diary-place.v1.vectors.json`.

use crate::App;
use js_json::JValue;
use prompt_framing::js::{decode_uri_component, units};
use serde::Deserialize;
use server_auth::{Credential, Identity, PublicUser};
use server_storage_reads::owner_secret::{egress_projection, EgressStorage};
use server_store::former_diary::Former;
use std::collections::{BTreeMap, HashSet};
use std::net::IpAddr;
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use url::Url;

const SOURCES_JSON: &str = include_str!("../../../../core/contracts/diary-tool-sources.v1.json");
const LOOKUP_DEADLINE: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileAccess {
    SeesFiles,
    Public,
}

impl FileAccess {
    pub fn as_str(self) -> &'static str {
        match self {
            FileAccess::SeesFiles => "sees_files",
            FileAccess::Public => "public",
        }
    }
}

/// Strictly parses a `fileAccess` value: only exact `"public"` is `Public`; everything else is `SeesFiles`.
pub fn parse_file_access(raw: Option<&str>) -> FileAccess {
    match raw {
        Some("public") => FileAccess::Public,
        _ => FileAccess::SeesFiles,
    }
}

/// Source metadata used to decide whether a tool call may reach connected storage.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ToolSource {
    pub server_id: Option<String>,
    pub auth: Option<String>,
    pub directory: bool,
    pub url: Option<String>,
    pub file_access: Option<String>,
    pub builtin: Option<String>,
}

impl ToolSource {
    pub fn from_server_spec(spec: &crate::mcp_discovery_actor::ServerSpec) -> Self {
        ToolSource {
            server_id: Some(spec.id.clone()),
            auth: Some(spec.auth.clone()),
            directory: spec.directory,
            url: Some(spec.url.clone()),
            file_access: spec.file_access.clone(),
            builtin: None,
        }
    }
}

#[derive(Debug, Deserialize)]
struct ShippedSourceEntry {
    kind: String,
    #[serde(rename = "checkAddress")]
    check_address: bool,
    #[serde(rename = "checkNotStorageHost", default)]
    check_not_storage_host: bool,
}

#[derive(Debug, Deserialize)]
struct ShippedBoxEntry {
    kind: String,
    #[serde(rename = "relativeToBaseUrl")]
    relative_to_base_url: bool,
}

#[derive(Debug, Deserialize)]
struct SourceTable {
    #[serde(rename = "shippedSources")]
    shipped_sources: BTreeMap<String, ShippedSourceEntry>,
    #[serde(rename = "shippedServers")]
    shipped_servers: BTreeMap<String, ShippedSourceEntry>,
    #[serde(rename = "shippedBoxes")]
    shipped_boxes: BTreeMap<String, ShippedBoxEntry>,
    #[serde(rename = "internalTools")]
    internal_tools: BTreeMap<String, String>,
}

fn source_table() -> Option<&'static SourceTable> {
    static TABLE: OnceLock<Option<SourceTable>> = OnceLock::new();
    TABLE
        .get_or_init(|| serde_json::from_str::<SourceTable>(SOURCES_JSON).ok())
        .as_ref()
}

/// Whether `name` is an internal tool whose box marks paths as relative to the storage connection's `base_url`.
fn relative_to_base_tool(name: &str, source: Option<&ToolSource>) -> bool {
    if let Some(s) = source {
        if s.directory
            || s.auth.as_deref() == Some("nextcloud")
            || s.builtin.as_deref().is_some_and(|b| !b.is_empty())
            || s.auth.as_deref().is_some_and(|a| !a.is_empty() && a != "internal")
            || s.server_id
                .as_deref()
                .is_some_and(|id| !id.is_empty() && id != "noevia")
        {
            return false;
        }
    }
    let Some(table) = source_table() else {
        return false;
    };
    let Some(box_id) = table.internal_tools.get(name) else {
        return false;
    };
    table
        .shipped_boxes
        .get(box_id)
        .is_some_and(|b| b.relative_to_base_url)
}

/// Parses an IP literal into a canonical [`IpAddr`], unwrapping IPv4-mapped IPv6 (`::ffff:0:0/96`)
/// into its embedded IPv4 address so all spellings compare equal. Returns `None` on non-IP text.
fn canonical_ip_key(raw: &str) -> Option<IpAddr> {
    let s = raw.trim();
    let s = s
        .strip_prefix('[')
        .and_then(|t| t.strip_suffix(']'))
        .unwrap_or(s);
    let ip: IpAddr = s.parse().ok()?;
    Some(match ip {
        IpAddr::V4(v4) => IpAddr::V4(v4),
        IpAddr::V6(v6) => v6
            .to_ipv4_mapped()
            .map(IpAddr::V4)
            .unwrap_or(IpAddr::V6(v6)),
    })
}

fn host_key(raw_url: &str) -> Option<String> {
    if raw_url.is_empty() {
        return None;
    }
    let parsed = Url::parse(raw_url).ok()?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return None;
    }
    let host = parsed
        .host_str()?
        .trim_start_matches('[')
        .trim_end_matches(']')
        .trim_end_matches('.')
        .to_ascii_lowercase();
    if host.is_empty() {
        return None;
    }
    Some(
        canonical_ip_key(&host)
            .map(|ip| ip.to_string())
            .unwrap_or(host),
    )
}

fn storage_hosts(storage: &EgressStorage) -> HashSet<String> {
    let mut hosts = HashSet::new();
    if let Some(h) = host_key(&storage.base_url) {
        hosts.insert(h);
    }
    for former in &storage.former {
        if let Some(h) = host_key(&former.base) {
            hosts.insert(h);
        }
    }
    hosts
}

/// Whether `url` is an http(s) endpoint whose host does not match the account's storage host (or any former storage
/// host). Allows private container addresses for shipped in-app programs (e.g. `offline-wikipedia`).
pub fn not_storage_host(url: &str, storage: Option<&EgressStorage>) -> bool {
    if url.is_empty() {
        return false;
    }
    let Some(at) = storage else {
        return false;
    };
    if at.kind == "local" {
        return true;
    }
    if at.base_url.is_empty() {
        return false;
    }
    let Some(target_host) = host_key(url) else {
        return false;
    };
    let stored = storage_hosts(at);
    !stored.is_empty() && !stored.contains(&target_host)
}

/// Whether `url` is a public http(s) endpoint that cannot reach the account's storage host or private/home networks.
/// Unresolvable DNS names, missing storage, or empty storage `base_url` (when `kind != "local"`) fail closed (`false`).
pub fn address_public_and_not_storage(
    url: &str,
    storage: Option<&EgressStorage>,
    resolved_ips: Option<&[String]>,
    storage_ips: Option<&[String]>,
) -> bool {
    if !not_storage_host(url, storage) {
        return false;
    }
    if storage.is_some_and(|at| at.kind == "local") {
        return true;
    }
    let Ok(accepted) = ssrf_policy::check_url(url, ssrf_policy::Mode::Fetch, false) else {
        return false;
    };
    let blocked_ips: Option<HashSet<IpAddr>> = match storage_ips {
        Some([]) => return false,
        Some(ips) => {
            let mut set = HashSet::with_capacity(ips.len());
            for ip in ips {
                let Some(key) = canonical_ip_key(ip) else {
                    return false;
                };
                set.insert(key);
            }
            Some(set)
        }
        None => None,
    };

    if accepted.kind == ssrf_policy::Kind::Ip {
        let Some(key) = canonical_ip_key(&accepted.host) else {
            return false;
        };
        if blocked_ips
            .as_ref()
            .is_some_and(|blocked| blocked.contains(&key))
        {
            return false;
        }
    }

    if let Some(ips) = resolved_ips.filter(|ips| !ips.is_empty()) {
        if !ssrf_policy::addresses_public(ips) {
            return false;
        }
        for ip in ips {
            let Some(key) = canonical_ip_key(ip) else {
                return false;
            };
            if blocked_ips
                .as_ref()
                .is_some_and(|blocked| blocked.contains(&key))
            {
                return false;
            }
        }
    } else if accepted.kind == ssrf_policy::Kind::Name {
        return false;
    }
    true
}

/// Pure source decision without DNS I/O. Returns [`FileAccess::Public`] only on an explicit decision whose required
/// address check passes; everything else fails closed to [`FileAccess::SeesFiles`].
pub fn classify_source(
    name: &str,
    source: Option<&ToolSource>,
    storage: Option<&EgressStorage>,
    resolved_ips: Option<&[String]>,
    storage_ips: Option<&[String]>,
) -> FileAccess {
    let Some(src) = source else {
        return FileAccess::SeesFiles;
    };
    let Some(table) = source_table() else {
        return FileAccess::SeesFiles;
    };
    if src.auth.as_deref() == Some("nextcloud") {
        return FileAccess::SeesFiles;
    }

    // Built-in / shipped in-app sources.
    if let Some(builtin) = src.builtin.as_deref().filter(|b| !b.is_empty()) {
        if src.directory {
            return FileAccess::SeesFiles;
        }
        let Some(entry) = table.shipped_sources.get(builtin) else {
            return FileAccess::SeesFiles;
        };
        if entry.kind != "public" {
            return FileAccess::SeesFiles;
        }
        if entry.check_address
            && !address_public_and_not_storage(
                src.url.as_deref().unwrap_or(""),
                storage,
                resolved_ips,
                storage_ips,
            )
        {
            return FileAccess::SeesFiles;
        }
        if entry.check_not_storage_host && !not_storage_host(src.url.as_deref().unwrap_or(""), storage) {
            return FileAccess::SeesFiles;
        }
        return FileAccess::Public;
    }

    // Directory server entries: explicit `file_access == "public"` plus runtime address check.
    if src.directory {
        if parse_file_access(src.file_access.as_deref()) != FileAccess::Public {
            return FileAccess::SeesFiles;
        }
        return if address_public_and_not_storage(
            src.url.as_deref().unwrap_or(""),
            storage,
            resolved_ips,
            storage_ips,
        ) {
            FileAccess::Public
        } else {
            FileAccess::SeesFiles
        };
    }

    // In-process internal server (`noevia`, auth == "internal"): decided by explicit internal-tool -> box table.
    if src.auth.as_deref() == Some("internal") && src.server_id.as_deref() == Some("noevia") {
        let Some(box_id) = table.internal_tools.get(name) else {
            return FileAccess::SeesFiles;
        };
        return match table.shipped_boxes.get(box_id) {
            Some(b) if b.kind == "public" => FileAccess::Public,
            _ => FileAccess::SeesFiles,
        };
    }

    // Operator-configured MCP servers: must appear explicitly as `public` in shippedServers, plus runtime address check.
    let Some(server_id) = src.server_id.as_deref().filter(|s| !s.is_empty()) else {
        return FileAccess::SeesFiles;
    };
    let Some(entry) = table.shipped_servers.get(server_id) else {
        return FileAccess::SeesFiles;
    };
    if entry.kind != "public" {
        return FileAccess::SeesFiles;
    }
    if entry.check_address
        && !address_public_and_not_storage(
            src.url.as_deref().unwrap_or(""),
            storage,
            resolved_ips,
            storage_ips,
        )
    {
        return FileAccess::SeesFiles;
    }
    if entry.check_not_storage_host && !not_storage_host(src.url.as_deref().unwrap_or(""), storage)
    {
        return FileAccess::SeesFiles;
    }
    FileAccess::Public
}

/// Whether evaluating `source` requires a runtime DNS lookup of `source.url`.
pub fn needs_address_check(source: Option<&ToolSource>) -> bool {
    let Some(src) = source else {
        return false;
    };
    if matches!(src.auth.as_deref(), Some("nextcloud" | "internal")) {
        return false;
    }
    let Some(table) = source_table() else {
        return false;
    };
    if let Some(builtin) = src.builtin.as_deref().filter(|b| !b.is_empty()) {
        if src.directory {
            return false;
        }
        return table
            .shipped_sources
            .get(builtin)
            .is_some_and(|e| e.kind == "public" && e.check_address);
    }
    if src.directory {
        return parse_file_access(src.file_access.as_deref()) == FileAccess::Public;
    }
    src.server_id
        .as_deref()
        .and_then(|id| table.shipped_servers.get(id))
        .is_some_and(|e| e.kind == "public" && e.check_address)
}

/// Whether the call can touch a Diary place, decided by `source`. `storage: None` means the connection could not be
/// read, so the place cannot be judged (`true` unless a shipped source without address check is `public`).
pub fn touches_with_source(
    name: &str,
    args: &JValue,
    storage: Option<EgressStorage>,
    source: Option<&ToolSource>,
    resolved_ips: Option<&[String]>,
    storage_ips: Option<&[String]>,
) -> bool {
    if let Some(at) = storage.as_ref() {
        // No storage is connected: no tool has anything to read there.
        if at.kind == "local" {
            return false;
        }
    }
    if classify_source(name, source, storage.as_ref(), resolved_ips, storage_ips)
        == FileAccess::Public
    {
        return false;
    }
    let Some(mut at) = storage else {
        return true;
    };
    if relative_to_base_tool(name, source) {
        at.base_url = String::new();
        at.former = at
            .former
            .iter()
            .flat_map(|f| f.shut.iter())
            .map(|folder| Former {
                id: String::new(),
                base: String::new(),
                folder: folder.clone(),
                shut: Vec::new(),
            })
            .collect();
    }
    let mut strange = false;
    let plain = plain("", args, &mut strange);
    let Some(text) = js_json::stringify(&plain) else {
        return true;
    };
    // The outside providers' own guard (#452, #4540), asked as for a search: that also refuses a folder above, no folder
    // at all, a file named by its id, and everything where the Diary folder can't be worked out.
    let outside = provider_egress::Provider {
        external: true,
        ..Default::default()
    };
    strange
        || provider_egress::tool_refusal(
            Some(&outside),
            &units("nc_webdav_find_by_name"),
            &chat_egress::Value::Str(units(&text)),
            Some(&crate::chat_provider::egress_storage(&at)),
        )
        .is_some()
}

/// The arguments as they are judged: a file's or a comment's text left out, and no spaces around a name (some servers and
/// our own path rule drop them, so the names can't be told apart). `strange` is set at a link that can't be judged.
fn plain(key: &str, value: &JValue, strange: &mut bool) -> JValue {
    match value {
        JValue::Str(_) if key == "content" || key == "message" => JValue::from(""),
        JValue::Str(s) => {
            *strange |= strange_link(s);
            let parts: Vec<&str> = s
                .split(['/', '\\'])
                // As JavaScript's trim.
                .map(|p| {
                    p.trim_matches(|c: char| {
                        (c.is_whitespace() && c != '\u{85}') || c == '\u{feff}'
                    })
                })
                .collect();
            JValue::Str(parts.join("/"))
        }
        JValue::Arr(items) => JValue::Arr(items.iter().map(|v| plain("", v, strange)).collect()),
        JValue::Obj(pairs) => JValue::Obj(
            pairs
                .iter()
                .map(|(k, v)| (k.clone(), plain(k, v, strange)))
                .collect(),
        ),
        other => other.clone(),
    }
}

/// A link that isn't one to the person's own files names a place nobody can tell.
fn strange_link(text: &str) -> bool {
    let mut text = units(text);
    for _ in 0..3 {
        match decode_uri_component(&text) {
            Some(t) => text = t,
            None => break,
        }
    }
    let text = String::from_utf16_lossy(&text).to_ascii_lowercase();
    let own_files = || {
        text.match_indices("remote.php/").any(|(at, found)| {
            let rest = text.get(at + found.len()..).unwrap_or("");
            rest.strip_prefix("webdav")
                .is_some_and(|r| r.is_empty() || r.starts_with('/'))
                || rest
                    .strip_prefix("dav/files/")
                    .is_some_and(|r| !r.is_empty() && !r.starts_with('/'))
        })
    };
    (text.contains("://") || text.contains(".php/")) && !own_files()
}

async fn resolve_with_deadline(host: &str) -> Vec<String> {
    match tokio::time::timeout(LOOKUP_DEADLINE, crate::egress::lookup_host(host, 0)).await {
        Ok(Ok(addrs)) => addrs.into_iter().map(|a| a.ip().to_string()).collect(),
        _ => Vec::new(),
    }
}

/// [`touches_with_source`] for the account `user`, reading its connection and resolving DNS at call time whenever
/// `source` needs an address check.
pub async fn touched(
    app: &Arc<App>,
    user: &str,
    name: &str,
    args: &JValue,
    source: Option<&ToolSource>,
) -> bool {
    let storage = {
        let (app, user) = (Arc::clone(app), user.to_owned());
        tokio::task::spawn_blocking(move || connection(&app, &user))
            .await
            .ok()
            .flatten()
    };
    if storage.as_ref().is_some_and(|at| at.kind == "local") {
        return false;
    }
    if !needs_address_check(source) {
        return touches_with_source(name, args, storage, source, None, None);
    }
    let url = source.and_then(|s| s.url.as_deref()).unwrap_or("");
    let Some(target_host) = host_key(url) else {
        return touches_with_source(name, args, storage, source, Some(&[]), None);
    };
    let Some(at) = storage.as_ref() else {
        return touches_with_source(name, args, storage, source, Some(&[]), None);
    };
    let Some(active_host) = host_key(&at.base_url) else {
        return touches_with_source(name, args, storage, source, Some(&[]), Some(&[]));
    };
    let mut stored_hosts = storage_hosts(at);
    if stored_hosts.is_empty() || stored_hosts.contains(&target_host) {
        return touches_with_source(name, args, storage, source, Some(&[]), Some(&[]));
    }
    let active_ips = if let Some(ip) = canonical_ip_key(&active_host) {
        vec![ip.to_string()]
    } else {
        resolve_with_deadline(&active_host).await
    };
    if active_ips.is_empty() {
        // Active storage DNS failure: fail closed to sees_files instead of skipping the storage-IP check.
        return touches_with_source(name, args, storage, source, Some(&[]), Some(&[]));
    }
    let resolved_ips = if let Some(ip) = canonical_ip_key(&target_host) {
        vec![ip.to_string()]
    } else {
        resolve_with_deadline(&target_host).await
    };
    stored_hosts.remove(&active_host);
    let mut storage_ips = active_ips;
    for h in stored_hosts {
        if let Some(ip) = canonical_ip_key(&h) {
            storage_ips.push(ip.to_string());
        } else {
            storage_ips.extend(resolve_with_deadline(&h).await);
        }
    }
    touches_with_source(
        name,
        args,
        storage,
        source,
        Some(&resolved_ips),
        Some(&storage_ips),
    )
}

/// The account's storage address and Diary places; its credential is never opened.
fn connection(app: &Arc<App>, user: &str) -> Option<EgressStorage> {
    let role = crate::text_write_op::account_role(app, user).ok()??;
    let identity = Identity {
        user: PublicUser {
            id: user.to_owned(),
            username: String::new(),
            display_name: String::new(),
            role,
            disabled: false,
            diary_enabled: false,
            onboarded: true,
        },
        account_role: role,
        credential: Credential::Legacy,
    };
    let store = app.identity.store_blocking().ok()?;
    egress_projection(&store, &identity).ok()
}

/// What a call that would touch the Diary answers when its chat can't be marked (Node's `UNMARKED_TEXT`).
pub const UNMARKED: &str = "ERROR: This tool was not run: it may reach your Diary folder, and this chat could not be marked as using the Diary. Nothing was read or changed.";

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]
mod tests {
    use super::*;
    use serde_json::Value;

    const VECTORS: &str = include_str!("../../../../core/contracts/diary-place.v1.vectors.json");

    fn parse_storage(s: &Value) -> Option<EgressStorage> {
        let text = |v: &Value| v.as_str().unwrap_or("").to_owned();
        let unread = s.is_null() || s.get("formerFolders").is_some_and(Value::is_null);
        (!unread).then(|| EgressStorage {
            kind: text(&s["kind"]),
            corpus_root: text(&s["corpusRoot"]),
            base_url: text(&s["baseUrl"]),
            former: s["formerFolders"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|f| Former {
                    id: String::new(),
                    base: text(&f["base"]),
                    folder: text(&f["folder"]),
                    shut: f["shut"].as_array().unwrap().iter().map(text).collect(),
                })
                .collect(),
        })
    }

    fn expand_ip_tokens(raw: &str) -> String {
        raw.replace("<HOME_A>", "192.168.1.9") // host-hygiene: allow private-ipv4 -- RFC 1918 synthetic test vector
            .replace("<HOME_B>", "192.168.1.20") // host-hygiene: allow private-ipv4 -- RFC 1918 synthetic test vector
            .replace("<PRIV_10A>", "10.0.0.1") // host-hygiene: allow private-ipv4 -- RFC 1918 synthetic test vector
            .replace("<PRIV_10B>", "10.0.0.5") // host-hygiene: allow private-ipv4 -- RFC 1918 synthetic test vector
            .replace("<LINK_LOCAL>", "169.254.169.254") // host-hygiene: allow link-local-ula -- RFC 3927 synthetic IMDS test vector
            .replace("<CGNAT>", "100.64.0.1") // host-hygiene: allow cgnat-tailnet -- RFC 6598 synthetic CGNAT test vector
    }

    fn parse_source(v: &Value) -> Option<ToolSource> {
        (!v.is_null()).then(|| ToolSource {
            server_id: v["serverId"].as_str().map(str::to_owned),
            auth: v["auth"].as_str().map(str::to_owned),
            directory: v["directory"].as_bool().unwrap_or(false),
            url: v["url"].as_str().map(expand_ip_tokens),
            file_access: v["fileAccess"].as_str().map(str::to_owned),
            builtin: v["builtin"].as_str().map(str::to_owned),
        })
    }

    fn legacy_source_for(name: &str) -> ToolSource {
        if name.starts_with("storage_") || name == "project_read_file" {
            ToolSource {
                server_id: Some("noevia".into()),
                auth: Some("internal".into()),
                ..Default::default()
            }
        } else if name.starts_with("tavily_") {
            ToolSource {
                server_id: Some("tavily".into()),
                auth: Some("bearer".into()),
                url: Some("https://mcp.tavily.com/mcp".into()),
                ..Default::default()
            }
        } else {
            ToolSource {
                server_id: Some("nextcloud".into()),
                auth: Some("nextcloud".into()),
                ..Default::default()
            }
        }
    }

    /// Runs all 110 existing cases through the source-based check with no special-case logic.
    #[test]
    fn the_place_decides_as_in_node() {
        let table: Value = serde_json::from_str(VECTORS).unwrap();
        let (mut ran, mut inside) = (0, 0);
        let public_ip = vec!["8.8.8.8".to_owned()];
        for row in table["cases"].as_array().unwrap() {
            let s = &table["storages"][row["storage"].as_str().unwrap()];
            let name = row["tool"].as_str().unwrap();
            let args = js_json::parse(&row["args"].to_string()).unwrap();
            let src = legacy_source_for(name);
            let got = touches_with_source(
                name,
                &args,
                parse_storage(s),
                Some(&src),
                Some(&public_ip),
                None,
            );
            assert_eq!(got, row["touches"].as_bool().unwrap(), "{row}");
            ran += 1;
            inside += usize::from(got);
        }
        assert!(
            ran > 60 && inside > 30 && ran - inside > 20,
            "{ran} {inside}"
        );
    }

    /// Runs all new source-based vectors from the shared contract table.
    #[test]
    fn source_rules_match_vectors() {
        let table: Value = serde_json::from_str(VECTORS).unwrap();
        let str_list = |v: &Value| -> Option<Vec<String>> {
            v.as_array().map(|arr| {
                arr.iter()
                    .filter_map(|x| x.as_str().map(expand_ip_tokens))
                    .collect()
            })
        };
        let cases = table["sourceCases"].as_array().unwrap();
        let (mut marked, mut clear) = (0usize, 0usize);
        for row in cases {
            let s = &table["storages"][row["storage"].as_str().unwrap()];
            let name = row["tool"].as_str().unwrap();
            let args = js_json::parse(&row["args"].to_string()).unwrap();
            let src = parse_source(&row["source"]);
            let resolved = str_list(&row["resolvedIps"]);
            let storage_ips = str_list(&row["storageIps"]);
            let got = touches_with_source(
                name,
                &args,
                parse_storage(s),
                src.as_ref(),
                resolved.as_deref(),
                storage_ips.as_deref(),
            );
            assert_eq!(got, row["touches"].as_bool().unwrap(), "{row}");
            if got {
                marked += 1;
            } else {
                clear += 1;
            }
        }
        assert!(
            cases.len() >= 30 && marked >= 20 && clear >= 10,
            "{} {marked} {clear}",
            cases.len()
        );
    }

    /// Guard test: walks every real tool source the Rust side builds and fails red with an actionable
    /// message if any source or internal tool lacks an explicit decision in `diary-tool-sources.v1.json`.
    #[test]
    fn every_tool_source_has_a_decided_kind() {
        let table = source_table().expect(
            "core/contracts/diary-tool-sources.v1.json must parse; fix it before adding tools",
        );

        // 1. All curated boxes (with diary write and storage tools enabled) and internal-server tools in them.
        for b in crate::mcp_manifest::manifest_with(true, true) {
            let id = b.get("id").as_str().unwrap();
            let server = b.get("server").as_str().unwrap();
            let box_entry = table.shipped_boxes.get(id).unwrap_or_else(|| {
                panic!(
                    "Toolbox '{id}' (server '{server}') has no entry in core/contracts/diary-tool-sources.v1.json shippedBoxes. Add it with kind 'sees_files' or 'public'."
                )
            });
            assert!(
                matches!(box_entry.kind.as_str(), "sees_files" | "public"),
                "Toolbox '{id}' has unknown kind '{}' in diary-tool-sources.v1.json",
                box_entry.kind
            );
            let srv = table.shipped_servers.get(server).unwrap_or_else(|| {
                panic!(
                    "Server '{server}' for toolbox '{id}' has no entry in core/contracts/diary-tool-sources.v1.json shippedServers. Add it with kind 'sees_files', 'by_box', or 'public' (with checkAddress: true)."
                )
            });
            if srv.kind == "public" {
                assert!(
                    srv.check_address,
                    "Public server '{server}' must have checkAddress: true in diary-tool-sources.v1.json"
                );
            }
            if server == "noevia" {
                if let JValue::Arr(tools) = b.get("tools") {
                    for t in tools {
                        let tname = t.as_str().unwrap();
                        let mapped = table.internal_tools.get(tname).unwrap_or_else(|| {
                            panic!(
                                "Internal tool '{tname}' in box '{id}' has no entry in core/contracts/diary-tool-sources.v1.json internalTools. Add '{tname}': '{id}'."
                            )
                        });
                        assert_eq!(mapped, id, "Internal tool '{tname}' mapped to wrong box");
                    }
                }
            }
        }

        // 2. Internal MCP catalogue served by mcp_internal_server.
        for tool in crate::mcp_internal_server::catalogue(true, true) {
            let name = tool.get("name").as_str().unwrap();
            assert!(
                table.internal_tools.contains_key(name),
                "Internal catalogue tool '{name}' has no entry in core/contracts/diary-tool-sources.v1.json internalTools. Add it before shipping."
            );
        }

        // 3. Built-in / shipped sources.
        let clock_src = table.shipped_sources.get("core-clock").unwrap_or_else(|| {
            panic!("Built-in 'core-clock' missing from diary-tool-sources.v1.json shippedSources")
        });
        assert_eq!(clock_src.kind, "public");
        let read_src = table
            .shipped_sources
            .get("core-read-file")
            .unwrap_or_else(|| {
                panic!(
                    "Built-in 'core-read-file' missing from diary-tool-sources.v1.json shippedSources"
                )
            });
        assert_eq!(read_src.kind, "sees_files");
        assert!(matches!(crate::current_time_tool::NAME, "get_current_time"));
        let kiwix_src = table
            .shipped_sources
            .get(kiwix_tools::ID)
            .unwrap_or_else(|| {
                panic!(
                    "Shipped source '{}' missing from diary-tool-sources.v1.json shippedSources",
                    kiwix_tools::ID
                )
            });
        assert!(kiwix_src.check_not_storage_host && !kiwix_src.check_address);
        assert!(
            table.shipped_sources.contains_key("gdrive"),
            "Shipped source 'gdrive' missing from diary-tool-sources.v1.json shippedSources"
        );
        assert!(!drive_tools::TOOLS.is_empty());
        assert!(
            table.shipped_sources.contains_key("specialist-page-save"),
            "Shipped source 'specialist-page-save' missing from diary-tool-sources.v1.json shippedSources"
        );
        assert_eq!(crate::tool_runner::PAGE_SAVE, "space_page_save");

        // 4. Storage tools crate (when compiled in).
        #[cfg(feature = "rust-storage-browse")]
        for tool in storage_tools::TOOLS {
            let mapped = table.internal_tools.get(tool.name).unwrap_or_else(|| {
                panic!(
                    "Storage tool '{}' missing from core/contracts/diary-tool-sources.v1.json internalTools. Add it under 'storage-files'.",
                    tool.name
                )
            });
            assert_eq!(mapped, "storage-files");
            assert!(relative_to_base_tool(tool.name, None));
        }

        // 5. Diary tools are always sees_files.
        let internal_src = ToolSource {
            server_id: Some("noevia".into()),
            auth: Some("internal".into()),
            ..Default::default()
        };
        for name in ["diary_read_today", "diary_read_month", "diary_list_months", "diary_append"] {
            assert_eq!(
                classify_source(name, Some(&internal_src), None, None, None),
                FileAccess::SeesFiles,
                "Diary tool '{name}' must stay sees_files"
            );
        }

        // 6. Unknown operator server (from settings list) and unknown directory server default to sees_files.
        let parsed = mcp_servers::parse_servers(
            Some(&units("custom|https://public.example/mcp|none")),
            None,
        )
        .unwrap();
        let custom = &parsed.servers[0];
        let custom_src = ToolSource {
            server_id: Some(String::from_utf16_lossy(&custom.id)),
            url: Some(String::from_utf16_lossy(&custom.url)),
            auth: Some(custom.auth.name().to_owned()),
            ..Default::default()
        };
        let storage = EgressStorage {
            kind: "nextcloud".into(),
            base_url: "https://cloud.example/remote.php/dav/files/qa".into(),
            corpus_root: "Papers/Diary".into(),
            former: Vec::new(),
        };
        let pub_ip = vec!["8.8.8.8".to_owned()];
        assert_eq!(
            classify_source(
                "anything",
                Some(&custom_src),
                Some(&storage),
                Some(&pub_ip),
                None
            ),
            FileAccess::SeesFiles
        );
        for fa in [None, Some("unknown"), Some("PUBLIC"), Some("")] {
            let dir_src = ToolSource {
                server_id: Some("dir-x".into()),
                url: Some("https://public.example/mcp".into()),
                directory: true,
                file_access: fa.map(str::to_owned),
                ..Default::default()
            };
            assert_eq!(
                classify_source(
                    "anything",
                    Some(&dir_src),
                    Some(&storage),
                    Some(&pub_ip),
                    None
                ),
                FileAccess::SeesFiles,
                "directory file_access={fa:?}"
            );
        }
    }

    #[test]
    fn canonical_ip_key_normalizes_ipv4_mapped_and_ipv6() {
        let v4: IpAddr = "93.184.216.34".parse().unwrap();
        assert_eq!(canonical_ip_key("93.184.216.34"), Some(v4));
        assert_eq!(canonical_ip_key("::ffff:93.184.216.34"), Some(v4));
        assert_eq!(canonical_ip_key("::ffff:5db8:d822"), Some(v4));
        assert_eq!(canonical_ip_key("[::ffff:93.184.216.34]"), Some(v4));
        assert_eq!(canonical_ip_key("[::ffff:5db8:d822]"), Some(v4));
        assert_eq!(
            canonical_ip_key("0000:0000:0000:0000:0000:FFFF:5DB8:D822"),
            Some(v4)
        );
        assert_eq!(
            canonical_ip_key("2001:4860:4860:0000:0000:0000:0000:8888"),
            canonical_ip_key("2001:4860:4860::8888")
        );
        assert_eq!(
            canonical_ip_key("2001:0db8::1"),
            canonical_ip_key("2001:db8::1")
        );
        assert_eq!(canonical_ip_key("not-an-ip"), None);
        assert_eq!(canonical_ip_key("[::ffff:93.184.216.34"), None);
        assert_eq!(canonical_ip_key("2001:4860:4860::8888%eth0"), None);
    }
}
