//! A fail-closed tar reader and a deterministic tar writer (no new dependencies).
//!
//! Reader: what `tar -xzf TGZ --strip-components=N -C DEST` does with the codeload and `git archive`
//! tarballs a release is built from (ustar names with prefix, pax `x`/`g` records, GNU `L`/`K` long
//! names; regular files, directories and symbolic links). Where GNU tar would warn, skip or follow, this
//! refuses the whole archive instead: an absolute or `..` member, a member that would be written through
//! a symlink extracted earlier, a hardlink, a device or fifo, a bad header checksum, a truncated archive.
//!
//! Writer: entries in the given order, directories recursed in byte order of their names, every header
//! with uid/gid 0, empty user and group names and one fixed mtime; modes are 0755 for directories and
//! executables, 0644 for other files, 0777 for symlinks. Names longer than the ustar fields get a pax
//! `x` record (`path`, `linkpath`, `size`), which GNU tar, bsdtar and Docker all read.
//!
//! Ceilings (#3157): the reader holds the whole archive in memory, so [`Limits`] bound the compressed
//! input, the expanded tar stream, each pax/GNU name record and the member count. Every size is checked
//! before its buffer is allocated, and an archive over any of them is refused as a whole.

use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};

const BLOCK: usize = 512;
const BLOCK_U64: u64 = 512;

/// Ceilings on one archive. [`LIMITS`] are the ones a release uses; tests pass smaller ones.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// Bytes of gzip input ([`read_gz_limited`]; [`crate::source`] also checks the downloaded file).
    pub compressed_bytes: u64,
    /// Bytes of the expanded tar stream up to its end marker: headers, member data and padding.
    pub expanded_bytes: u64,
    /// Bytes of one pax `x`/`g` record or GNU `L`/`K` long name.
    pub metadata_bytes: u64,
    /// Members returned (files, directories and symlinks; pax and long-name records are not members).
    pub members: usize,
}

/// The release ceilings, the same numbers as `fetch_remote` in deploy/tools/assemble-release.sh. At
/// c3780c8b the whole monorepo is 52 MB as tar.gz, 428 MB as tar and 8 797 members (rs/ alone: 31 MB,
/// 313 MB, 5 244), so these leave about 5x room in size and 11x in members.
pub const LIMITS: Limits = Limits {
    compressed_bytes: 256 << 20,
    expanded_bytes: 2048 << 20,
    metadata_bytes: 1 << 20,
    members: 100_000,
};

/// One member as the reader saw it (after pax/GNU names are applied, before strip).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    File { executable: bool, data: Vec<u8> },
    Dir,
    Symlink { target: Vec<u8> },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// The member name, bytes, without a trailing `/`.
    pub name: Vec<u8>,
    pub kind: Kind,
}

fn bad(msg: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg.into())
}

fn field(h: &[u8; BLOCK], start: usize, len: usize) -> &[u8] {
    h.get(start..start + len).unwrap_or_default()
}

fn cstr(b: &[u8]) -> &[u8] {
    match b.iter().position(|c| *c == 0) {
        Some(i) => b.get(..i).unwrap_or_default(),
        None => b,
    }
}

/// An octal numeric field (spaces/NULs around it), or GNU base-256 for large sizes.
fn number(b: &[u8]) -> io::Result<u64> {
    if let Some(first) = b.first() {
        if first & 0x80 != 0 {
            let mut v: u64 = u64::from(first & 0x7f);
            for c in b.get(1..).unwrap_or_default() {
                v = v
                    .checked_mul(256)
                    .and_then(|v| v.checked_add(u64::from(*c)))
                    .ok_or_else(|| bad("tar: number overflow"))?;
            }
            return Ok(v);
        }
    }
    let s = cstr(b);
    let s: Vec<u8> = s.iter().copied().filter(|c| *c != b' ').collect();
    if s.is_empty() {
        return Ok(0);
    }
    let mut v: u64 = 0;
    for c in s {
        if !(b'0'..=b'7').contains(&c) {
            return Err(bad("tar: bad octal field"));
        }
        v = v
            .checked_mul(8)
            .and_then(|v| v.checked_add(u64::from(c - b'0')))
            .ok_or_else(|| bad("tar: number overflow"))?;
    }
    Ok(v)
}

