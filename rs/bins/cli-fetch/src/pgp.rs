//! Just enough OpenPGP (RFC 4880) for one question: did Claude Code's release key sign exactly these bytes? One kind of
//! signature is known, the one Anthropic makes: version 4, over a binary file, RSA with SHA-512. Anything else is
//! refused, so a new format stops the look instead of passing unread.

use crate::Refused;
use base64::{engine::general_purpose::STANDARD, Engine as _};
use ring::{digest, signature};

const KEY: &str = include_str!("../keys/claude-code.asc");
/// The fingerprint in Anthropic's install documentation.
const FINGERPRINT: &str = "31ddde24ddfab679f42d7bd2baa929ff1a7ecace";

const BAD: Refused = Refused("signature_unreadable");

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// `Ok` only when `armored` is one detached signature of the built-in key over `data`.
pub fn verify(data: &[u8], armored: &[u8]) -> Result<(), Refused> {
    let key = Key::built_in()?;
    let packet = dearmor(armored, "SIGNATURE").ok_or(BAD)?;
    let (tag, body, rest) = first_packet(&packet).ok_or(BAD)?;
    if tag != 2 || !rest.is_empty() {
        return Err(BAD);
    }
    let mut r = body;
    // Version 4, a binary document, RSA, SHA-512.
    if !matches!(take(&mut r, 4), Some([4, 0, 1, 10])) {
        return Err(Refused("signature_of_another_kind"));
    }
    let hashed_len = number(&mut r).ok_or(BAD)?;
    let hashed = take(&mut r, hashed_len).ok_or(BAD)?;
    if !signer_is(hashed, &key.fingerprint).ok_or(BAD)? {
        return Err(Refused("signed_by_another_key"));
    }
    let unhashed = number(&mut r).ok_or(BAD)?;
    take(&mut r, unhashed).ok_or(BAD)?;
    take(&mut r, 2).ok_or(BAD)?;
    let made = integer(&mut r).ok_or(BAD)?;
    let signed_part = body.get(..6 + hashed_len).ok_or(BAD)?;
    if !r.is_empty() || made.len() > key.n.len() {
        return Err(BAD);
    }
    let mut sig = vec![0; key.n.len() - made.len()];
    sig.extend_from_slice(made);
    let mut message = Vec::with_capacity(data.len() + signed_part.len() + 6);
    message.extend_from_slice(data);
    message.extend_from_slice(signed_part);
    message.extend_from_slice(&[4, 0xff]);
    message.extend_from_slice(
        &u32::try_from(signed_part.len())
            .map_err(|_| BAD)?
            .to_be_bytes(),
    );
    signature::RsaPublicKeyComponents {
        n: &key.n,
        e: &key.e,
    }
    .verify(&signature::RSA_PKCS1_2048_8192_SHA512, &message, &sig)
    .map_err(|_| Refused("signature_wrong"))
}

struct Key {
    n: Vec<u8>,
    e: Vec<u8>,
    fingerprint: Vec<u8>,
}

impl Key {
    fn built_in() -> Result<Key, Refused> {
        Key::read().ok_or(Refused("built_in_key_unreadable"))
    }

    fn read() -> Option<Key> {
        let packets = dearmor(KEY.as_bytes(), "PUBLIC KEY BLOCK")?;
        let (tag, body, _) = first_packet(&packets)?;
        let mut whole = vec![0x99];
        whole.extend_from_slice(&u16::try_from(body.len()).ok()?.to_be_bytes());
        whole.extend_from_slice(body);
        let print = digest::digest(&digest::SHA1_FOR_LEGACY_USE_ONLY, &whole);
        let mut r = body;
        let version = take(&mut r, 1)?;
        take(&mut r, 4)?;
        let rsa = take(&mut r, 1)?;
        let (n, e) = (integer(&mut r)?.to_vec(), integer(&mut r)?.to_vec());
        let ok = tag == 6
            && version == [4]
            && rsa == [1]
            && r.is_empty()
            && hex(print.as_ref()) == FINGERPRINT;
        ok.then(|| Key {
            n,
            e,
            fingerprint: print.as_ref().to_vec(),
        })
    }
}

/// Whether the signed subpackets name our key. `None`: unreadable, or one we must understand and don't (an end date
/// counts as that).
fn signer_is(mut hashed: &[u8], fingerprint: &[u8]) -> Option<bool> {
    let mut named = false;
    while !hashed.is_empty() {
        let len = length(&mut hashed)?;
        let (kind, value) = take(&mut hashed, len)?.split_first()?;
        match kind & 0x7f {
            33 => {
                let (version, who) = value.split_first()?;
                if *version != 4 || who != fingerprint {
                    return Some(false);
                }
                named = true;
            }
            2 | 16 => {}
            3 => return None,
            _ if kind & 0x80 != 0 => return None,
            _ => {}
        }
    }
    Some(named)
}

