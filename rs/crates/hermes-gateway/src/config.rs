//! The gateway switch and configuration.
//!
//! The switch defaults OFF. Only the exact value `1` turns it on, so a typo, an empty value or
//! `true` leaves it off. Upstream targets are the operator's table only ([`crate::upstreams`]).

/// Environment variable that turns the gateway on (`1`) for a process that mounts it.
pub const SWITCH_ENV: &str = "NOEVIA_HERMES_GATEWAY";

use crate::upstreams::Upstreams;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Switch {
    #[default]
    Off,
    On,
}

impl Switch {
    /// `Some("1")` is on; anything else, including unset, is off.
    pub fn from_env_value(value: Option<&str>) -> Switch {
        match value {
            Some("1") => Switch::On,
            _ => Switch::Off,
        }
    }

    /// Reads [`SWITCH_ENV`] from the process environment.
    pub fn from_env() -> Switch {
        Switch::from_env_value(std::env::var(SWITCH_ENV).ok().as_deref())
    }

    pub fn is_on(self) -> bool {
        self == Switch::On
    }
}

/// What the decision layer needs: the switch and the operator's upstream table.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GatewayConfig {
    pub switch: Switch,
    pub upstreams: Upstreams,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switch_defaults_off() {
        assert_eq!(Switch::default(), Switch::Off);
        assert_eq!(GatewayConfig::default().switch, Switch::Off);
    }

    #[test]
    fn only_exact_one_turns_it_on() {
        assert_eq!(Switch::from_env_value(Some("1")), Switch::On);
        for v in [
            None,
            Some(""),
            Some("0"),
            Some("true"),
            Some("on"),
            Some(" 1"),
            Some("1 "),
            Some("yes"),
        ] {
            assert_eq!(Switch::from_env_value(v), Switch::Off, "{v:?}");
        }
    }
}
