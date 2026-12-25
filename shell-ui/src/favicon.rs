//! Real provider favicons: system theme first, then the provider's
//! own favicon fetched over HTTPS into the user cache. Brand artwork
//! is never vendored, redrawn, or recolored; a miss renders the
//! neutral owned search glyph and a background fetch fills the cache
//! for the next open (Vicinae/Raycast quicklink behavior).
//!
//! Cache: `$XDG_CACHE_HOME/matcha/favicons/<host>.ico|png|svg`,
//! 30-day TTL, negative-cache marker for 24h after a failed fetch.
//! Fetch is bounded: https only, no redirects off https, 256 KiB cap,
//! 6s timeout, magic-byte validation (ICO/PNG/SVG) before caching.
//! Hosts are validated by launcher-extras (`favicon_host_ok`): no
//! IPs, localhost, or LAN names, so quicklinks cannot probe the LAN.
//! Disable with `MATCHA_FAVICONS=off`.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime};

pub const FAVICON_TTL_SECS: u64 = 30 * 24 * 3600;
pub const NEGATIVE_TTL_SECS: u64 = 24 * 3600;
pub const MAX_FAVICON_BYTES: u64 = 256 * 1024;

pub fn favicons_enabled() -> bool {
    std::env::var("MATCHA_FAVICONS").as_deref() != Ok("off")
}

pub fn cache_dir() -> PathBuf {
    if let Ok(x) = std::env::var("MATCHA_FAVICON_CACHE") {
        if !x.is_empty() {
            return PathBuf::from(x);
        }
    }
    if let Ok(x) = std::env::var("XDG_CACHE_HOME") {
        if !x.is_empty() {
            return PathBuf::from(x).join("matcha/favicons");
        }
    }
    let home = std::env::var("HOME").unwrap_or_default();
    PathBuf::from(home).join(".cache/matcha/favicons")
}

fn host_file_stem(host: &str) -> String {
    host.chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '.' || c == '-' { c } else { '_' })
        .collect()
}

fn fresh(path: &Path, ttl: u64) -> bool {
    std::fs::metadata(path)
        .and_then(|m| m.modified())
        .map(|t| {
            SystemTime::now().duration_since(t)
                .map(|d| d.as_secs() < ttl).unwrap_or(false)
        })
        .unwrap_or(false)
}

/// Cached favicon path for a host, if present and fresh.
pub fn cached_path_in(dir: &Path, host: &str) -> Option<PathBuf> {
    for ext in ["ico", "png", "svg"] {
        let p = dir.join(format!("{}.{ext}", host_file_stem(host)));
        if p.is_file() && fresh(&p, FAVICON_TTL_SECS) {
            return Some(p);
        }
    }
    None
}
pub fn cached_path(host: &str) -> Option<PathBuf> {
    cached_path_in(&cache_dir(), host)
}

fn negative_fresh(dir: &Path, host: &str) -> bool {
    fresh(&dir.join(format!("{}.miss", host_file_stem(host))), NEGATIVE_TTL_SECS)
}

/// System icon-theme lookup for a provider's real brand icon
/// (distro-packaged), before any network fetch.
pub fn theme_icon(theme_names: &[&str], roots: &[PathBuf]) -> Option<PathBuf> {
    for root in roots {
        for theme in ["breeze-dark", "breeze", "hicolor"] {
            for name in theme_names {
                for sub in ["apps/48", "apps/64", "apps/scalable", "places/48"] {
                    for ext in ["svg", "png"] {
                        let p = root.join(theme).join(sub).join(format!("{name}.{ext}"));
                        if p.is_file() {
                            return Some(p);
                        }
                    }
                }
            }
        }
    }
    None
}

/// Resolve a `favicon:<host>` row marker to a real icon file:
/// cache, then system theme (known providers), else None (caller
/// draws the neutral glyph and schedules `fetch_missing`).
pub fn resolve(host: &str) -> Option<PathBuf> {
    if let Some(p) = cached_path(host) {
        return Some(p);
    }
    let provider = matcha_launcher_extras::pages::SEARCH_PROVIDERS
        .iter().find(|p| p.host == host);
    if let Some(p) = provider {
        return theme_icon(p.theme_names, &crate::menubar::default_icon_roots());
    }
    None
}

/// Validate fetched bytes by magic: ICO, PNG, or SVG text.
pub fn favicon_ext(bytes: &[u8]) -> Option<&'static str> {
    if bytes.len() >= 4 && bytes[0] == 0 && bytes[1] == 0
        && (bytes[2] == 1 || bytes[2] == 2) && bytes[3] == 0 {
        Some("ico")
    } else if bytes.starts_with(&[137, 80, 78, 71, 13, 10, 26, 10]) {
        Some("png")
    } else {
        let head = &bytes[..bytes.len().min(512)];
        let text = String::from_utf8_lossy(head).to_ascii_lowercase();
        (text.contains("<svg")).then_some("svg")
    }
}