/// The bytes inside one ASCII armour of this kind, without header lines and with nothing around it.
fn dearmor(text: &[u8], kind: &str) -> Option<Vec<u8>> {
    let text = std::str::from_utf8(text).ok()?;
    let inner = text
        .trim_end()
        .strip_prefix(&format!("-----BEGIN PGP {kind}-----\n\n"))?
        .strip_suffix(&format!("\n-----END PGP {kind}-----"))?;
    // The last line may be a CRC, `=xxxx`. It protects nothing here.
    let coded: String = inner.lines().filter(|l| !l.starts_with('=')).collect();
    STANDARD.decode(coded).ok()
}

/// The first packet: its tag, its body and what follows it.
fn first_packet(bytes: &[u8]) -> Option<(u8, &[u8], &[u8])> {
    let (head, mut r) = bytes.split_first()?;
    let (tag, len) = match (head & 0x80, head & 0x40, head & 3) {
        (0, _, _) => return None,
        (_, 0, 0) => ((head >> 2) & 15, usize::from(*take(&mut r, 1)?.first()?)),
        (_, 0, 1) => ((head >> 2) & 15, number(&mut r)?),
        (_, 0, _) => return None,
        _ => (head & 63, length(&mut r)?),
    };
    let body = take(&mut r, len)?;
    Some((tag, body, r))
}

/// A new-style length of one or two bytes; nothing we read is longer.
fn length(r: &mut &[u8]) -> Option<usize> {
    let first = usize::from(*take(r, 1)?.first()?);
    match first {
        0..=191 => Some(first),
        192..=223 => Some(((first - 192) << 8) + usize::from(*take(r, 1)?.first()?) + 192),
        _ => None,
    }
}

fn number(r: &mut &[u8]) -> Option<usize> {
    let two: [u8; 2] = take(r, 2)?.try_into().ok()?;
    Some(usize::from(u16::from_be_bytes(two)))
}

/// A multiprecision integer: its length in bits, exactly, then its bytes.
fn integer<'a>(r: &mut &'a [u8]) -> Option<&'a [u8]> {
    let bits = number(r)?;
    let bytes = take(r, bits.div_ceil(8))?;
    let unused = usize::try_from(bytes.first()?.leading_zeros()).ok()?;
    (bytes.len() * 8 - unused == bits).then_some(bytes)
}

fn take<'a>(r: &mut &'a [u8], n: usize) -> Option<&'a [u8]> {
    let (head, rest) = r.split_at_checked(n)?;
    *r = rest;
    Some(head)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    const MANIFEST: &[u8] = include_bytes!("../tests/fixtures/claude-manifest-2.1.358.json");
    const SIG: &[u8] = include_bytes!("../tests/fixtures/claude-manifest-2.1.358.json.sig");

    fn armor(packet: &[u8]) -> Vec<u8> {
        let b64 = STANDARD.encode(packet);
        format!("-----BEGIN PGP SIGNATURE-----\n\n{b64}\n-----END PGP SIGNATURE-----\n")
            .into_bytes()
    }

    #[test]
    fn the_real_signature_is_good_and_a_changed_one_is_not() {
        assert_eq!(verify(MANIFEST, SIG), Ok(()));
        let packet = dearmor(SIG, "SIGNATURE").unwrap();
        assert_eq!(verify(MANIFEST, &armor(&packet)), Ok(()));
        // Every byte of the packet: changing it is refused, except in the part that no signature covers.
        let hashed = usize::from(u16::from_be_bytes([packet[7], packet[8]]));
        let unhashed = usize::from(u16::from_be_bytes([
            packet[9 + hashed],
            packet[10 + hashed],
        ]));
        let free = 11 + hashed..11 + hashed + unhashed + 2;
        for i in 0..packet.len() {
            let mut p = packet.clone();
            p[i] ^= 1;
            assert_eq!(
                verify(MANIFEST, &armor(&p)).is_ok(),
                free.contains(&i),
                "byte {i}"
            );
        }
        let mut two = packet.clone();
        two.extend_from_slice(&packet);
        assert!(verify(MANIFEST, &armor(&two)).is_err());
        for junk in [
            "",
            "x",
            "-----BEGIN PGP SIGNATURE-----\n\n-----END PGP SIGNATURE-----",
        ] {
            assert!(verify(MANIFEST, junk.as_bytes()).is_err(), "{junk:?}");
        }
    }
}
