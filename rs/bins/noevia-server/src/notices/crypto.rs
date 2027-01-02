//! VAPID (RFC 8292, ES256) and Web Push message encryption (RFC 8291 / RFC 8188, `aes128gcm`).
//!
//! Uses only crates already present in `rs/Cargo.lock`: `p256`, `aes-gcm`, `hmac`, `sha2`,
//! `base64`, `rand_core`, and `zeroize`.

use aes_gcm::aead::{AeadInPlace, KeyInit};
use aes_gcm::{Aes128Gcm, Nonce};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use hmac::{Hmac, Mac};
use p256::ecdh::diffie_hellman;
use p256::ecdsa::signature::Signer;
use p256::ecdsa::{Signature, SigningKey};
use p256::elliptic_curve::sec1::ToEncodedPoint;
use p256::{PublicKey, SecretKey};
use rand_core::{OsRng, RngCore};
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::path::Path;
use zeroize::Zeroizing;

/// Size of the raw P-256 private scalar stored in the key file.
pub const SECRET_KEY_BYTES: usize = 32;
/// Uncompressed SEC1 P-256 public key length (`0x04 || X || Y`).
pub const PUBLIC_KEY_BYTES: usize = 65;
/// RFC 8291 auth secret length.
pub const AUTH_BYTES: usize = 16;
/// RFC 8188 salt length.
pub const SALT_BYTES: usize = 16;
/// RFC 8188 content coding record size (`rs`).
pub const RECORD_SIZE: u32 = 4096;
/// Fixed padded plaintext+delimiter length for every notice sent by this server, so ciphertext
/// length never reveals which notice kind was sent.
pub const PADDED_PLAINTEXT_BYTES: usize = 256;
/// Total wire length of every encrypted notice body:
/// `16 (salt) + 4 (rs) + 1 (idlen) + 65 (as_pub) + 256 (padded) + 16 (tag) = 358`.
pub const ENCRYPTED_BODY_BYTES: usize =
    SALT_BYTES + 4 + 1 + PUBLIC_KEY_BYTES + PADDED_PLAINTEXT_BYTES + 16;

type HmacSha256 = Hmac<Sha256>;

/// A P-256 VAPID key pair. The private half is zeroized on drop and has no `Debug` or `Serialize`.
pub struct VapidKey {
    secret: SecretKey,
    public_uncompressed: [u8; PUBLIC_KEY_BYTES],
    public_b64: String,
    fingerprint: String,
}

impl std::fmt::Debug for VapidKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("notices::VapidKey(..)")
    }
}

impl Clone for VapidKey {
    fn clone(&self) -> Self {
        VapidKey {
            secret: self.secret.clone(),
            public_uncompressed: self.public_uncompressed,
            public_b64: self.public_b64.clone(),
            fingerprint: self.fingerprint.clone(),
        }
    }
}

impl VapidKey {
    /// Generate a fresh random P-256 VAPID key pair.
    pub fn generate() -> Self {
        let mut raw = Zeroizing::new([0u8; SECRET_KEY_BYTES]);
        loop {
            OsRng.fill_bytes(raw.as_mut());
            if let Ok(secret) = SecretKey::from_slice(raw.as_slice()) {
                return Self::from_secret(secret);
            }
        }
    }

    pub fn from_secret(secret: SecretKey) -> Self {
        let public = secret.public_key();
        let encoded = public.to_encoded_point(false);
        let mut public_uncompressed = [0u8; PUBLIC_KEY_BYTES];
        public_uncompressed.copy_from_slice(encoded.as_bytes());
        let public_b64 = URL_SAFE_NO_PAD.encode(public_uncompressed);
        let digest = Sha256::digest(public_uncompressed);
        let fingerprint = digest.iter().map(|b| format!("{b:02x}")).collect();
        VapidKey {
            secret,
            public_uncompressed,
            public_b64,
            fingerprint,
        }
    }

