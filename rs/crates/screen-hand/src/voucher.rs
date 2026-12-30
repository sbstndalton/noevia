//! The other way in: a voucher of Novie's door (its FORMAT, "A voucher for taking over her computer"). The person types
//! her password on the app's page, her door checks and counts it, and signs for exactly the challenge this program has
//! just made. Neither the password nor anything made from it is ever here.
//!
//! - One pinned key: the door's, from the settings file. Without it there are no vouchers, and none is said to be taken.
//! - What was signed is worked out here from the challenge this program holds, never from anything that arrives.
//! - Short-lived, and each one once. The challenge is used up by the first answer besides, right or wrong.

use crate::wire::{to_sign, Voucher};
use ed25519_dalek::{Signature, VerifyingKey};
use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};

/// Says "take over her computer" and nothing else: the door signs other things under other names.
const LABEL: &[u8] = b"noevia/agents-door/computer/v1\0";
/// The door gives them two minutes. One that claims more than this, clocks apart included, is none of its.
const AHEAD_S: u64 = 180;

/// Not a voucher for this. Why is nobody's business but the log's, and there it is one word.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct No;

pub struct Vouchers {
    door: VerifyingKey,
    /// Seconds since 1970, by this computer's clock.
    clock: fn() -> u64,
    /// The ids that were taken, and until when somebody could show them again.
    taken: Mutex<HashMap<[u8; 16], u64>>,
}

impl Vouchers {
    /// `door`: her door's public key, 32 bytes in base64url, as `password.py vouch-key` prints it.
    pub fn new(door: &str, clock: fn() -> u64) -> Result<Vouchers, String> {
        let wrong = |what: &str| format!("vouchKey: {what}");
        if !passkey::b64::is_base64url(door) {
            return Err(wrong("want base64url"));
        }
        let bytes: [u8; 32] = passkey::b64::to_buffer(door)
            .try_into()
            .map_err(|_| wrong("want 32 bytes"))?;
        let door = VerifyingKey::from_bytes(&bytes).map_err(|_| wrong("this is no key"))?;
        if door.is_weak() {
            return Err(wrong("this is no key"));
        }
        Ok(Vouchers {
            door,
            clock,
            taken: Mutex::default(),
        })
    }

