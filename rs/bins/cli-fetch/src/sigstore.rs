//! The sigstore file beside a Codex release: which program was signed, and that OpenAI's own release workflow signed it.
//! Checked in this order, all with keys built in:
//! 1. the public log's stamp on its entry, which gives the time;
//! 2. the entry is about this very signature and certificate;
//! 3. the certificate comes from sigstore's authority and was valid at that time;
//! 4. it was given to this workflow, repository and version tag;
//! 5. its key signed the checksum in the entry.
//!
//! Not checked: the authority's own certificate log (the SCT inside the certificate).

use crate::pgp::hex;
use crate::Refused;
use base64::{engine::general_purpose::STANDARD, Engine as _};
use cli_runner_proto::look::Version;
use der::{asn1::AnyRef, Decode, Reader, SliceReader, Tag, TagNumber};
use p256::ecdsa::{signature::hazmat::PrehashVerifier, Signature, VerifyingKey};
use p256::pkcs8::DecodePublicKey;
use ring::digest::{digest, SHA256};
use rustls_pki_types::{pem::PemObject, CertificateDer, SubjectPublicKeyInfoDer, UnixTime};
use serde::Deserialize;
use std::time::Duration;
use webpki::{anchor_from_trusted_cert, EndEntityCert, KeyUsage};

const ROOT: &[u8] = include_bytes!("../keys/fulcio-root.pem");
const INTERMEDIATE: &[u8] = include_bytes!("../keys/fulcio-intermediate.pem");
const LOG: &[u8] = include_bytes!("../keys/rekor.pem");
/// 1.3.6.1.5.5.7.3.3, code signing.
const CODE_SIGNING: &[u8] = &[0x2b, 6, 1, 5, 5, 7, 3, 3];
/// 1.3.6.1.4.1.57264.1, sigstore's certificate fields; one more byte names the field.
const FIELDS: &[u8] = &[0x2b, 6, 1, 4, 1, 0x83, 0xbf, 0x30, 1];

const BAD: Refused = Refused("signature_unreadable");

/// Who must have signed.
pub struct Signer {
    /// `https://github.com/<owner>/<name>`.
    pub repository: &'static str,
    /// GitHub's number for it, which a new repository of the same name would not have.
    pub repository_id: &'static str,
    /// The workflow's path in it.
    pub workflow: &'static str,
    /// What stands before the version in a release's tag.
    pub tag: &'static str,
}

