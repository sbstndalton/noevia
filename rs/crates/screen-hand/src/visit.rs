//! One caller at the hand's door, from the challenge to the end. No clock, network or screen in here: the time comes
//! in with every call, and what to do comes out.

use crate::keyring::Keyring;
use crate::voucher::Vouchers;
use crate::wire::{Offer, Over, ToHand};
use std::time::{Duration, Instant};
use zeroize::Zeroizing;

/// How long things may take.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Times {
    /// For the passkey's answer.
    pub answer: Duration,
    /// Without any message at all.
    pub silent: Duration,
    /// Without a touch or a key.
    pub idle: Duration,
    /// This long before `idle` is up, the page is told.
    pub warn: Duration,
    /// For one hold, however busy.
    pub longest: Duration,
}

/// The longest there is. Settings may only make them shorter ([`Times::shorter`]).
impl Default for Times {
    fn default() -> Self {
        Times {
            answer: Duration::from_secs(120),
            silent: Duration::from_secs(15),
            idle: Duration::from_secs(5 * 60),
            warn: Duration::from_secs(30),
            longest: Duration::from_secs(60 * 60),
        }
    }
}

impl Times {
    /// Each of these times where it is given (milliseconds), but never longer than it is now.
    pub fn shorter(self, silent: Option<u64>, idle: Option<u64>, longest: Option<u64>) -> Times {
        let least = |now: Duration, ms: Option<u64>| {
            ms.map_or(now, |ms| now.min(Duration::from_millis(ms.max(1))))
        };
        let idle = least(self.idle, idle);
        Times {
            silent: least(self.silent, silent),
            idle,
            warn: self.warn.min(idle / 2),
            longest: least(self.longest, longest),
            ..self
        }
    }
}

/// What the program has to do now.
#[derive(Debug, PartialEq, Eq)]
pub enum Do {
    Nothing,
    /// The person was recognised: get the screen ready, then say [`crate::wire::FromHand::Yours`].
    Begin,
    Pointer {
        x: u16,
        y: u16,
        buttons: u8,
    },
    Key {
        sym: u32,
        down: bool,
    },
    Type(Zeroizing<String>),
    /// Tell the page how many seconds are left.
    Warn(u16),
    /// Let go of everything, say why, hang up.
    End(Over),
}

struct Hold {
    since: Instant,
    touched: Instant,
    heard: Instant,
    warned: bool,
}

pub struct Visit<'a> {
    keyring: &'a Keyring,
    /// None: this hand takes only passkeys.
    vouchers: Option<&'a Vouchers>,
    times: Times,
    since: Instant,
    /// Gone as soon as an answer comes, right or wrong.
    challenge: Option<[u8; 32]>,
    hold: Option<Hold>,
}

impl<'a> Visit<'a> {
    /// `challenge` must be fresh random bytes.
    pub fn new(keyring: &'a Keyring, times: Times, challenge: [u8; 32], now: Instant) -> Self {
        Visit {
            keyring,
            vouchers: None,
            times,
            since: now,
            challenge: Some(challenge),
            hold: None,
        }
    }

    /// Takes the door's vouchers too, where its key is known.
    pub fn with_vouchers(self, vouchers: Option<&'a Vouchers>) -> Self {
        Visit { vouchers, ..self }
    }

    pub fn offer(&self) -> Offer {
        Offer {
            challenge: self.challenge.unwrap_or_default(),
            rp_id: self.keyring.rp_id().to_owned(),
            passkeys: self.keyring.ids(),
            vouchers: self.vouchers.is_some(),
        }
    }

    /// A message came.
    pub fn hear(&mut self, message: ToHand, now: Instant) -> Do {
        // Whatever ran out before it came has run out, also when nobody looked in between.
        if let Some(why) = self.over(now) {
            return Do::End(why);
        }
        let Some(hold) = self.hold.as_mut() else {
            // The challenge is used up by the first answer, whatever it is.
            let good = match (message, self.challenge.take(), self.vouchers) {
                (ToHand::Answer(answer), Some(challenge), _) => {
                    self.keyring.check(&challenge, &answer).is_ok()
                }
                (ToHand::Voucher(voucher), Some(challenge), Some(vouchers)) => {
                    vouchers.check(&challenge, &voucher).is_ok()
                }
                _ => return Do::End(Over::Bad),
            };
            if !good {
                return Do::End(Over::Refused);
            }
            self.hold = Some(Hold {
                since: now,
                touched: now,
                heard: now,
                warned: false,
            });
            return Do::Begin;
        };
        hold.heard = now;
        let act = match message {
            ToHand::StillHere => return Do::Nothing,
            ToHand::GiveBack => return Do::End(Over::GaveBack),
            ToHand::Answer(_) | ToHand::Voucher(_) => return Do::End(Over::Bad),
            ToHand::Pointer { x, y, buttons } => Do::Pointer { x, y, buttons },
            ToHand::Key { sym, down } => Do::Key { sym, down },
            ToHand::Text(text) => Do::Type(text),
        };
        hold.touched = now;
        hold.warned = false;
        act
    }

    /// What has run out by now, if anything.
    fn over(&self, now: Instant) -> Option<Over> {
        let t = self.times;
        let gone = |since: Instant| now.saturating_duration_since(since);
        let Some(hold) = self.hold.as_ref() else {
            return (gone(self.since) >= t.answer).then_some(Over::Late);
        };
        if gone(hold.since) >= t.longest {
            Some(Over::Longest)
        } else if gone(hold.touched) >= t.idle {
            Some(Over::Idle)
        } else if gone(hold.heard) >= t.silent {
            Some(Over::Silent)
        } else {
            None
        }
    }

    /// Time passed.
    pub fn look(&mut self, now: Instant) -> Do {
        if let Some(why) = self.over(now) {
            return Do::End(why);
        }
        let t = self.times;
        let Some(hold) = self.hold.as_mut().filter(|h| !h.warned) else {
            return Do::Nothing;
        };
        let quiet = now.saturating_duration_since(hold.touched);
        if quiet < t.idle.saturating_sub(t.warn) {
            return Do::Nothing;
        }
        hold.warned = true;
        let left = t.idle.saturating_sub(quiet).as_millis().div_ceil(1000);
        Do::Warn(u16::try_from(left).unwrap_or(u16::MAX))
    }
}
