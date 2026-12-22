use proptest::prelude::*;
use std::net::{IpAddr, Ipv4Addr};
use x1t_ud::storage::{is_private_or_loopback_ip, sanitize_playlist_folder};

const ILLEGAL_CHARS: &[char] = &['<', '>', ':', '"', '/', '\\', '|', '?', '*'];
const RESERVED_NAMES: &[&str] = &[
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

proptest! {
    #[test]
    fn prop_sanitize_playlist_folder_windows_safe(raw in "\\PC{0,180}") {
        let out = sanitize_playlist_folder(&raw);
        prop_assert!(!out.is_empty());
        prop_assert!(out.chars().count() <= 100);
        prop_assert!(!out.ends_with('.'));
        prop_assert!(!out.ends_with(' '));
        for ch in out.chars() {
            prop_assert!(!ILLEGAL_CHARS.contains(&ch), "illegal char {ch:?} in {out:?}");
            prop_assert!(!('\x00'..='\x1f').contains(&ch), "control char {ch:?} in {out:?}");
        }
        let upper = out.to_ascii_uppercase();
        prop_assert!(!RESERVED_NAMES.contains(&upper.as_str()), "reserved name {out:?}");
    }

    #[test]
    fn prop_ssrf_blocks_private_loopback_and_cgnat(
        b in 0u8..=255,
        c in 0u8..=255,
        d in 0u8..=255,
    ) {
        prop_assert!(is_private_or_loopback_ip(IpAddr::V4(Ipv4Addr::new(127, b, c, d))));
        prop_assert!(is_private_or_loopback_ip(IpAddr::V4(Ipv4Addr::new(10, b, c, d))));
        prop_assert!(is_private_or_loopback_ip(IpAddr::V4(Ipv4Addr::new(192, 168, c, d))));
        prop_assert!(is_private_or_loopback_ip(IpAddr::V4(Ipv4Addr::new(169, 254, c, d))));
        if (16..=31).contains(&b) {
            prop_assert!(is_private_or_loopback_ip(IpAddr::V4(Ipv4Addr::new(172, b, c, d))));
        }
        if (64..=127).contains(&b) {
            prop_assert!(is_private_or_loopback_ip(IpAddr::V4(Ipv4Addr::new(100, b, c, d))));
        }
    }
}