fn checksum_ok(h: &[u8; BLOCK]) -> io::Result<bool> {
    let want = number(field(h, 148, 8))?;
    let mut unsigned: u64 = 0;
    let mut signed: i64 = 0;
    for (i, c) in h.iter().enumerate() {
        let c = if (148..156).contains(&i) { b' ' } else { *c };
        unsigned += u64::from(c);
        signed += i64::from(c as i8);
    }
    Ok(want == unsigned || i64::try_from(want).ok() == Some(signed))
}

/// What is left of [`Limits::expanded_bytes`]; `take` refuses before anything over it is allocated.
struct Budget {
    left: u64,
}

impl Budget {
    fn take(&mut self, n: u64) -> io::Result<()> {
        self.left = self
            .left
            .checked_sub(n)
            .ok_or_else(|| bad("tar: archive is over the expanded size limit"))?;
        Ok(())
    }
}

const OVER_COMPRESSED: &str = "tar: archive is over the compressed size limit";

/// A reader that fails once more than `left` bytes come through it. `tripped` stays set, so the caller
/// can report the ceiling even where a reader in between rewords the error.
struct Ceiling<'a> {
    inner: &'a mut dyn Read,
    left: u64,
    tripped: bool,
}

impl Read for Ceiling<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.tripped {
            return Err(bad(OVER_COMPRESSED));
        }
        // Ask for at most one byte past the ceiling: enough to tell "over" from "exactly at it".
        let cap = usize::try_from(self.left.saturating_add(1)).unwrap_or(usize::MAX);
        let want = buf.len().min(cap);
        let n = self.inner.read(buf.get_mut(..want).unwrap_or_default())?;
        let got = u64::try_from(n).unwrap_or(u64::MAX);
        match self.left.checked_sub(got) {
            Some(left) => self.left = left,
            None => {
                self.tripped = true;
                return Err(bad(OVER_COMPRESSED));
            }
        }
        Ok(n)
    }
}

fn read_block(r: &mut dyn Read, buf: &mut [u8; BLOCK]) -> io::Result<bool> {
    let mut got = 0;
    while got < BLOCK {
        let n = r.read(buf.get_mut(got..).unwrap_or_default())?;
        if n == 0 {
            if got == 0 {
                return Ok(false);
            }
            return Err(bad("tar: truncated header"));
        }
        got += n;
    }
    Ok(true)
}

/// One member's data and its padding, charged to `budget` before the buffer is allocated.
fn read_data(r: &mut dyn Read, size: u64, budget: &mut Budget) -> io::Result<Vec<u8>> {
    let padded = size
        .checked_add((BLOCK_U64 - size % BLOCK_U64) % BLOCK_U64)
        .ok_or_else(|| bad("tar: member too large"))?;
    budget.take(padded)?;
    let len = usize::try_from(size).map_err(|_| bad("tar: member too large"))?;
    let mut data = vec![0u8; len];
    r.read_exact(&mut data)
        .map_err(|_| bad("tar: truncated member"))?;
    let pad = (BLOCK - len % BLOCK) % BLOCK;
    let mut skip = vec![0u8; pad];
    r.read_exact(&mut skip)
        .map_err(|_| bad("tar: truncated member"))?;
    Ok(data)
}

