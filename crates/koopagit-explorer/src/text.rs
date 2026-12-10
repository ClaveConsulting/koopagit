//! Copies a string into a caller's fixed-size buffer, as
//! `IContextMenu::GetCommandString` must. Platform-neutral, so it is tested on
//! every platform.

/// Copies `text` as UTF-16 into `buf`: at most `buf.len() - 1` units, then a
/// NUL. A surrogate pair is never split. Returns `false` for an empty `buf`.
pub fn copy_utf16(text: &str, buf: &mut [u16]) -> bool {
    let Some(room) = buf.len().checked_sub(1) else {
        return false;
    };
    let mut len = 0;
    for c in text.chars() {
        if len + c.len_utf16() > room {
            break;
        }
        len += c.encode_utf16(&mut buf[len..]).len();
    }
    buf[len] = 0;
    true
}

/// Copies `text` as UTF-8 into `buf`: at most `buf.len() - 1` bytes, cut at a
/// character boundary, then a NUL. Returns `false` for an empty `buf`.
pub fn copy_utf8(text: &str, buf: &mut [u8]) -> bool {
    let Some(room) = buf.len().checked_sub(1) else {
        return false;
    };
    let mut len = text.len().min(room);
    while !text.is_char_boundary(len) {
        len -= 1;
    }
    buf[..len].copy_from_slice(&text.as_bytes()[..len]);
    buf[len] = 0;
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn utf16(text: &str, cch: usize) -> Vec<u16> {
        let mut buf = vec![0xffff; cch];
        assert!(copy_utf16(text, &mut buf));
        buf
    }

    fn utf8(text: &str, cch: usize) -> Vec<u8> {
        let mut buf = vec![0xff; cch];
        assert!(copy_utf8(text, &mut buf));
        buf
    }

    #[test]
    fn short_text_is_copied_with_its_nul() {
        let w: Vec<u16> = "Git Commit".encode_utf16().chain([0]).collect();
        assert_eq!(utf16("Git Commit", 20)[..w.len()], w[..]);
        assert_eq!(&utf8("Git Commit", 20)[..11], b"Git Commit\0");
    }

    #[test]
    fn long_text_is_cut_and_ends_with_nul() {
        assert_eq!(
            utf16("Commit", 4),
            "Com".encode_utf16().chain([0]).collect::<Vec<_>>()
        );
        assert_eq!(utf8("Commit", 4), b"Com\0");
    }

    #[test]
    fn a_buffer_of_one_holds_only_the_nul() {
        assert_eq!(utf16("Commit", 1), [0]);
        assert_eq!(utf8("Commit", 1), [0]);
    }

    #[test]
    fn a_multi_unit_character_at_the_cut_is_left_out() {
        // "é" is two bytes in UTF-8; "😀" is a surrogate pair in UTF-16.
        assert_eq!(utf8("aé", 3), b"a\0\xff");
        assert_eq!(utf8("aé", 4), "aé\0".as_bytes());
        let mut buf = vec![0xffff; 3];
        assert!(copy_utf16("a😀", &mut buf));
        assert_eq!(buf, [u16::from(b'a'), 0, 0xffff]);
    }

    #[test]
    fn an_empty_buffer_is_refused() {
        assert!(!copy_utf16("x", &mut []));
        assert!(!copy_utf8("x", &mut []));
    }
}