    /// Load an existing raw 32-byte VAPID private key from a plain, non-symlink, single-link file
    /// that is not readable or writable by group or others (`mode & 0o077 == 0`), matching
    /// `server_auth::secrets::read_existing_key`.
    pub fn load_from_file(path: &Path) -> Result<Self, &'static str> {
        use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
        if !path.is_absolute() {
            return Err("key file path must be absolute");
        }
        let flags = rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK;
        let mut file = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(flags.bits() as i32)
            .open(path)
            .map_err(|_| "cannot open VAPID key file")?;
        let before = file.metadata().map_err(|_| "cannot stat VAPID key file")?;
        let want = SECRET_KEY_BYTES as u64;
        if !before.is_file() || before.nlink() != 1 || before.permissions().mode() & 0o077 != 0 {
            return Err("VAPID key file must be a plain file with one link and mode 0600 or 0400");
        }
        if before.len() != want {
            return Err("VAPID key file must contain exactly 32 raw bytes");
        }
        let mut buf = Zeroizing::new(Vec::with_capacity(SECRET_KEY_BYTES + 1));
        std::io::Read::by_ref(&mut file)
            .take(want + 1)
            .read_to_end(&mut buf)
            .map_err(|_| "cannot read VAPID key file")?;
        let after = file.metadata().map_err(|_| "cannot stat VAPID key file")?;
        if buf.len() != SECRET_KEY_BYTES {
            return Err("VAPID key file must contain exactly 32 raw bytes");
        }
        if before.dev() != after.dev()
            || before.ino() != after.ino()
            || after.nlink() != 1
            || after.len() != want
            || before.mtime() != after.mtime()
            || before.mtime_nsec() != after.mtime_nsec()
            || before.ctime() != after.ctime()
            || before.ctime_nsec() != after.ctime_nsec()
        {
            return Err("VAPID key file changed while being read");
        }
        let secret =
            SecretKey::from_slice(buf.as_slice()).map_err(|_| "invalid P-256 VAPID key")?;
        Ok(Self::from_secret(secret))
    }

    /// Raw uncompressed 65-byte public key.
    pub fn public_key_bytes(&self) -> &[u8; PUBLIC_KEY_BYTES] {
        &self.public_uncompressed
    }

    /// Unpadded base64url uncompressed public key (sent to browsers as `applicationServerKey`).
    pub fn public_key_b64(&self) -> &str {
        &self.public_b64
    }

    /// Hex SHA-256 fingerprint of the public key. Changing the key pair changes this value and
    /// clears every stored subscription.
    pub fn fingerprint(&self) -> &str {
        &self.fingerprint
    }

    /// Build an RFC 8292 `Authorization` header value: `vapid t=<jwt>, k=<public_key>`.
    pub fn authorization_header(&self, audience: &str, subject: &str, now_unix: u64) -> String {
        let exp = now_unix.saturating_add(12 * 3600);
        let jwt = self.sign_vapid_jwt(audience, subject, exp);
        format!("vapid t={jwt}, k={}", self.public_b64)
    }

    /// Sign an RFC 8292 ES256 JWT (`typ: JWT`, `alg: ES256`) using IEEE P1363 raw `r || s`.
    pub fn sign_vapid_jwt(&self, audience: &str, subject: &str, exp_unix: u64) -> String {
        let header = URL_SAFE_NO_PAD.encode(br#"{"typ":"JWT","alg":"ES256"}"#);
        let claims_json = serde_json::json!({
            "aud": audience,
            "exp": exp_unix,
            "sub": subject,
        })
        .to_string();
        let claims = URL_SAFE_NO_PAD.encode(claims_json.as_bytes());
        let signing_input = format!("{header}.{claims}");
        let signing_key = SigningKey::from(&self.secret);
        let sig: Signature = signing_key.sign(signing_input.as_bytes());
        let sig_b64 = URL_SAFE_NO_PAD.encode(sig.to_bytes());
        format!("{signing_input}.{sig_b64}")
    }
}

/// Result of [`ensure_key_file`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ensured {
    Created,
    Existed,
}