/// pax records `LEN key=value\n`.
fn pax(data: &[u8]) -> io::Result<BTreeMap<String, Vec<u8>>> {
    let mut out = BTreeMap::new();
    let mut rest = data;
    while !rest.is_empty() {
        let sp = rest
            .iter()
            .position(|c| *c == b' ')
            .ok_or_else(|| bad("tar: bad pax record"))?;
        let len: usize = std::str::from_utf8(rest.get(..sp).unwrap_or_default())
            .ok()
            .and_then(|s| s.parse().ok())
            .ok_or_else(|| bad("tar: bad pax length"))?;
        let rec = rest.get(..len).ok_or_else(|| bad("tar: bad pax length"))?;
        if len <= sp + 1 || rec.last() != Some(&b'\n') {
            return Err(bad("tar: bad pax record"));
        }
        let body = rec.get(sp + 1..len - 1).unwrap_or_default();
        let eq = body
            .iter()
            .position(|c| *c == b'=')
            .ok_or_else(|| bad("tar: bad pax record"))?;
        let key = String::from_utf8_lossy(body.get(..eq).unwrap_or_default()).into_owned();
        out.insert(key, body.get(eq + 1..).unwrap_or_default().to_vec());
        rest = rest.get(len..).unwrap_or_default();
    }
    Ok(out)
}

/// One pax or long-name record, refused over [`Limits::metadata_bytes`] before it is read.
fn read_meta(
    r: &mut dyn Read,
    size: u64,
    limits: &Limits,
    budget: &mut Budget,
) -> io::Result<Vec<u8>> {
    if size > limits.metadata_bytes {
        return Err(bad("tar: pax or long-name record is over the size limit"));
    }
    read_data(r, size, budget)
}

/// Read every member of an uncompressed tar stream, within [`LIMITS`].
pub fn read_all(r: &mut dyn Read) -> io::Result<Vec<Entry>> {
    read_all_limited(r, &LIMITS)
}

/// [`read_all`] within the given ceilings.
pub fn read_all_limited(r: &mut dyn Read, limits: &Limits) -> io::Result<Vec<Entry>> {
    let mut budget = Budget {
        left: limits.expanded_bytes,
    };
    let mut out = Vec::new();
    let mut h = [0u8; BLOCK];
    let mut long_name: Option<Vec<u8>> = None;
    let mut long_link: Option<Vec<u8>> = None;
    let mut local: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut global: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut ended = false;
    while read_block(r, &mut h)? {
        budget.take(BLOCK_U64)?;
        if h.iter().all(|c| *c == 0) {
            ended = true;
            break;
        }
        if !checksum_ok(&h)? {
            return Err(bad("tar: header checksum mismatch"));
        }
        let typeflag = h.get(156).copied().unwrap_or(0);
        let pax_size = local.get("size").or_else(|| global.get("size")).cloned();
        let size = match pax_size {
            Some(v) => String::from_utf8_lossy(&v)
                .parse::<u64>()
                .map_err(|_| bad("tar: bad pax size"))?,
            None => number(field(&h, 124, 12))?,
        };
        match typeflag {
            b'x' => {
                local = pax(&read_meta(
                    r,
                    number(field(&h, 124, 12))?,
                    limits,
                    &mut budget,
                )?)?;
                continue;
            }
            b'g' => {
                for (k, v) in pax(&read_meta(
                    r,
                    number(field(&h, 124, 12))?,
                    limits,
                    &mut budget,
                )?)? {
                    global.insert(k, v);
                }
                continue;
            }
            b'L' => {
                long_name = Some(cstr(&read_meta(r, size, limits, &mut budget)?).to_vec());
                continue;
            }
            b'K' => {
                long_link = Some(cstr(&read_meta(r, size, limits, &mut budget)?).to_vec());
                continue;
            }
            _ => {}
        }
        if out.len() >= limits.members {
            return Err(bad("tar: archive is over the member count limit"));
        }
        let ustar = field(&h, 257, 5) == b"ustar";
        let mut name = cstr(field(&h, 0, 100)).to_vec();
        if ustar {
            let prefix = cstr(field(&h, 345, 155));
            if !prefix.is_empty() && field(&h, 263, 2) == b"00" {
                let mut full = prefix.to_vec();
                full.push(b'/');
                full.extend_from_slice(&name);
                name = full;
            }
        }
        if let Some(n) = long_name.take() {
            name = n;
        }
        if let Some(n) = local.get("path").or_else(|| global.get("path")) {
            name = n.clone();
        }
        let mut link = cstr(field(&h, 157, 100)).to_vec();
        if let Some(l) = long_link.take() {
            link = l;
        }
        if let Some(l) = local.get("linkpath").or_else(|| global.get("linkpath")) {
            link = l.clone();
        }
        local.clear();
        let mode = number(field(&h, 100, 8))?;
        let kind = match typeflag {
            b'0' | 0 | b'7' => Kind::File {
                executable: mode & 0o111 != 0,
                data: read_data(r, size, &mut budget)?,
            },
            b'5' => {
                read_data(r, size, &mut budget)?;
                Kind::Dir
            }
            b'2' => {
                read_data(r, size, &mut budget)?;
                Kind::Symlink { target: link }
            }
            b'1' => return Err(bad("tar: hardlink members are refused")),
            other => {
                return Err(bad(format!(
                    "tar: member type {:?} is refused",
                    char::from(other)
                )))
            }
        };
        while name.last() == Some(&b'/') {
            name.pop();
        }
        out.push(Entry { name, kind });
    }
    if !ended && !out.is_empty() {
        // GNU tar accepts a missing end-of-archive marker with a warning; a release tarball always has one.
        return Err(bad("tar: missing end-of-archive marker"));
    }
    Ok(out)
}

