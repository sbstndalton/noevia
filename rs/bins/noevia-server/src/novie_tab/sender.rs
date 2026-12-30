//! Who types a password at her door, only so that the door can slow that one down (docs/novie-tab.md, "A password for
//! her page"): a keyed hash of the address the trusted proxy gives. The address itself goes nowhere.
//!
//! - Without a trusted proxy everybody behind the tunnel has one address. Then nothing is sent, and the door counts for the
//!   whole account alone: a stranger's tries must not look like his.
//! - The key is made at every start and is nowhere but here, so the hash tells nobody the address, the door included.
//! - An older door refuses a field it doesn't know. So it is sent only to one that has answered `does`.

use crate::legacy_proxy::client_address;
use axum::http::HeaderMap;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use hmac::{Hmac, Mac};
use sha2::Sha256;
use std::net::IpAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::LazyLock;
use zeroize::Zeroizing;

static KEY: LazyLock<Zeroizing<[u8; 32]>> = LazyLock::new(|| {
    use rand_core::RngCore;
    let mut key = Zeroizing::new([0u8; 32]);
    rand_core::OsRng.fill_bytes(&mut *key);
    key
});

/// Whether her door has answered `does`, as far as this process has asked.
#[derive(Default)]
pub struct Knows(AtomicBool);

impl Knows {
    pub fn has_said(&self, new: bool) {
        self.0.store(new, Ordering::Relaxed);
    }
    pub fn it(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

/// 43 characters, or none where nobody knows the address.
pub fn of(trust_proxy: bool, peer: IpAddr, headers: &HeaderMap) -> Option<String> {
    if !trust_proxy {
        return None;
    }
    let from: IpAddr = client_address(true, peer, headers).parse().ok()?;
    let mut mac = Hmac::<Sha256>::new_from_slice(&**KEY).ok()?;
    mac.update(b"noevia/novie-door/sender/v1\0");
    match from {
        IpAddr::V4(v4) => mac.update(&v4.octets()),
        // One household has a whole /64, and with it as many addresses as it likes.
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => mac.update(&v4.octets()),
            None => mac.update(v6.octets().get(..8)?),
        },
    }
    Some(URL_SAFE_NO_PAD.encode(mac.finalize().into_bytes()))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn at(trust: bool, forwarded: &str) -> Option<String> {
        let mut headers = HeaderMap::new();
        headers.insert("x-forwarded-for", forwarded.parse().unwrap());
        // What a browser can set itself says nothing.
        headers.insert("cf-connecting-ip", "198.51.100.200".parse().unwrap());
        of(trust, "127.0.0.1".parse().unwrap(), &headers)
    }

    #[test]
    fn one_sender_is_one_hash_and_tells_no_address() {
        let one = at(true, "198.51.100.7").unwrap();
        assert_eq!(one.len(), 43);
        assert_eq!(at(true, "198.51.100.7").unwrap(), one);
        assert_eq!(
            at(true, "203.0.113.9, 198.51.100.7").unwrap(),
            one,
            "the proxy's own entry counts"
        );
        assert_ne!(at(true, "198.51.100.8").unwrap(), one);
        assert_eq!(at(true, "::ffff:198.51.100.7").unwrap(), one);
        let house = at(true, "2001:db8:1:2::3").unwrap();
        assert_eq!(
            at(true, "2001:db8:1:2:ffff::9").unwrap(),
            house,
            "one house, one sender"
        );
        assert_ne!(at(true, "2001:db8:1:3::3").unwrap(), house);
    }

    #[test]
    fn without_a_trusted_proxy_nobody_is_named() {
        assert_eq!(at(false, "198.51.100.7"), None);
    }
}