pub const CODEX: Signer = Signer {
    repository: "https://github.com/openai/codex",
    repository_id: "965415649",
    workflow: ".github/workflows/rust-release.yml",
    tag: "rust-v",
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Bundle {
    base64_signature: String,
    cert: String,
    rekor_bundle: Stamped,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Stamped {
    signed_entry_timestamp: String,
    payload: Payload,
}

#[derive(Deserialize)]
struct Payload {
    body: String,
    #[serde(rename = "integratedTime")]
    time: u64,
    #[serde(rename = "logIndex")]
    index: u64,
    #[serde(rename = "logID")]
    log: String,
}

/// The sha256 of the program this file signs, when `who` signed it for `version`.
pub fn verify(file: &[u8], who: &Signer, version: Version) -> Result<String, Refused> {
    let bundle: Bundle = serde_json::from_slice(file).map_err(|_| BAD)?;
    let time = stamp(&bundle.rekor_bundle)?;
    let sha256 = entry(&bundle)?;

    let pem = STANDARD.decode(&bundle.cert).map_err(|_| BAD)?;
    let der = CertificateDer::from_pem_slice(&pem).map_err(|_| BAD)?;
    let cert = EndEntityCert::try_from(&der).map_err(|_| BAD)?;
    trusted(&cert, time)?;

    let tag = format!("refs/tags/{}{version}", who.tag);
    let workflow = format!("{}/{}@{tag}", who.repository, who.workflow);
    let mut names = cert.valid_uri_names();
    let named = names.next() == Some(workflow.as_str()) && names.next().is_none();
    let is = |field: u8, want: &str| certificate_field(&der, field).as_deref() == Some(want);
    if !named
        || !is(8, "https://token.actions.githubusercontent.com")
        || !is(9, &workflow)
        || !is(12, who.repository)
        || !is(14, &tag)
        || !is(15, who.repository_id)
    {
        return Err(Refused("signed_by_another_workflow"));
    }

    let spki = cert.subject_public_key_info();
    let key = VerifyingKey::from_public_key_der(&spki).map_err(|_| BAD)?;
    signed(&key, &sha256, &bundle.base64_signature).ok_or(Refused("signature_wrong"))?;
    Ok(hex(&sha256))
}

/// Whether sigstore's authority gave out this certificate, for signing code, and it was valid at `time` (seconds).
fn trusted(cert: &EndEntityCert<'_>, time: u64) -> Result<(), Refused> {
    let built_in = |_| Refused("built_in_key_unreadable");
    let root = CertificateDer::from_pem_slice(ROOT).map_err(built_in)?;
    let anchors =
        [anchor_from_trusted_cert(&root).map_err(|_| Refused("built_in_key_unreadable"))?];
    let between = [CertificateDer::from_pem_slice(INTERMEDIATE).map_err(built_in)?];
    cert.verify_for_usage(
        &[webpki::ring::ECDSA_P384_SHA384],
        &anchors,
        &between,
        UnixTime::since_unix_epoch(Duration::from_secs(time)),
        KeyUsage::required(CODE_SIGNING),
        None,
        None,
    )
    .map_err(|_| Refused("certificate_not_trusted"))
    .map(|_| ())
}

/// Checks the log's stamp and gives the time in it, in seconds.
fn stamp(s: &Stamped) -> Result<u64, Refused> {
    let log = SubjectPublicKeyInfoDer::from_pem_slice(LOG)
        .map_err(|_| Refused("built_in_key_unreadable"))?;
    if hex(digest(&SHA256, &log).as_ref()) != s.payload.log {
        return Err(Refused("another_log"));
    }
    let key =
        VerifyingKey::from_public_key_der(&log).map_err(|_| Refused("built_in_key_unreadable"))?;
    // The log signs these four fields as JSON in this order, without spaces.
    let text = |t: &str| serde_json::Value::from(t).to_string();
    let message = format!(
        r#"{{"body":{},"integratedTime":{},"logID":{},"logIndex":{}}}"#,
        text(&s.payload.body),
        s.payload.time,
        text(&s.payload.log),
        s.payload.index
    );
    let hash = digest(&SHA256, message.as_bytes());
    signed(&key, hash.as_ref(), &s.signed_entry_timestamp).ok_or(Refused("log_stamp_wrong"))?;
    Ok(s.payload.time)
}

/// The checksum in the log's entry, once the entry is about this file's own signature and certificate.
fn entry(b: &Bundle) -> Result<Vec<u8>, Refused> {
    let body = STANDARD
        .decode(&b.rekor_bundle.payload.body)
        .map_err(|_| BAD)?;
    let v: serde_json::Value = serde_json::from_slice(&body).map_err(|_| BAD)?;
    let at = |path: &str| v.pointer(path).and_then(serde_json::Value::as_str);
    if at("/kind") != Some("hashedrekord") || at("/spec/data/hash/algorithm") != Some("sha256") {
        return Err(BAD);
    }
    if at("/spec/signature/content") != Some(b.base64_signature.as_str())
        || at("/spec/signature/publicKey/content") != Some(b.cert.as_str())
    {
        return Err(Refused("log_entry_of_another_file"));
    }
    let sha256 = at("/spec/data/hash/value").ok_or(BAD)?;
    from_hex(sha256).filter(|h| h.len() == 32).ok_or(BAD)
}

fn from_hex(text: &str) -> Option<Vec<u8>> {
    let digit = |b: &u8| {
        char::from(*b)
            .to_digit(16)
            .and_then(|d| u8::try_from(d).ok())
    };
    text.as_bytes()
        .chunks(2)
        .map(|two| match two {
            [a, b] => Some((digit(a)? << 4) | digit(b)?),
            _ => None,
        })
        .collect()
}

fn signed(key: &VerifyingKey, hash: &[u8], base64: &str) -> Option<()> {
    let sig = Signature::from_der(&STANDARD.decode(base64).ok()?).ok()?;
    key.verify_prehash(hash, &sig).ok()
}

/// One of sigstore's fields in a certificate (from number 8 on they hold a DER string).
fn certificate_field(cert: &[u8], field: u8) -> Option<String> {
    let extensions = Tag::ContextSpecific {
        constructed: true,
        number: TagNumber::N3,
    };
    let whole = AnyRef::from_der(cert).ok()?;
    let inner = children(whole.value())?.into_iter().next()?;
    let list = children(inner.value())?
        .into_iter()
        .find(|a| der::Tagged::tag(a) == extensions)?;
    let list = children(list.value())?.into_iter().next()?;
    let mut found = children(list.value())?.into_iter().filter_map(|e| {
        let parts = children(e.value())?;
        let (id, value) = (parts.first()?.value(), parts.last()?.value());
        (id.strip_prefix(FIELDS)? == [field]).then_some(value)
    });
    let value = found.next()?;
    // A field that is there twice says nothing.
    if found.next().is_some() {
        return None;
    }
    let text = AnyRef::from_der(value).ok()?;
    String::from_utf8(text.value().to_vec()).ok()
}

fn children(value: &[u8]) -> Option<Vec<AnyRef<'_>>> {
    let mut r = SliceReader::new(value).ok()?;
    let mut out = Vec::new();
    while !r.is_finished() {
        out.push(r.decode().ok()?);
    }
    Some(out)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;
    use serde_json::Value;

    const FILE: &[u8] = include_bytes!("../tests/fixtures/codex-0.180.0.sigstore");
    const PROGRAM: &str = "046cfe6da4cb02263537141873d63f8a7b457062aabc4a47d99a08c37ccec51b";

    fn v() -> Version {
        Version::parse("0.180.0").unwrap()
    }

    #[test]
    fn the_real_file_names_the_program_it_signs() {
        assert_eq!(verify(FILE, &CODEX, v()).as_deref(), Ok(PROGRAM));
    }

    #[test]
    fn another_workflow_or_repository_is_refused() {
        let no = Err(Refused("signed_by_another_workflow"));
        let other = Version::parse("0.180.1").unwrap();
        assert_eq!(verify(FILE, &CODEX, other), no, "another version's tag");
        for who in [
            Signer {
                workflow: ".github/workflows/ci.yml",
                ..CODEX
            },
            Signer {
                repository: "https://github.com/someone/codex",
                ..CODEX
            },
            Signer {
                repository_id: "965415648",
                ..CODEX
            },
            Signer {
                tag: "rust-",
                ..CODEX
            },
        ] {
            assert_eq!(verify(FILE, &who, v()), no);
        }
    }

    #[test]
    fn a_changed_file_is_refused_at_every_link() {
        let real: Value = serde_json::from_slice(FILE).unwrap();
        let with = |change: &dyn Fn(&mut Value)| {
            let mut f = real.clone();
            change(&mut f);
            verify(f.to_string().as_bytes(), &CODEX, v()).unwrap_err().0
        };
        let payload = |f: &mut Value, key: &str, to: Value| f["rekorBundle"]["Payload"][key] = to;
        // A valid signature over something else: the log's own.
        let stamp = real["rekorBundle"]["SignedEntryTimestamp"].clone();
        assert_eq!(
            with(&|f| f["base64Signature"] = stamp.clone()),
            "log_entry_of_another_file"
        );
        assert_eq!(
            with(&|f| f["cert"] = STANDARD.encode(INTERMEDIATE).into()),
            "log_entry_of_another_file"
        );
        assert_eq!(
            with(&|f| payload(f, "integratedTime", 1_797_988_397.into())),
            "log_stamp_wrong"
        );
        assert_eq!(with(&|f| payload(f, "logID", "00".into())), "another_log");
        // Another checksum in the entry: the log never stamped that.
        let body = STANDARD
            .decode(real["rekorBundle"]["Payload"]["body"].as_str().unwrap())
            .unwrap();
        let body = String::from_utf8(body).unwrap().replace("046cfe", "046cff");
        assert_eq!(
            with(&|f| payload(f, "body", STANDARD.encode(&body).into())),
            "log_stamp_wrong"
        );
    }

    #[test]
    fn the_certificate_counts_only_for_its_own_minutes() {
        let b: Bundle = serde_json::from_slice(FILE).unwrap();
        let der = CertificateDer::from_pem_slice(&STANDARD.decode(&b.cert).unwrap()).unwrap();
        let cert = EndEntityCert::try_from(&der).unwrap();
        let at = b.rekor_bundle.payload.time;
        assert_eq!(trusted(&cert, at), Ok(()));
        for wrong in [at - 3600, at + 3600] {
            assert_eq!(
                trusted(&cert, wrong),
                Err(Refused("certificate_not_trusted"))
            );
        }
        // One of the right shape and time whose signature is not the authority's.
        let mut forged = der.to_vec();
        *forged.last_mut().unwrap() ^= 1;
        let forged = CertificateDer::from(forged);
        let cert = EndEntityCert::try_from(&forged).unwrap();
        assert_eq!(trusted(&cert, at), Err(Refused("certificate_not_trusted")));
    }

    /// The links the log's stamp hides in the test above, one by one.
    #[test]
    fn the_key_in_the_certificate_must_have_signed_the_checksum() {
        let b: Bundle = serde_json::from_slice(FILE).unwrap();
        let pem = STANDARD.decode(&b.cert).unwrap();
        let der = CertificateDer::from_pem_slice(&pem).unwrap();
        let spki = EndEntityCert::try_from(&der)
            .unwrap()
            .subject_public_key_info();
        let key = VerifyingKey::from_public_key_der(&spki).unwrap();
        let mut hash = from_hex(PROGRAM).unwrap();
        assert!(signed(&key, &hash, &b.base64_signature).is_some());
        hash[0] ^= 1;
        assert!(signed(&key, &hash, &b.base64_signature).is_none());
        assert_eq!(certificate_field(&der, 15).as_deref(), Some("965415649"));
        assert_eq!(certificate_field(&der, 99), None);
    }
}