/// Read a gzip-compressed tar stream (`tar -xz`), within [`LIMITS`].
pub fn read_gz(r: &mut dyn Read) -> io::Result<Vec<Entry>> {
    read_gz_limited(r, &LIMITS)
}

/// [`read_gz`] within the given ceilings: the gzip input is cut off past `compressed_bytes`.
pub fn read_gz_limited(r: &mut dyn Read, limits: &Limits) -> io::Result<Vec<Entry>> {
    let mut capped = Ceiling {
        inner: r,
        left: limits.compressed_bytes,
        tripped: false,
    };
    let read = {
        let mut gz = flate2::read::MultiGzDecoder::new(&mut capped);
        read_all_limited(&mut gz, limits)
    };
    if capped.tripped {
        return Err(bad(OVER_COMPRESSED));
    }
    read
}

/// Member name components, refused when absolute, empty or with `..` (GNU tar strips or skips those).
fn components(name: &[u8]) -> io::Result<Vec<&[u8]>> {
    if name.first() == Some(&b'/') {
        return Err(bad(format!(
            "tar: absolute member {}",
            String::from_utf8_lossy(name)
        )));
    }
    let parts: Vec<&[u8]> = name
        .split(|c| *c == b'/')
        .filter(|p| !p.is_empty() && *p != b".")
        .collect();
    if parts.iter().any(|p| *p == b"..") {
        return Err(bad(format!(
            "tar: member with '..': {}",
            String::from_utf8_lossy(name)
        )));
    }
    Ok(parts)
}

#[cfg(unix)]
fn os_path(parts: &[&[u8]]) -> PathBuf {
    use std::os::unix::ffi::OsStrExt;
    let mut p = PathBuf::new();
    for part in parts {
        p.push(std::ffi::OsStr::from_bytes(part));
    }
    p
}