    /// Whether the door has signed `voucher` for taking over with exactly this challenge, just now, and nobody has used
    /// it yet.
    pub fn check(&self, challenge: &[u8; 32], voucher: &Voucher) -> Result<(), No> {
        let (says, signature) = voucher.0.split_first_chunk::<24>().ok_or(No)?;
        let (expires, id) = says.split_first_chunk::<8>().ok_or(No)?;
        let id: [u8; 16] = id.try_into().map_err(|_| No)?;
        let mut signed = Vec::with_capacity(LABEL.len() + 32 + says.len());
        signed.extend_from_slice(LABEL);
        signed.extend_from_slice(&to_sign(challenge));
        signed.extend_from_slice(says);
        let signature = Signature::from_slice(signature).map_err(|_| No)?;
        self.door
            .verify_strict(&signed, &signature)
            .map_err(|_| No)?;
        let (now, expires) = ((self.clock)(), u64::from_be_bytes(*expires));
        if expires <= now || expires > now.saturating_add(AHEAD_S) {
            return Err(No);
        }
        let mut taken = self.taken.lock().unwrap_or_else(PoisonError::into_inner);
        taken.retain(|_, until| *until > now);
        match taken.insert(id, expires) {
            None => Ok(()),
            Some(_) => Err(No),
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};

    /// The worked example of the door's format, all of it made up.
    const SEED: &[u8; 32] = b"made-up-door-vouch-seed-00000001";
    const DOOR: &str = "ULyuR8k7B1ianqfnGnQqfZAZXpT-f0cZRy4ISYg1Wa4";
    const CHALLENGE: &[u8; 32] = b"made-up-challenge-00000000000006";
    const BIND: &str = "PxVVhfXSJk0qk9-CJweMsnCqY9yrEUh7l3zE-Dy0opk";
    const PROOF: &str = "AAAAAGs0dUBtYWRlLXVwLWlkLTAwMDAxwjd6j5wdr6r-H-xW-sE08YgWJ8cG1eDkjajbdUHjpzOhf6RUBY0EoDZg1Tq3H1Q30LNwlJ4T_QgZWTOpmPaUCw";
    const EXPIRES: u64 = 1_798_600_000;

    fn just_before() -> u64 {
        EXPIRES - 120
    }

    fn vouchers(clock: fn() -> u64) -> Vouchers {
        Vouchers::new(DOOR, clock).unwrap()
    }

    fn proof() -> Voucher {
        Voucher(passkey::b64::to_buffer(PROOF).try_into().unwrap())
    }

    fn signed(
        label: &[u8],
        bind: &[u8; 32],
        expires: u64,
        id: &[u8; 16],
        seed: &[u8; 32],
    ) -> Voucher {
        let mut says = expires.to_be_bytes().to_vec();
        says.extend_from_slice(id);
        let signature = SigningKey::from_bytes(seed).sign(&[label, &bind[..], &says[..]].concat());
        says.extend_from_slice(&signature.to_bytes());
        Voucher(says.try_into().unwrap())
    }

    #[test]
    fn the_example_of_the_format_is_taken_once() {
        assert_eq!(passkey::b64::from_buffer(&to_sign(CHALLENGE)), BIND);
        let v = vouchers(just_before);
        assert_eq!(v.check(CHALLENGE, &proof()), Ok(()));
        assert_eq!(v.check(CHALLENGE, &proof()), Err(No), "the same one again");
        let made = signed(
            LABEL,
            &to_sign(CHALLENGE),
            EXPIRES,
            b"made-up-id-00001",
            SEED,
        );
        assert_eq!(
            made.0,
            proof().0,
            "and the tests below sign as the door does"
        );
    }

    #[test]
    fn only_for_this_challenge_this_purpose_this_door() {
        let v = vouchers(just_before);
        let (bind, id) = (to_sign(CHALLENGE), b"made-up-id-00002");
        assert_eq!(
            v.check(b"made-up-challenge-00000000000007", &proof()),
            Err(No)
        );
        for (what, voucher) in [
            (
                "the bare challenge",
                signed(LABEL, CHALLENGE, EXPIRES, id, SEED),
            ),
            (
                "another purpose",
                signed(b"noevia/agents-door/unlock/v1\0", &bind, EXPIRES, id, SEED),
            ),
            ("another door", signed(LABEL, &bind, EXPIRES, id, &[7; 32])),
        ] {
            assert_eq!(v.check(CHALLENGE, &voucher), Err(No), "{what}");
        }
        for at in 0..88 {
            let mut one = proof();
            if let Some(b) = one.0.get_mut(at) {
                *b ^= 1;
            }
            assert_eq!(v.check(CHALLENGE, &one), Err(No), "byte {at}");
        }
        assert_eq!(
            v.check(CHALLENGE, &proof()),
            Ok(()),
            "none of that has used it up"
        );
    }

    #[test]
    fn only_for_a_short_while() {
        assert_eq!(vouchers(|| EXPIRES).check(CHALLENGE, &proof()), Err(No));
        assert_eq!(vouchers(|| EXPIRES - 1).check(CHALLENGE, &proof()), Ok(()));
        assert_eq!(
            vouchers(|| EXPIRES - 180).check(CHALLENGE, &proof()),
            Ok(())
        );
        assert_eq!(
            vouchers(|| EXPIRES - 181).check(CHALLENGE, &proof()),
            Err(No)
        );
    }

    #[test]
    fn a_key_that_is_none_is_said() {
        for bad in [
            "",
            "AAAA",
            "not base64url!",
            "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
        ] {
            assert!(Vouchers::new(bad, || 0).is_err(), "{bad}");
        }
    }
}
