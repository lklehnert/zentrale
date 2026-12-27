//! One route per chat. Legacy records can only describe direct or WireGuard.
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Network {
    #[default]
    Direct,
    Vpn,
    Tor,
}

impl Network {
    pub const ALL: [Self; 3] = [Self::Direct, Self::Vpn, Self::Tor];

    pub fn toggle(self, mode: Self) -> Self {
        if self == mode {
            Self::Direct
        } else {
            mode
        }
    }

    pub fn read(data: &Value, legacy: &str) -> Result<Self, &'static str> {
        const BAD: &str = "Ungültige Verbindung";
        let old = data
            .get(legacy)
            .map(|v| v.as_bool().ok_or(BAD))
            .transpose()?;
        let Some(value) = data.get("network") else {
            return Ok(if old.unwrap_or_default() {
                Self::Vpn
            } else {
                Self::Direct
            });
        };
        let mode = serde_json::from_value(value.clone()).map_err(|_| BAD)?;
        if old.is_some_and(|protected| protected != (mode != Self::Direct)) {
            return Err(BAD);
        }
        Ok(mode)
    }

    pub fn apply(self, chat: &mut Value) {
        chat["network"] = json!(self);
        // Keep older readers and the generated SQLite protection flag conservative.
        chat["requireVpn"] = (self != Self::Direct).into();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn protected_modes_cannot_be_downgraded_by_a_legacy_field() {
        for mode in Network::ALL {
            let mut a = json!({});
            mode.apply(&mut a);
            assert_eq!(Network::read(&a, "requireVpn"), Ok(mode));
        }
        assert_eq!(
            Network::read(&json!({"requireVpn":true}), "requireVpn"),
            Ok(Network::Vpn)
        );
        for v in [
            json!({"network":"tor","required":false}),
            json!({"network":"off"}),
            json!({"network":null}),
        ] {
            assert!(Network::read(&v, "required").is_err());
        }
    }
}
