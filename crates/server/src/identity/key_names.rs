//! Compatible with add-private-ssh-key in lklehnert/dotfiles. The word order
//! and POSIX checksum keep the name identical for the same public fingerprint.

const LEFT: [&str; 100] = [
    "amber", "ancient", "apple", "arctic", "autumn", "azure", "bamboo", "beacon", "birch", "blue",
    "bold", "brass", "breeze", "bright", "bronze", "brook", "cedar", "cherry", "cipher", "clear",
    "cloud", "coral", "cosmic", "cotton", "crystal", "dawn", "deep", "delta", "desert", "dusk",
    "eager", "earth", "ember", "emerald", "fern", "fire", "flint", "floral", "forest", "frost",
    "gentle", "glass", "golden", "grand", "green", "harbor", "hazel", "hidden", "hollow", "honey",
    "indigo", "iron", "ivory", "jade", "keen", "lake", "lemon", "light", "lilac", "little",
    "lunar", "maple", "marble", "meadow", "mellow", "misty", "moon", "moss", "noble", "north",
    "ocean", "olive", "opal", "orange", "orchid", "pale", "pearl", "pine", "polar", "quiet",
    "rapid", "raven", "red", "river", "royal", "ruby", "sage", "scarlet", "shadow", "silver",
    "sky", "solar", "spring", "star", "stone", "storm", "summer", "sunny", "swift", "teal",
];

const RIGHT: [&str; 100] = [
    "anchor", "badger", "bay", "bear", "bell", "bird", "bloom", "bolt", "branch", "bridge",
    "brook", "cabin", "canyon", "cedar", "cloud", "comet", "cove", "crane", "creek", "crown",
    "dawn", "deer", "dove", "dream", "dune", "eagle", "elm", "ember", "falcon", "feather", "field",
    "finch", "flame", "forest", "fox", "frost", "garden", "gate", "glade", "glow", "grove",
    "harbor", "hawk", "hill", "island", "ivy", "lake", "lantern", "leaf", "lion", "maple", "marsh",
    "meadow", "moon", "moth", "mountain", "oak", "ocean", "otter", "owl", "panda", "path", "peak",
    "pine", "pond", "quartz", "rain", "raven", "reef", "ridge", "river", "robin", "rock", "rose",
    "sail", "seal", "shell", "shore", "sky", "snow", "sparrow", "spring", "star", "stone", "storm",
    "sun", "tiger", "trail", "tree", "valley", "wave", "whale", "willow", "wind", "wing", "wolf",
    "wood", "wren", "yard", "zephyr",
];

pub(super) fn from_fingerprint(fingerprint: &str) -> Option<String> {
    let digest = fingerprint.strip_prefix("SHA256:")?;
    if digest.len() != 43
        || !digest
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'/'))
    {
        return None;
    }
    // POSIX cksum includes the length. An OpenSSH SHA256 fingerprint is 50 bytes.
    let mut crc = 0u32;
    for byte in fingerprint.bytes().chain([fingerprint.len() as u8]) {
        crc ^= u32::from(byte) << 24;
        for _ in 0..8 {
            let high_bit = crc >> 31;
            crc = (crc << 1) ^ (high_bit * 0x04c11db7);
        }
    }
    let number = (!crc) as usize;
    let left = LEFT[number / 100 % 100];
    let right = RIGHT[number % 100];
    let suffix = number / 10_000 % 100;
    Some(format!("{left}{right}{suffix:02}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_the_dotfiles_checksum_and_dictionary() {
        for (fingerprint, name) in [
            (
                "SHA256:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
                "mistybrook57",
            ),
            (
                "SHA256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaE",
                "emberowl65",
            ),
        ] {
            assert_eq!(from_fingerprint(fingerprint).as_deref(), Some(name));
        }
        assert!(from_fingerprint("").is_none());
    }
}
