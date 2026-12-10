//! The Log's Gravatar picture (`GravatarPictureBox.cpp`): the address from
//! the author's email, a 7-day disk cache, and the download with `curl`.
//! Nothing here runs unless the View menu's "Gravatar" check is on.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, SystemTime};

use slint::{Rgba8Pixel, SharedPixelBuffer};

/// The default `GravatarUrl`.
pub const DEFAULT_URL: &str = "https://gravatar.com/avatar/%HASH%?d=identicon";

/// How long a cached picture is used.
const CACHE_DAYS: u64 = 7;

/// Pictures asked for in this process: tests check that nothing is fetched
/// while the check is off.
#[doc(hidden)]
pub static REQUESTS: AtomicUsize = AtomicUsize::new(0);

/// Lower-case hex SHA-256 of the trimmed, lower-cased email; MD5 when
/// `GravatarUseMD5` is set.
pub fn email_hash(email: &str, md5: bool) -> String {
    use sha2::Digest;
    let email = email.trim().to_lowercase();
    let bytes: Vec<u8> = if md5 {
        md5::Md5::digest(email.as_bytes()).to_vec()
    } else {
        sha2::Sha256::digest(email.as_bytes()).to_vec()
    };
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// `template` with every `%HASH%` replaced; `None` unless the result starts
/// with `http://` or `https://` (any case).
pub fn avatar_url(template: &str, hash: &str) -> Option<String> {
    let url = template.trim().replace("%HASH%", hash);
    let lower = url.to_ascii_lowercase();
    (lower.starts_with("http://") || lower.starts_with("https://")).then_some(url)
}

/// The cache file of `hash`: `<koopagit temp dir>/gravatar/<hash>`.
pub fn cache_path(hash: &str) -> PathBuf {
    koopagit_core::tools::temp_dir().join("gravatar").join(hash)
}

/// Whether a cache file modified at `modified` is used at `now`: less than
/// 7 days old.
pub fn cache_fresh(modified: SystemTime, now: SystemTime) -> bool {
    now.duration_since(modified)
        .map(|age| age < Duration::from_secs(CACHE_DAYS * 86_400))
        // Modified in the future: a clock change; use it.
        .unwrap_or(true)
}

/// The picture of `email`: waits 500 ms (checking `stale` every 50 ms), then
/// uses a fresh cache file or downloads `url` with `curl`, and decodes it.
/// `None` when the request went stale, the download failed or the file is
/// not a picture.
pub fn fetch(
    email: &str,
    template: &str,
    md5: bool,
    stale: &dyn Fn() -> bool,
) -> Option<SharedPixelBuffer<Rgba8Pixel>> {
    for _ in 0..10 {
        std::thread::sleep(Duration::from_millis(50));
        if stale() {
            return None;
        }
    }
    REQUESTS.fetch_add(1, Ordering::SeqCst);
    let hash = email_hash(email, md5);
    let url = avatar_url(template, &hash)?;
    let cache = cache_path(&hash);
    let fresh = std::fs::metadata(&cache)
        .and_then(|m| m.modified())
        .is_ok_and(|m| cache_fresh(m, SystemTime::now()));
    if !fresh {
        download(&url, &cache, stale)?;
    }
    decode(&std::fs::read(&cache).ok()?)
}

/// Downloads `url` to `cache` through `<cache>.part`; stops `curl` when the
/// request goes stale.
fn download(url: &str, cache: &Path, stale: &dyn Fn() -> bool) -> Option<()> {
    let dir = cache.parent()?;
    std::fs::create_dir_all(dir).ok()?;
    let part = cache.with_extension("part");
    let mut command = Command::new("curl");
    command
        .args([
            "--silent",
            "--fail",
            "--location",
            "--max-time",
            "15",
            "--max-filesize",
            "1048576",
            "--proto",
            "=http,https",
            "--proto-redir",
            "=http,https",
            "--user-agent",
            "KoopaGit",
            "--output",
        ])
        .arg(&part)
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    hide_console(&mut command);
    let mut child = command.spawn().ok()?;
    let ok = loop {
        if stale() {
            let _ = child.kill();
            let _ = child.wait();
            break false;
        }
        match child.try_wait() {
            Ok(Some(status)) => break status.success(),
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Err(_) => break false,
        }
    };
    if !ok {
        let _ = std::fs::remove_file(&part);
        return None;
    }
    std::fs::rename(&part, cache).ok()
}

/// A PNG, JPEG or GIF file as RGBA pixels.
fn decode(bytes: &[u8]) -> Option<SharedPixelBuffer<Rgba8Pixel>> {
    let img = image::load_from_memory(bytes).ok()?.into_rgba8();
    Some(SharedPixelBuffer::clone_from_slice(
        img.as_raw(),
        img.width(),
        img.height(),
    ))
}

/// `CREATE_NO_WINDOW` on Windows, as `koopagit-shell` starts programs.
#[cfg(windows)]
fn hide_console(command: &mut Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    command.creation_flags(CREATE_NO_WINDOW);
}

#[cfg(not(windows))]
fn hide_console(_command: &mut Command) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hashes() {
        // Gravatar's documented example, trimmed and lower-cased.
        assert_eq!(
            email_hash("  MyEmailAddress@example.com ", true),
            "0bc83cb571cd1c50ba6f3e8a78ef1346"
        );
        assert_eq!(
            email_hash("MyEmailAddress@example.com", false),
            "84059b07d4be67b806386c0aad8070a23f18836bbaae342275dc0a83414c32ee"
        );
    }

    #[test]
    fn urls() {
        assert_eq!(
            avatar_url(DEFAULT_URL, "ab").as_deref(),
            Some("https://gravatar.com/avatar/ab?d=identicon")
        );
        assert_eq!(
            avatar_url("https://x.test/a", "ab").as_deref(),
            Some("https://x.test/a")
        );
        assert_eq!(
            avatar_url("HTTP://x.test/%HASH%/%HASH%", "ab").as_deref(),
            Some("HTTP://x.test/ab/ab")
        );
        assert_eq!(avatar_url("file:///etc/%HASH%", "ab"), None);
        assert_eq!(avatar_url("ftp://x.test/%HASH%", "ab"), None);
    }

    #[test]
    fn cache() {
        let now = SystemTime::now();
        let day = Duration::from_secs(86_400);
        assert!(cache_fresh(now - 6 * day, now));
        assert!(!cache_fresh(now - 8 * day, now));
        assert!(cache_path("ab").ends_with("gravatar/ab"));
    }

    #[test]
    fn decodes_png() {
        let mut png = Vec::new();
        image::RgbaImage::from_pixel(2, 3, image::Rgba([1, 2, 3, 255]))
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        let b = decode(&png).unwrap();
        assert_eq!((b.width(), b.height()), (2, 3));
        assert!(decode(b"not a picture").is_none());
    }
}
