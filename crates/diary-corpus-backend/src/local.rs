//! `local_storage.py`: the local-folder corpus backend (legacy tenants, dedicated volumes).

use crate::error::ignorable;
use crate::realpath::{join, name, parent, resolve, within};
use crate::volume::check_volume;
use crate::{CorpusBackend, Entry, Error, Put, PutOutcome};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::hash_map::RandomState;
use std::ffi::OsStr;
use std::fs::{self, File, OpenOptions};
use std::hash::{BuildHasher, Hasher};
use std::io::{self, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

fn os(p: &[u8]) -> &Path {
    Path::new(OsStr::from_bytes(p))
}

/// The content version a local file reports: `"sha256:<hex>"` with the quotes.
pub fn version(data: &[u8]) -> String {
    let digest = Sha256::digest(data);
    let mut hex = String::with_capacity(64);
    for b in digest {
        hex.push_str(&format!("{b:02x}"));
    }
    format!("\"sha256:{hex}\"")
}

/// A local corpus folder.
///
/// Named difference (README D3): Python serialises writes with one lock per resolved path;
/// this port uses one lock per backend for every write, which is stricter.
#[derive(Debug)]
pub struct LocalBackend {
    root: Vec<u8>,
    volume_identity: Option<String>,
    reader_uid: Option<u32>,
    closed: AtomicBool,
    write_lock: Mutex<()>,
}

/// `os.path.expanduser` for the forms a configuration uses: `~` and `~/…` from `HOME`.
/// `~name` is refused (Python looks the user up in the password database).
fn expanduser(root: &str) -> Result<Vec<u8>, Error> {
    let Some(rest) = root.strip_prefix('~') else {
        return Ok(root.as_bytes().to_vec());
    };
    if !(rest.is_empty() || rest.starts_with('/')) {
        return Err(Error::Runtime("Could not determine home directory.".into()));
    }
    let home = std::env::var_os("HOME")
        .ok_or_else(|| Error::Runtime("Could not determine home directory.".into()))?;
    let mut home = home.as_bytes().to_vec();
    while home.len() > 1 && home.ends_with(b"/") {
        home.pop();
    }
    let mut out = if home == b"/" && !rest.is_empty() {
        Vec::new()
    } else {
        home
    };
    out.extend_from_slice(rest.as_bytes());
    if out.is_empty() {
        out.push(b'/');
    }
    Ok(out)
}

/// pathlib's `Path.mkdir(mode, parents, exist_ok)`, error precedence included: a missing
/// parent is created first (with `exist_ok=True`), and any other failure is forgiven only
/// for `exist_ok` when the path is a directory afterwards.
pub(crate) fn mkdir(path: &[u8], mode: u32, parents: bool, exist_ok: bool) -> Result<(), Error> {
    match fs::DirBuilder::new().mode(mode).create(os(path)) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            let up = parent(path);
            if !parents || up == crate::realpath::pure(path) {
                return Err(Error::io(&e, path));
            }
            mkdir(&up, 0o777, true, true)?;
            mkdir(path, mode, false, exist_ok)
        }
        Err(e) => {
            if !exist_ok || !is_dir(path)? {
                return Err(Error::io(&e, path));
            }
            Ok(())
        }
    }
}

/// `Path.is_dir()` / `is_file()` / `exists()`: stat following symlinks, `False` for the
/// errnos pathlib ignores, the error otherwise.
fn stat_follow(path: &[u8]) -> Result<Option<fs::Metadata>, Error> {
    match fs::metadata(os(path)) {
        Ok(m) => Ok(Some(m)),
        Err(e) if ignorable(&e) => Ok(None),
        Err(e) => Err(Error::io(&e, path)),
    }
}

fn is_dir(path: &[u8]) -> Result<bool, Error> {
    Ok(stat_follow(path)?.is_some_and(|m| m.is_dir()))
}

/// Python's `open(path, "rb")`: io.FileIO refuses a directory at open time.
fn open_read(path: &[u8]) -> io::Result<File> {
    let file = File::open(os(path))?;
    if file.metadata()?.is_dir() {
        return Err(io::Error::from_raw_os_error(21));
    }
    Ok(file)
}

fn fsync_dir(path: &[u8]) -> Result<(), Error> {
    let dir = File::open(os(path)).map_err(|e| Error::io(&e, path))?;
    dir.sync_all().map_err(|e| Error::fd(&e))
}

const TEMP_CHARS: &[u8] = b"abcdefghijklmnopqrstuvwxyz0123456789_";

fn temp_name(state: &RandomState, counter: u64) -> String {
    let mut hasher = state.build_hasher();
    hasher.write_u64(counter);
    let mut bits = hasher.finish();
    (0..8)
        .map(|_| {
            let index = usize::try_from(bits % TEMP_CHARS.len() as u64).unwrap_or(0);
            let c = char::from(TEMP_CHARS.get(index).copied().unwrap_or(b'a'));
            bits /= TEMP_CHARS.len() as u64;
            c
        })
        .collect()
}