/// Create `path` atomically with mode `0600` holding a new random 32-byte P-256 scalar if it does
/// not already exist, inspired by `server_auth::secrets::ensure_key` but publishing via
/// `renameat2(RENAME_NOREPLACE)` instead of `linkat` + `unlinkat` so the target inode never
/// transiently has `st_nlink == 2` while concurrent callers run `load_from_file`: write and sync
/// to a `0600` `O_CREAT|O_EXCL|O_NOFOLLOW` temp file beside it, publish atomically with
/// `RenameFlags::NOREPLACE`, unlink the temp file if it was not published, and `fsync` the parent
/// directory.
///
/// Two concurrent callers both finish with `Ok` and the same winning key. An existing symlink,
/// hard-linked file, loose-mode file, or empty/partial/invalid file is refused with a plain error
/// and NEVER replaced silently. Never prints private key material.
pub fn ensure_key_file(path: &Path) -> Result<Ensured, &'static str> {
    use rustix::fs::{open, openat, renameat_with, unlinkat, AtFlags, Mode, OFlags, RenameFlags};
    if !path.is_absolute() {
        return Err("key file path must be absolute");
    }
    let parent = path
        .parent()
        .ok_or("key file path has no parent directory")?;
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|n| !n.is_empty())
        .ok_or("key file name must be valid UTF-8")?;
    let check_existing = || match std::fs::symlink_metadata(path) {
        Ok(meta) if !meta.is_file() => Err("VAPID key path exists and is not a plain file"),
        Ok(_) => {
            VapidKey::load_from_file(path)?;
            Ok(Ensured::Existed)
        }
        Err(_) => Err("cannot stat VAPID key file"),
    };
    match std::fs::symlink_metadata(path) {
        Ok(_) => return check_existing(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => return Err("cannot stat VAPID key file"),
    }
    let key = VapidKey::generate();
    let raw: Zeroizing<[u8; SECRET_KEY_BYTES]> = Zeroizing::new(key.secret.to_bytes().into());
    let dir = open(
        parent,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map_err(|_| "cannot open VAPID key directory")?;
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let mut rand_tail = [0u8; 4];
    OsRng.fill_bytes(&mut rand_tail);
    let rand_hex: String = rand_tail.iter().map(|b| format!("{b:02x}")).collect();
    let tmp = format!("{file_name}.{}.{nanos}.{rand_hex}.tmp", std::process::id());
    let fd = openat(
        &dir,
        tmp.as_str(),
        OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::from_raw_mode(0o600),
    )
    .map_err(|_| "cannot create temporary VAPID key file")?;
    let mut out = std::fs::File::from(fd);
    let written = out
        .write_all(raw.as_slice())
        .and_then(|()| out.sync_all())
        .map_err(|_| "cannot write VAPID key file");
    let published = written.and_then(|()| {
        match renameat_with(
            &dir,
            tmp.as_str(),
            &dir,
            file_name,
            RenameFlags::NOREPLACE,
        ) {
            Ok(()) => Ok(Ensured::Created),
            // Another process published a key first: validate and keep theirs.
            Err(rustix::io::Errno::EXIST) => check_existing(),
            Err(_) => Err("cannot publish VAPID key file"),
        }
    });
    if published == Ok(Ensured::Created) {
        rustix::fs::fsync(&dir).map_err(|_| "cannot sync VAPID key directory")?;
    } else {
        let _ = unlinkat(&dir, tmp.as_str(), AtFlags::empty());
    }
    published
}

/// Decode and validate a browser's `p256dh` value (65-byte uncompressed P-256 public key).
pub fn decode_p256dh(b64: &str) -> Result<[u8; PUBLIC_KEY_BYTES], &'static str> {
    let trimmed = b64.trim_end_matches('=');
    let bytes = URL_SAFE_NO_PAD
        .decode(trimmed)
        .map_err(|_| "invalid p256dh encoding")?;
    let arr: [u8; PUBLIC_KEY_BYTES] = bytes
        .try_into()
        .map_err(|_| "p256dh must be 65 bytes uncompressed")?;
    if arr.first() != Some(&0x04) {
        return Err("p256dh must be uncompressed");
    }
    PublicKey::from_sec1_bytes(&arr).map_err(|_| "p256dh is not a valid P-256 point")?;
    Ok(arr)
}

/// Decode and validate a browser's `auth` value (16 random bytes).
pub fn decode_auth(b64: &str) -> Result<[u8; AUTH_BYTES], &'static str> {
    let trimmed = b64.trim_end_matches('=');
    let bytes = URL_SAFE_NO_PAD
        .decode(trimmed)
        .map_err(|_| "invalid auth encoding")?;
    bytes.try_into().map_err(|_| "auth must be 16 bytes")
}

/// Validate a VAPID JWT `sub` claim (RFC 8292: `mailto:` or `https:` URL).
pub fn valid_subject(subject: &str) -> bool {
    if subject.is_empty() || subject.len() > 256 || subject.bytes().any(|b| b.is_ascii_control()) {
        return false;
    }
    if let Some(mail) = subject.strip_prefix("mailto:") {
        return !mail.is_empty() && mail.contains('@') && !mail.contains(char::is_whitespace);
    }
    url::Url::parse(subject)
        .ok()
        .is_some_and(|u| u.scheme() == "https" && u.host().is_some())
}

/// HKDF-Extract using HMAC-SHA-256 (RFC 5869 Section 2.2).
fn hkdf_extract(salt: &[u8], ikm: &[u8]) -> Result<[u8; 32], &'static str> {
    let mut mac = <HmacSha256 as Mac>::new_from_slice(salt).map_err(|_| "hkdf extract failed")?;
    mac.update(ikm);
    let out = mac.finalize().into_bytes();
    let mut prk = [0u8; 32];
    prk.copy_from_slice(&out);
    Ok(prk)
}