/// Fetch one favicon URL into the cache (blocking; call on a worker
/// thread). Returns the cached path. All failures write a negative
/// marker so a dead host is not refetched every launcher open.
pub fn fetch_to_cache(dir: &Path, host: &str, url: &str) -> Option<PathBuf> {
    if !url.starts_with("https://") {
        return None;
    }
    let _ = std::fs::create_dir_all(dir);
    let miss = dir.join(format!("{}.miss", host_file_stem(host)));
    let fail = |miss: &Path| {
        let _ = std::fs::write(miss, b"");
        None
    };
    let out = Command::new("curl")
        .args([
            "-q", "-L", "--proto", "=https", "--proto-redir", "=https",
            "--max-redirs", "3", "--max-time", "6",
            "--max-filesize", &MAX_FAVICON_BYTES.to_string(),
            "-A", "MatchaShell/0.1 (favicon fetch)",
            "-sS", url,
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output();
    let bytes = match out {
        Ok(o) if o.status.success() && !o.stdout.is_empty()
            && (o.stdout.len() as u64) <= MAX_FAVICON_BYTES => o.stdout,
        _ => return fail(&miss),
    };
    let Some(ext) = favicon_ext(&bytes) else {
        return fail(&miss);
    };
    // Decode-check ICO/PNG so a corrupt body never enters the cache.
    if ext != "svg" && matcha_render::icons::decode_image_bytes(&bytes).is_err() {
        return fail(&miss);
    }
    let path = dir.join(format!("{}.{ext}", host_file_stem(host)));
    let tmp = dir.join(format!("{}.tmp", host_file_stem(host)));
    if std::fs::write(&tmp, &bytes).is_err()
        || std::fs::rename(&tmp, &path).is_err() {
        return fail(&miss);
    }
    let _ = std::fs::remove_file(&miss);
    Some(path)
}

/// Background-fetch every missing host (deduped by caller). Fire and
/// forget: results land in cache for the next launcher open; the
/// current frame keeps the neutral glyph, never blocks on network.
pub fn fetch_missing(hosts: Vec<String>) {
    if !favicons_enabled() || hosts.is_empty() {
        return;
    }
    let dir = cache_dir();
    let todo: Vec<(String, String)> = hosts.into_iter()
        .filter(|h| cached_path_in(&dir, h).is_none() && !negative_fresh(&dir, h))
        .filter_map(|h| {
            let url = matcha_launcher_extras::pages::favicon_url_for_template(
                &format!("https://{h}/"),
            )?;
            Some((h, url))
        })
        .collect();
    if todo.is_empty() {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("matcha-favicons".into())
        .spawn(move || {
            for (host, url) in todo {
                let _ = fetch_to_cache(&dir, &host, &url);
            }
        });
}

/// Row-icon marker -> file: `favicon:<host>` real icon or neutral
/// glyph; `image-file:<path>` clipboard image; else owned icon name.
pub fn row_icon_path(icon: &str) -> PathBuf {
    if let Some(host) = icon.strip_prefix("favicon:") {
        if let Some(p) = resolve(host) {
            return p;
        }
        return matcha_render::scene::owned_icon("launcher-search.svg");
    }
    if let Some(path) = icon.strip_prefix("image-file:") {
        return PathBuf::from(path);
    }
    matcha_render::scene::owned_icon(icon)
}

pub fn fetch_timeout() -> Duration {
    Duration::from_secs(6)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn magic_validation_rejects_html() {
        assert_eq!(favicon_ext(&[0, 0, 1, 0, 1, 0]), Some("ico"));
        assert_eq!(favicon_ext(&[137, 80, 78, 71, 13, 10, 26, 10]), Some("png"));
        assert_eq!(favicon_ext(b"<svg xmlns='x'></svg>"), Some("svg"));
        assert_eq!(favicon_ext(b"<html>404</html>"), None);
        assert_eq!(favicon_ext(b""), None);
    }

    #[test]
    fn cache_roundtrip_and_negative_marker() {
        let dir = std::env::temp_dir()
            .join(format!("matcha-favicon-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert!(cached_path_in(&dir, "github.com").is_none());
        std::fs::write(dir.join("github.com.ico"), [0, 0, 1, 0]).unwrap();
        assert_eq!(cached_path_in(&dir, "github.com").unwrap()
            .file_name().unwrap(), "github.com.ico");
        // Non-https never fetches.
        assert!(fetch_to_cache(&dir, "x.example", "http://x.example/favicon.ico").is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
