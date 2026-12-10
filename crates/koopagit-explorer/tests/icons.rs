//! The overlay icons `icons/<Name>Icon.ico` (made by `icons/generate.py`) are
//! well-formed: one per overlay slot, each with the five sizes Explorer uses.

use std::path::Path;

use koopagit_shell::overlay::Overlay;

const SIZES: [u32; 5] = [16, 24, 32, 48, 256];

fn u16_at(bytes: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([bytes[at], bytes[at + 1]])
}

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
}

#[test]
fn every_overlay_has_a_well_formed_icon() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("icons");
    for overlay in Overlay::ALL {
        let path = dir.join(format!("{}Icon.ico", overlay.icon_name()));
        let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        let name = path.display();
        assert!(bytes.len() >= 6 + 16 * SIZES.len(), "{name}: too short");
        assert_eq!(u16_at(&bytes, 0), 0, "{name}: reserved");
        assert_eq!(u16_at(&bytes, 2), 1, "{name}: type is not icon");
        assert_eq!(
            usize::from(u16_at(&bytes, 4)),
            SIZES.len(),
            "{name}: entries"
        );
        for (i, size) in SIZES.into_iter().enumerate() {
            let entry = 6 + 16 * i;
            // A width or height of 0 means 256.
            let side = |b: u8| if b == 0 { 256 } else { u32::from(b) };
            assert_eq!(side(bytes[entry]), size, "{name}: width of entry {i}");
            assert_eq!(side(bytes[entry + 1]), size, "{name}: height of entry {i}");
            assert_eq!(u16_at(&bytes, entry + 6), 32, "{name}: bits of entry {i}");
            let len = u32_at(&bytes, entry + 8) as usize;
            let offset = u32_at(&bytes, entry + 12) as usize;
            assert!(len > 0, "{name}: entry {i} is empty");
            assert!(
                offset + len <= bytes.len(),
                "{name}: entry {i} lies outside the file"
            );
            let image = &bytes[offset..offset + len];
            if size == 256 {
                assert!(
                    image.starts_with(b"\x89PNG\r\n\x1a\n"),
                    "{name}: 256 px is not a PNG"
                );
            } else {
                assert_eq!(
                    u32_at(image, 0),
                    40,
                    "{name}: entry {i} has no BITMAPINFOHEADER"
                );
                assert_eq!(u32_at(image, 4), size, "{name}: DIB width of entry {i}");
                assert_eq!(
                    u32_at(image, 8),
                    size * 2,
                    "{name}: DIB height of entry {i}"
                );
                assert_eq!(u16_at(image, 14), 32, "{name}: DIB bits of entry {i}");
            }
        }
    }
}