/// `tempfile.mkstemp(prefix=…, suffix=…, dir=…)`: a new file, mode 0600, never an existing one.
fn mkstemp(dir: &[u8], prefix: &[u8], suffix: &[u8]) -> Result<(File, Vec<u8>), Error> {
    let state = RandomState::new();
    for attempt in 0..10_000u64 {
        let mut leaf = prefix.to_vec();
        leaf.extend_from_slice(temp_name(&state, attempt).as_bytes());
        leaf.extend_from_slice(suffix);
        let path = join(dir, &leaf);
        match OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(os(&path))
        {
            Ok(file) => return Ok((file, path)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(Error::io(&e, &path)),
        }
    }
    Err(Error::Os {
        errno: 17,
        filename: None,
        filename2: None,
    })
}

impl LocalBackend {
    /// `LocalCorpusBackend(root, volume_identity, reader_uid)`: the root is expanded and
    /// resolved; with an identity the volume is checked, otherwise the root is created.
    pub fn open(
        root: &str,
        volume_identity: Option<&str>,
        reader_uid: Option<u32>,
    ) -> Result<Self, Error> {
        let resolved = resolve(&expanduser(root)?)?;
        let identity = volume_identity.filter(|i| !i.is_empty()).map(str::to_owned);
        match &identity {
            Some(identity) => check_volume(os(&resolved), identity)?,
            None => mkdir(&resolved, 0o777, true, true)?,
        }
        Ok(Self::from_resolved(resolved, identity, reader_uid))
    }

    /// A backend over an already opened (resolved) root, without the constructor's checks:
    /// the leaf protocol opens once and then names the resolved root in every call.
    pub fn from_resolved(
        root: Vec<u8>,
        volume_identity: Option<String>,
        reader_uid: Option<u32>,
    ) -> Self {
        Self {
            root,
            volume_identity: volume_identity.filter(|i| !i.is_empty()),
            reader_uid,
            closed: AtomicBool::new(false),
            write_lock: Mutex::new(()),
        }
    }

    pub fn root(&self) -> &[u8] {
        &self.root
    }

    /// `_path(relative)`: re-check the volume, resolve under the root, refuse an escape.
    fn path(&self, relative: &str) -> Result<Vec<u8>, Error> {
        if let Some(identity) = &self.volume_identity {
            check_volume(os(&self.root), identity)?;
        }
        let candidate = resolve(&join(
            &self.root,
            relative.trim_start_matches('/').as_bytes(),
        ))?;
        if !within(&self.root, &candidate) {
            return Err(Error::Value(format!(
                "corpus path escapes configured root: {}",
                crate::py::str_repr(relative)
            )));
        }
        Ok(candidate)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, ()> {
        self.write_lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn get_at(target: &[u8]) -> Result<Option<Vec<u8>>, Error> {
        match open_read(target) {
            Ok(mut file) => {
                let mut data = Vec::new();
                file.read_to_end(&mut data).map_err(|e| Error::fd(&e))?;
                Ok(Some(data))
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(Error::io(&e, target)),
        }
    }

    fn replace_file(&self, target: &[u8], data: &[u8]) -> Result<(), Error> {
        let dir = parent(target);
        let mut prefix = b".".to_vec();
        prefix.extend_from_slice(&name(target));
        prefix.push(b'.');
        let (mut file, temp) = mkstemp(&dir, &prefix, b".tmp")?;
        let result = (|| {
            if let Some(uid) = self.reader_uid {
                std::os::unix::fs::fchown(&file, Some(uid), None).map_err(|e| Error::fd(&e))?;
            }
            file.write_all(data).map_err(|e| Error::fd(&e))?;
            file.flush().map_err(|e| Error::fd(&e))?;
            file.sync_all().map_err(|e| Error::fd(&e))?;
            drop(file);
            fs::rename(os(&temp), os(target)).map_err(|e| Error::io2(&e, &temp, Some(target)))?;
            fsync_dir(&dir)
        })();
        // Python's `finally: os.unlink(temp)`: an unlink failure other than "not found"
        // replaces whatever the write raised.
        match fs::remove_file(os(&temp)) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(Error::io(&e, &temp)),
            _ => result,
        }
    }
}

impl CorpusBackend for LocalBackend {
    fn get(&self, path: &str) -> Result<Option<(Vec<u8>, Option<String>)>, Error> {
        let target = self.path(path)?;
        Ok(Self::get_at(&target)?.map(|data| {
            let v = version(&data);
            (data, Some(v))
        }))
    }

    fn bounded(&self) -> bool {
        true
    }

    fn get_bounded(
        &self,
        path: &str,
        limit: i64,
    ) -> Result<Option<(Vec<u8>, Option<String>)>, Error> {
        let target = self.path(path)?;
        let mut file = match open_read(&target) {
            Ok(file) => file,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(Error::io(&e, &target)),
        };
        // read(limit + 1): -1 reads everything, zero nothing, below -1 is refused by io.
        let mut data = Vec::new();
        let want = limit.saturating_add(1);
        if want < -1 {
            return Err(Error::Value(
                "read length must be non-negative or -1".into(),
            ));
        }
        if want == -1 {
            file.read_to_end(&mut data).map_err(|e| Error::fd(&e))?;
        } else {
            file.take(want as u64)
                .read_to_end(&mut data)
                .map_err(|e| Error::fd(&e))?;
        }
        if i64::try_from(data.len()).unwrap_or(i64::MAX) > limit {
            return Err(Error::Value("Import file exceeds its safety limit".into()));
        }
        let v = version(&data);
        Ok(Some((data, Some(v))))
    }

    fn put(&self, path: &str, data: &[u8], put: &Put) -> Result<PutOutcome, Error> {
        if self.closed.load(Ordering::SeqCst) {
            return Err(Error::StoreClosed);
        }
        let target = self.path(path)?;
        mkdir(&parent(&target), 0o777, true, true)?;
        let _guard = self.lock();
        let current = self.get(path)?;
        let current_version = current.as_ref().and_then(|(_, v)| v.as_deref());
        if let Some(expected) = put.if_match.as_deref() {
            if current_version != Some(expected) {
                return Ok(PutOutcome {
                    ok: false,
                    version: None,
                    status: 412,
                });
            }
        } else if put.if_none_match == "*" && current.is_some() {
            return Ok(PutOutcome {
                ok: false,
                version: None,
                status: 412,
            });
        }
        self.replace_file(&target, data)?;
        Ok(PutOutcome {
            ok: true,
            version: Some(version(data)),
            status: if current.is_none() { 201 } else { 204 },
        })
    }

    fn can_create_directory(&self) -> bool {
        true
    }

    fn create_directory(&self, path: &str) -> Result<(), Error> {
        let target = self.path(path)?;
        let _guard = self.lock();
        fs::DirBuilder::new()
            .mode(0o755)
            .create(os(&target))
            .map_err(|e| Error::io(&e, &target))?;
        fsync_dir(&parent(&target))
    }

    fn exists(&self, path: &str) -> Result<bool, Error> {
        let target = self.path(path)?;
        Ok(stat_follow(&target)?.is_some_and(|m| m.is_file()))
    }

    fn list_dir(&self, path: &str) -> Result<Vec<Entry>, Error> {
        let directory = self.path(path)?;
        let Some(meta) = stat_follow(&directory)? else {
            return Ok(Vec::new());
        };
        if !meta.is_dir() {
            return Err(Error::NotADirectory(path.to_owned()));
        }
        let mut names = Vec::new();
        for item in fs::read_dir(os(&directory)).map_err(|e| Error::io(&e, &directory))? {
            let item = item.map_err(|e| Error::io(&e, &directory))?;
            let name = item
                .file_name()
                .into_string()
                .map_err(|_| Error::Unencodable)?;
            names.push(name);
        }
        // sorted(key=name.lower()) is stable: equal keys keep the directory's own order.
        names.sort_by_cached_key(|n| n.to_lowercase());
        let base = path.trim_matches('/');
        let mut entries = Vec::with_capacity(names.len());
        for child_name in names {
            let child = join(&directory, child_name.as_bytes());
            let resolved = resolve(&child)?;
            if !within(&self.root, &resolved) {
                continue;
            }
            let child_is_dir = is_dir(&child)?;
            let st = fs::metadata(os(&child)).map_err(|e| Error::io(&e, &child))?;
            let mtime_ns = i128::from(st.mtime()) * 1_000_000_000 + i128::from(st.mtime_nsec());
            let lastmod = st.mtime() as f64 + st.mtime_nsec() as f64 * 1e-9;
            let rel = [base, child_name.as_str()]
                .iter()
                .filter(|p| !p.is_empty())
                .copied()
                .collect::<Vec<_>>()
                .join("/");
            entries.push(Entry {
                path: rel,
                etag: if child_is_dir {
                    None
                } else {
                    Some(format!("\"stat:{mtime_ns}-{}\"", st.size()))
                },
                lastmod: serde_json::Number::from_f64(lastmod).map_or(Value::Null, Value::Number),
                is_dir: child_is_dir,
                name: child_name,
            });
        }
        Ok(entries)
    }

    fn close(&self) {
        // Later writes are refused: put() would otherwise recreate a deleted tenant's tree.
        self.closed.store(true, Ordering::SeqCst);
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn expanduser_forms() {
        assert_eq!(expanduser("/a").unwrap(), b"/a");
        assert_eq!(expanduser("data/corpus").unwrap(), b"data/corpus");
        assert!(matches!(expanduser("~other/x"), Err(Error::Runtime(_))));
    }

    #[test]
    fn temp_names_use_mkstemp_alphabet() {
        let state = RandomState::new();
        let n = temp_name(&state, 0);
        assert_eq!(n.len(), 8);
        assert!(n.bytes().all(|b| TEMP_CHARS.contains(&b)));
    }
}
