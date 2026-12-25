//! Local accounts keep their existing Argon2id PHC records. Validate the
//! full cost envelope before asking RustCrypto to allocate the workspace.
use argon2::{Algorithm, Argon2, Params, Version};
use base64ct::{Base64Unpadded as B64, Encoding};
use ctutils::CtEq;
use zeroize::Zeroizing;

const PREFIX: &str = "$argon2id$v=19$";

pub fn hash(password: &[u8], salt: &[u8; 16]) -> Option<String> {
    if !crate::config::valid_password(password.len()) {
        return None;
    }
    let params = Params::new(65536, 3, 2, Some(32)).ok()?;
    let costs = format!(
        "m={},t={},p={}",
        params.m_cost(),
        params.t_cost(),
        params.p_cost()
    );
    let mut key = Zeroizing::new([0; 32]);
    argon(params)
        .hash_password_into(password, salt, &mut *key)
        .ok()?;
    let salt = B64::encode_string(salt);
    let key = B64::encode_string(&*key);
    Some([format!("{PREFIX}{costs}"), salt, key].join("$"))
}

fn argon(params: Params) -> Argon2<'static> {
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
}

pub struct Record {
    params: Params,
    salt: Vec<u8>,
    key: Zeroizing<Vec<u8>>,
}

impl Record {
    pub fn parse(raw: &str) -> Option<Self> {
        if raw.len() > 512 {
            return None;
        }
        let (costs, rest) = raw.strip_prefix(PREFIX)?.split_once('$')?;
        let (salt, key) = rest.split_once('$')?;
        let (mut m, mut t, mut p) = (None, None, None);
        for pair in costs.split(',') {
            let (name, value) = pair.split_once('=')?;
            let slot = match name {
                "m" => &mut m,
                "t" => &mut t,
                "p" => &mut p,
                _ => return None,
            };
            if slot.is_some() || !value.bytes().all(|c| c.is_ascii_digit()) {
                return None;
            }
            *slot = Some(value.parse::<u32>().ok()?);
        }
        let (m, t, p) = (m?, t?, p?);
        if m > 256 * 1024 || !(1..=10).contains(&t) || !(1..=16).contains(&p) {
            return None;
        }
        let salt = B64::decode_vec(salt).ok()?;
        let key = Zeroizing::new(B64::decode_vec(key).ok()?);
        if !(8..=64).contains(&salt.len()) || !(16..=64).contains(&key.len()) {
            return None;
        }
        // Params also enforces at least eight memory blocks per lane.
        let params = Params::new(m, t, p, Some(key.len())).ok()?;
        Some(Self { params, salt, key })
    }

    pub fn verify(self, password: &[u8]) -> bool {
        // Imported passwords may predate the current minimum length.
        if password.len() > crate::config::MAX_PASSWORD_BYTES {
            return false;
        }
        let mut got = Zeroizing::new(vec![0; self.key.len()]);
        argon(self.params)
            .hash_password_into(password, &self.salt, &mut got)
            .is_ok()
            && bool::from(got.as_slice().ct_eq(self.key.as_slice()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // Fixed synthetic records from the previous Go implementation.
    const CURRENT: &str = "$argon2id$v=19$m=65536,t=3,p=2$ZGVtby13aW5kb3dzLTkheA$seP66uHdODGEizcGNHLPWhgaHBiB5vaCuapAV+3gkQ0";
    const IMPORTED: &str = "$argon2id$v=19$m=40,t=2,p=3$MTIzNDU2Nzg$79/K3U7Dmjup6cxmlahkfZPI0R4vKI0nmxYgm4ZqU4DzxYG7WFtPKtUbs9wTG1Dj";

    #[test]
    fn matches_the_previous_issuer_byte_for_byte() {
        let issued = hash("Wald & Küste 🦀".as_bytes(), b"demo-windows-9!x").unwrap();
        assert_eq!(issued, CURRENT);
        assert!(hash(b"alt", &[0; 16]).is_none());
        assert!(hash(&[0; 1025], &[0; 16]).is_none());
    }

    #[test]
    fn import_keeps_original_lengths_and_parameters() {
        let reordered = IMPORTED.replace("m=40,t=2,p=3", "p=3,t=2,m=40");
        assert!(Record::parse(&reordered).unwrap().verify(b"alt"));
        assert!(!Record::parse(IMPORTED).unwrap().verify(b"alt\0"));
        assert!(!Record::parse(IMPORTED).unwrap().verify(&[0; 1025]));
    }

    #[test]
    fn reject_invalid_or_unbounded_records_before_derivation() {
        for bad in [
            "m=23,t=2,p=3",
            "m=262145,t=2,p=3",
            "m=40,t=11,p=3",
            "m=400,t=1,p=17",
            "m=40,t=2,t=1,p=1",
            "m=40,t=+1,p=1",
            "m=40,t=0,p=1",
            "m=40,p=1",
            "m=40,t=2,p=0",
        ] {
            assert!(Record::parse(&IMPORTED.replace("m=40,t=2,p=3", bad)).is_none());
        }
        for bad in [
            IMPORTED.replace("v=19", "v=16"),
            IMPORTED.replace("argon2id", "argon2i"),
            IMPORTED.replace("MTIzNDU2Nzg", "QQ"),
            format!("{IMPORTED}$extra"),
            format!("junk{IMPORTED}"),
            format!("{PREFIX}m=40,t=1,p=1$MTIzNDU2Nzg$QQ"),
        ] {
            assert!(Record::parse(&bad).is_none());
        }
    }
}