/// Make every parent of `rel` under `dest` a real directory (never through a symlink).
fn real_parents(dest: &Path, rel: &Path) -> io::Result<()> {
    let mut at = dest.to_path_buf();
    let parents: Vec<Component> = rel
        .parent()
        .map(|p| p.components().collect())
        .unwrap_or_default();
    for c in parents {
        at.push(c);
        match fs::symlink_metadata(&at) {
            Ok(m) if m.file_type().is_dir() => {}
            Ok(_) => return Err(bad(format!("tar: {} is not a directory", at.display()))),
            Err(e) if e.kind() == io::ErrorKind::NotFound => fs::create_dir(&at)?,
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(mode))
}

/// `tar -x --strip-components=STRIP -C DEST` over decoded members. Members with no more than STRIP
/// components are skipped (GNU tar does the same). Returns the number of members written.
#[cfg(unix)]
pub fn extract(entries: &[Entry], strip: usize, dest: &Path) -> io::Result<usize> {
    use std::os::unix::ffi::OsStrExt;
    let mut written = 0;
    for e in entries {
        let parts = components(&e.name)?;
        let Some(kept) = parts.get(strip..) else {
            continue;
        };
        if kept.is_empty() {
            continue;
        }
        let rel = os_path(kept);
        real_parents(dest, &rel)?;
        let path = dest.join(&rel);
        let existing = fs::symlink_metadata(&path).ok();
        match &e.kind {
            Kind::Dir => match existing {
                Some(m) if m.file_type().is_dir() => {}
                Some(_) => {
                    return Err(bad(format!(
                        "tar: {} exists and is not a directory",
                        path.display()
                    )))
                }
                None => fs::create_dir(&path)?,
            },
            Kind::File { executable, data } => {
                if let Some(m) = existing {
                    if m.file_type().is_dir() {
                        return Err(bad(format!("tar: {} is a directory", path.display())));
                    }
                    fs::remove_file(&path)?;
                }
                fs::write(&path, data)?;
                set_mode(&path, if *executable { 0o755 } else { 0o644 })?;
            }
            Kind::Symlink { target } => {
                if let Some(m) = existing {
                    if m.file_type().is_dir() {
                        return Err(bad(format!("tar: {} is a directory", path.display())));
                    }
                    fs::remove_file(&path)?;
                }
                std::os::unix::fs::symlink(std::ffi::OsStr::from_bytes(target), &path)?;
            }
        }
        written += 1;
    }
    Ok(written)
}

/// The deterministic writer.
pub struct Writer<W: Write> {
    out: W,
    mtime: u64,
}

fn octal(buf: &mut [u8], v: u64) {
    // width-1 octal digits, zero padded, NUL terminated
    let width = buf.len().saturating_sub(1);
    let s = format!("{v:0width$o}");
    let bytes = s.as_bytes();
    let n = bytes.len().min(width);
    if let (Some(dst), Some(src)) = (buf.get_mut(..n), bytes.get(bytes.len() - n..)) {
        dst.copy_from_slice(src);
    }
    if let Some(last) = buf.get_mut(width) {
        *last = 0;
    }
}

fn put(h: &mut [u8; BLOCK], start: usize, bytes: &[u8]) {
    if let Some(dst) = h.get_mut(start..start + bytes.len()) {
        dst.copy_from_slice(bytes);
    }
}

fn fits_octal(v: u64, width: usize) -> bool {
    u32::try_from(3 * width)
        .ok()
        .and_then(|bits| 1u64.checked_shl(bits))
        .is_none_or(|limit| v < limit)
}

impl<W: Write> Writer<W> {
    pub fn new(out: W, mtime: u64) -> Self {
        Writer { out, mtime }
    }

    fn header(
        &mut self,
        name: &[u8],
        typeflag: u8,
        mode: u64,
        size: u64,
        link: &[u8],
    ) -> io::Result<()> {
        let mut h = [0u8; BLOCK];
        put(
            &mut h,
            0,
            name.get(..name.len().min(100)).unwrap_or_default(),
        );
        octal(h.get_mut(100..108).unwrap_or_default(), mode);
        octal(h.get_mut(108..116).unwrap_or_default(), 0);
        octal(h.get_mut(116..124).unwrap_or_default(), 0);
        octal(
            h.get_mut(124..136).unwrap_or_default(),
            if fits_octal(size, 11) { size } else { 0 },
        );
        octal(
            h.get_mut(136..148).unwrap_or_default(),
            if fits_octal(self.mtime, 11) {
                self.mtime
            } else {
                0
            },
        );
        put(&mut h, 148, b"        ");
        if let Some(t) = h.get_mut(156) {
            *t = typeflag;
        }
        put(
            &mut h,
            157,
            link.get(..link.len().min(100)).unwrap_or_default(),
        );
        put(&mut h, 257, b"ustar\x0000");
        octal(h.get_mut(329..337).unwrap_or_default(), 0);
        octal(h.get_mut(337..345).unwrap_or_default(), 0);
        let sum: u64 = h.iter().map(|c| u64::from(*c)).sum();
        let s = format!("{sum:06o}\0 ");
        put(&mut h, 148, s.as_bytes());
        self.out.write_all(&h)
    }

    fn pad(&mut self, len: u64) -> io::Result<()> {
        let rem = usize::try_from(len % BLOCK as u64).unwrap_or(0);
        if rem != 0 {
            self.out.write_all(&vec![0u8; BLOCK - rem])?;
        }
        Ok(())
    }

    fn pax_if_needed(&mut self, name: &[u8], link: &[u8], size: u64) -> io::Result<()> {
        let mut records: Vec<u8> = Vec::new();
        let mut add = |key: &str, value: &[u8]| {
            // LEN counts itself: find the fixed point.
            let base = key.len() + value.len() + 3;
            let mut len = base + 1;
            while len.to_string().len() + base != len {
                len = len.to_string().len() + base;
            }
            records.extend_from_slice(format!("{len} {key}=").as_bytes());
            records.extend_from_slice(value);
            records.push(b'\n');
        };
        if name.len() > 100 {
            add("path", name);
        }
        if link.len() > 100 {
            add("linkpath", link);
        }
        if !fits_octal(size, 11) {
            add("size", size.to_string().as_bytes());
        }
        if records.is_empty() {
            return Ok(());
        }
        let len = records.len() as u64;
        self.header(b"././@PaxHeader", b'x', 0o644, len, b"")?;
        self.out.write_all(&records)?;
        self.pad(len)
    }

    /// One regular file member.
    pub fn file(&mut self, name: &[u8], executable: bool, data: &[u8]) -> io::Result<()> {
        let size = data.len() as u64;
        self.pax_if_needed(name, b"", size)?;
        self.header(
            name,
            b'0',
            if executable { 0o755 } else { 0o644 },
            size,
            b"",
        )?;
        self.out.write_all(data)?;
        self.pad(size)
    }

    /// One directory member (`name/`).
    pub fn dir(&mut self, name: &[u8]) -> io::Result<()> {
        let mut n = name.to_vec();
        n.push(b'/');
        self.pax_if_needed(&n, b"", 0)?;
        self.header(&n, b'5', 0o755, 0, b"")
    }

    /// One symlink member.
    pub fn symlink(&mut self, name: &[u8], target: &[u8]) -> io::Result<()> {
        self.pax_if_needed(name, target, 0)?;
        self.header(name, b'2', 0o777, 0, target)
    }

    /// `tar -c -C ROOT REL`: the member and, for a directory, everything under it in byte order.
    #[cfg(unix)]
    pub fn add_path(&mut self, root: &Path, rel: &[u8]) -> io::Result<()> {
        use std::os::unix::ffi::{OsStrExt, OsStringExt};
        use std::os::unix::fs::PermissionsExt;
        let path = root.join(std::ffi::OsStr::from_bytes(rel));
        let meta = fs::symlink_metadata(&path)?;
        let ft = meta.file_type();
        if ft.is_symlink() {
            let target = fs::read_link(&path)?.into_os_string().into_vec();
            self.symlink(rel, &target)
        } else if ft.is_dir() {
            self.dir(rel)?;
            let mut names: Vec<Vec<u8>> = fs::read_dir(&path)?
                .map(|d| d.map(|d| d.file_name().into_vec()))
                .collect::<io::Result<_>>()?;
            names.sort();
            for n in names {
                let mut child = rel.to_vec();
                child.push(b'/');
                child.extend_from_slice(&n);
                self.add_path(root, &child)?;
            }
            Ok(())
        } else if ft.is_file() {
            let data = fs::read(&path)?;
            self.file(rel, meta.permissions().mode() & 0o111 != 0, &data)
        } else {
            Err(bad(format!(
                "tar: {} is not a file, directory or symlink",
                path.display()
            )))
        }
    }

    /// The end-of-archive marker; returns the inner writer.
    pub fn finish(mut self) -> io::Result<W> {
        self.out.write_all(&[0u8; BLOCK * 2])?;
        Ok(self.out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_long_names() {
        let long: Vec<u8> = std::iter::repeat_n(b'a', 150)
            .chain(b"/b".iter().copied())
            .collect();
        let mut w = Writer::new(Vec::new(), 0);
        w.dir(b"top").ok();
        w.file(&long, true, b"x").ok();
        w.symlink(b"top/l", &[b'c'; 120]).ok();
        let bytes = w.finish().unwrap_or_default();
        let entries = read_all(&mut bytes.as_slice()).unwrap_or_default();
        assert_eq!(entries.len(), 3);
        assert_eq!(entries.get(1).map(|e| e.name.clone()), Some(long));
        assert_eq!(
            entries.get(2).map(|e| e.kind.clone()),
            Some(Kind::Symlink {
                target: vec![b'c'; 120]
            })
        );
    }

    fn small() -> Limits {
        Limits {
            compressed_bytes: 1 << 20,
            expanded_bytes: 64 << 10,
            metadata_bytes: 4 << 10,
            members: 8,
        }
    }

    fn tar_of(files: &[(&[u8], usize)]) -> Vec<u8> {
        let mut w = Writer::new(Vec::new(), 0);
        for (name, len) in files {
            w.file(name, false, &vec![b'z'; *len]).ok();
        }
        w.finish().unwrap_or_default()
    }

    fn gz(bytes: &[u8]) -> Vec<u8> {
        let mut e = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        e.write_all(bytes).ok();
        e.finish().unwrap_or_default()
    }

    fn refusal(r: io::Result<Vec<Entry>>) -> String {
        match r {
            Ok(v) => format!("accepted {} entries", v.len()),
            Err(e) => e.to_string(),
        }
    }

    #[test]
    fn within_limits_reads_everything() {
        let bytes = tar_of(&[(b"a", 100), (b"b", 30_000)]);
        let got = read_all_limited(&mut bytes.as_slice(), &small());
        assert_eq!(got.map(|v| v.len()).ok(), Some(2));
        let got = read_gz_limited(&mut gz(&bytes).as_slice(), &small());
        assert_eq!(got.map(|v| v.len()).ok(), Some(2));
        // The release limits read the same archives.
        assert_eq!(
            read_all(&mut bytes.as_slice()).map(|v| v.len()).ok(),
            Some(2)
        );
    }

    #[test]
    fn exactly_at_the_limits_is_accepted() {
        let bytes = tar_of(&[(b"a", 10)]);
        let total = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
        // The budget covers the stream up to the end marker (one header, one data block, one zero block).
        let at = Limits {
            expanded_bytes: 3 * BLOCK_U64,
            members: 1,
            ..small()
        };
        assert!(read_all_limited(&mut bytes.as_slice(), &at).is_ok());
        let z = gz(&bytes);
        let at = Limits {
            compressed_bytes: u64::try_from(z.len()).unwrap_or(u64::MAX),
            ..small()
        };
        assert!(read_gz_limited(&mut z.as_slice(), &at).is_ok(), "{total}");
    }

    #[test]
    fn refuses_oversized_compressed_input() {
        let z = gz(&tar_of(&[(b"a", 10)]));
        let under = Limits {
            compressed_bytes: u64::try_from(z.len() - 1).unwrap_or(0),
            ..small()
        };
        let got = refusal(read_gz_limited(&mut z.as_slice(), &under));
        assert!(got.contains("over the compressed size limit"), "{got}");
    }

    #[test]
    fn refuses_an_oversized_member_before_allocating_it() {
        // A header that claims 8 GiB of data, with nothing behind it: refused on the claim, not after an
        // 8 GiB allocation or a truncated read.
        let mut w = Writer::new(Vec::new(), 0);
        w.file(b"big", false, b"").ok();
        let mut bytes = w.finish().unwrap_or_default();
        if let Some(h) = bytes.get_mut(..BLOCK) {
            let mut hdr = [0u8; BLOCK];
            hdr.copy_from_slice(h);
            octal(hdr.get_mut(124..136).unwrap_or_default(), (1 << 33) - 1);
            put(&mut hdr, 148, b"        ");
            let sum: u64 = hdr.iter().map(|c| u64::from(*c)).sum();
            put(&mut hdr, 148, format!("{sum:06o}\0 ").as_bytes());
            h.copy_from_slice(&hdr);
        }
        let got = refusal(read_all_limited(&mut bytes.as_slice(), &small()));
        assert!(got.contains("over the expanded size limit"), "{got}");
        let got = refusal(read_all(&mut bytes.as_slice()));
        assert!(got.contains("over the expanded size limit"), "{got}");
    }

    #[test]
    fn refuses_oversized_expanded_total() {
        // Each member fits on its own; together they do not.
        let bytes = tar_of(&[(b"a", 30_000), (b"b", 30_000), (b"c", 30_000)]);
        let got = refusal(read_all_limited(&mut bytes.as_slice(), &small()));
        assert!(got.contains("over the expanded size limit"), "{got}");
        // A gzip bomb is cut off by the expanded budget too, however small it is compressed.
        let z = gz(&bytes);
        assert!(z.len() < 1024, "{}", z.len());
        let got = refusal(read_gz_limited(&mut z.as_slice(), &small()));
        assert!(got.contains("over the expanded size limit"), "{got}");
    }

    #[test]
    fn refuses_excessive_member_count() {
        let names: Vec<Vec<u8>> = (0..9).map(|i| format!("m{i}").into_bytes()).collect();
        let files: Vec<(&[u8], usize)> = names.iter().map(|n| (n.as_slice(), 0)).collect();
        let bytes = tar_of(&files);
        let got = refusal(read_all_limited(&mut bytes.as_slice(), &small()));
        assert!(got.contains("over the member count limit"), "{got}");
        let eight = tar_of(files.get(..8).unwrap_or_default());
        assert_eq!(
            read_all_limited(&mut eight.as_slice(), &small())
                .map(|v| v.len())
                .ok(),
            Some(8)
        );
    }

    #[test]
    fn refuses_oversized_metadata_records() {
        let long: Vec<u8> = std::iter::repeat_n(b'n', 5000).collect();
        let mut w = Writer::new(Vec::new(), 0);
        w.file(&long, false, b"x").ok();
        let bytes = w.finish().unwrap_or_default();
        let got = refusal(read_all_limited(&mut bytes.as_slice(), &small()));
        assert!(got.contains("record is over the size limit"), "{got}");
        assert!(read_all(&mut bytes.as_slice()).is_ok());
    }

    #[test]
    fn refuses_dotdot_and_absolute() {
        assert!(components(b"a/../b").is_err());
        assert!(components(b"/etc/x").is_err());
        assert_eq!(
            components(b"./a//b/").ok(),
            Some(vec![&b"a"[..], &b"b"[..]])
        );
    }
}