/// HKDF-Expand using HMAC-SHA-256 (RFC 5869 Section 2.3), for outputs up to 32 bytes.
fn hkdf_expand_le32(prk: &[u8; 32], info: &[u8], len: usize) -> Result<Vec<u8>, &'static str> {
    if len > 32 {
        return Err("hkdf expand length too large");
    }
    let mut mac = <HmacSha256 as Mac>::new_from_slice(prk).map_err(|_| "hkdf expand failed")?;
    mac.update(info);
    mac.update(&[0x01]);
    let out = mac.finalize().into_bytes();
    out.get(..len)
        .map(<[u8]>::to_vec)
        .ok_or("hkdf expand failed")
}

/// Derive the RFC 8291 / RFC 8188 content encryption key (16 bytes) and nonce (12 bytes).
fn derive_cek_and_nonce(
    ecdh_secret: &[u8],
    ua_public: &[u8; PUBLIC_KEY_BYTES],
    as_public: &[u8; PUBLIC_KEY_BYTES],
    auth_secret: &[u8; AUTH_BYTES],
    salt: &[u8; SALT_BYTES],
) -> Result<(Zeroizing<[u8; 16]>, [u8; 12]), &'static str> {
    // RFC 8291 Section 3.4:
    // PRK_key = HMAC-SHA-256(auth_secret, ecdh_secret)
    // key_info = "WebPush: info\0" || ua_public || as_public
    // IKM = HKDF-Expand(PRK_key, key_info, 32)
    let prk_key = Zeroizing::new(hkdf_extract(auth_secret, ecdh_secret)?);
    let mut key_info = Vec::with_capacity(14 + PUBLIC_KEY_BYTES * 2);
    key_info.extend_from_slice(b"WebPush: info\0");
    key_info.extend_from_slice(ua_public);
    key_info.extend_from_slice(as_public);
    let ikm = Zeroizing::new(hkdf_expand_le32(&prk_key, &key_info, 32)?);

    // RFC 8188 Section 2.2 / 2.3:
    // PRK = HMAC-SHA-256(salt, IKM)
    // CEK = HKDF-Expand(PRK, "Content-Encoding: aes128gcm\0", 16)
    // NONCE = HKDF-Expand(PRK, "Content-Encoding: nonce\0", 12)
    let prk = Zeroizing::new(hkdf_extract(salt, &ikm)?);
    let cek_vec = Zeroizing::new(hkdf_expand_le32(
        &prk,
        b"Content-Encoding: aes128gcm\0",
        16,
    )?);
    let nonce_vec = hkdf_expand_le32(&prk, b"Content-Encoding: nonce\0", 12)?;
    let mut cek = Zeroizing::new([0u8; 16]);
    cek.copy_from_slice(&cek_vec);
    let mut nonce = [0u8; 12];
    nonce.copy_from_slice(&nonce_vec);
    Ok((cek, nonce))
}

/// Encrypt `plaintext` with RFC 8291 / RFC 8188 `aes128gcm`, padded to [`PADDED_PLAINTEXT_BYTES`]
/// so every notice produced by this server has the exact same wire length ([`ENCRYPTED_BODY_BYTES`]).
pub fn encrypt_aes128gcm(
    ua_public: &[u8; PUBLIC_KEY_BYTES],
    auth_secret: &[u8; AUTH_BYTES],
    plaintext: &[u8],
) -> Result<Vec<u8>, &'static str> {
    let mut salt = [0u8; SALT_BYTES];
    OsRng.fill_bytes(&mut salt);
    let as_key = VapidKey::generate();
    encrypt_aes128gcm_with(
        &as_key.secret,
        ua_public,
        auth_secret,
        &salt,
        plaintext,
        PADDED_PLAINTEXT_BYTES,
    )
}

/// Deterministic encryption core used by [`encrypt_aes128gcm`] and the RFC 8291 Appendix A test.
/// `padded_len` is the total length of `plaintext || 0x02 || 0x00*` before encryption.
pub fn encrypt_aes128gcm_with(
    as_secret: &SecretKey,
    ua_public: &[u8; PUBLIC_KEY_BYTES],
    auth_secret: &[u8; AUTH_BYTES],
    salt: &[u8; SALT_BYTES],
    plaintext: &[u8],
    padded_len: usize,
) -> Result<Vec<u8>, &'static str> {
    if plaintext.len() + 1 > padded_len {
        return Err("plaintext exceeds padded record size");
    }
    if padded_len + 16 > RECORD_SIZE as usize {
        return Err("padded record exceeds RFC 8188 record size");
    }
    let ua_pk = PublicKey::from_sec1_bytes(ua_public).map_err(|_| "invalid ua public key")?;
    let as_encoded = as_secret.public_key().to_encoded_point(false);
    let mut as_public = [0u8; PUBLIC_KEY_BYTES];
    as_public.copy_from_slice(as_encoded.as_bytes());
    let shared = diffie_hellman(as_secret.to_nonzero_scalar(), ua_pk.as_affine());
    let (cek, nonce_bytes) = derive_cek_and_nonce(
        shared.raw_secret_bytes().as_slice(),
        ua_public,
        &as_public,
        auth_secret,
        salt,
    )?;
    // RFC 8188 single final record: plaintext || 0x02 || zero padding to fixed padded_len.
    let mut padded = Zeroizing::new(vec![0u8; padded_len]);
    padded
        .get_mut(..plaintext.len())
        .ok_or("plaintext too long")?
        .copy_from_slice(plaintext);
    *padded
        .get_mut(plaintext.len())
        .ok_or("plaintext too long")? = 0x02;

    let cipher =
        <Aes128Gcm as KeyInit>::new_from_slice(cek.as_slice()).map_err(|_| "cipher init failed")?;
    let nonce = Nonce::from_slice(&nonce_bytes);
    let tag = cipher
        .encrypt_in_place_detached(nonce, &[], padded.as_mut())
        .map_err(|_| "encryption failed")?;

    let mut out = Vec::with_capacity(SALT_BYTES + 4 + 1 + PUBLIC_KEY_BYTES + padded.len() + 16);
    out.extend_from_slice(salt);
    out.extend_from_slice(&RECORD_SIZE.to_be_bytes());
    out.push(PUBLIC_KEY_BYTES as u8);
    out.extend_from_slice(&as_public);
    out.extend_from_slice(padded.as_slice());
    out.extend_from_slice(tag.as_slice());
    Ok(out)
}

/// Decrypt an RFC 8291 / RFC 8188 `aes128gcm` message (used by tests to verify round-trip output).
#[cfg(test)]
pub fn decrypt_aes128gcm(
    ua_secret: &SecretKey,
    ua_public: &[u8; PUBLIC_KEY_BYTES],
    auth_secret: &[u8; AUTH_BYTES],
    body: &[u8],
) -> Result<Vec<u8>, &'static str> {
    if body.len() < SALT_BYTES + 4 + 1 + PUBLIC_KEY_BYTES + 17 {
        return Err("body too short");
    }
    let mut salt = [0u8; SALT_BYTES];
    salt.copy_from_slice(body.get(..SALT_BYTES).ok_or("body too short")?);
    let idlen = usize::from(*body.get(20).ok_or("bad header")?);
    if idlen != PUBLIC_KEY_BYTES || body.len() < 21 + idlen + 17 {
        return Err("bad header");
    }
    let mut as_public = [0u8; PUBLIC_KEY_BYTES];
    as_public.copy_from_slice(body.get(21..21 + PUBLIC_KEY_BYTES).ok_or("bad header")?);
    let ciphertext = body.get(21 + PUBLIC_KEY_BYTES..).ok_or("bad header")?;

    let as_pk = PublicKey::from_sec1_bytes(&as_public).map_err(|_| "invalid as public key")?;
    let shared = diffie_hellman(ua_secret.to_nonzero_scalar(), as_pk.as_affine());
    let (cek, nonce_bytes) = derive_cek_and_nonce(
        shared.raw_secret_bytes().as_slice(),
        ua_public,
        &as_public,
        auth_secret,
        &salt,
    )?;
    let cipher =
        <Aes128Gcm as KeyInit>::new_from_slice(cek.as_slice()).map_err(|_| "cipher init failed")?;
    let nonce = Nonce::from_slice(&nonce_bytes);
    let (ct, tag_bytes) = ciphertext.split_at(ciphertext.len() - 16);
    let mut padded = ct.to_vec();
    let tag = aes_gcm::Tag::from_slice(tag_bytes);
    cipher
        .decrypt_in_place_detached(nonce, &[], &mut padded, tag)
        .map_err(|_| "decryption failed")?;
    while padded.last() == Some(&0) {
        padded.pop();
    }
    if padded.pop() != Some(0x02) {
        return Err("bad padding delimiter");
    }
    Ok(padded)
}
