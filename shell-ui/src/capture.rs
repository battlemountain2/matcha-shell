//! Screenshot capture + clipboard image engine (shell-ui side).
//!
//! Capture runs `grim` (wlr-screencopy; Umbriel/Hyprland family) with
//! `-g` geometry for region/window, `slurp` only as a fallback region
//! picker when the in-shell overlay is unavailable, and `wl-copy
//! --type image/png` for clipboard delivery. Missing tools are an
//! honest error naming the tool, never a fake success.
//!
//! Clipboard images live as files under
//! `$XDG_CACHE_HOME/matcha/clipboard/` (0700 dir, 0600 files); the
//! daemon history stores path/mime/dims/bytes only.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime};
use surfaces_core::screenshot::{CaptureMode, CaptureOptions, Region};

pub fn tool_available(name: &str) -> bool {
    std::env::var_os("PATH")
        .map(|paths| std::env::split_paths(&paths).any(|d| d.join(name).is_file()))
        .unwrap_or(false)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CapturePlan {
    pub grim_args: Vec<String>,
    pub save_path: Option<PathBuf>,
    pub copy: bool,
}

/// Pure plan: exact grim argv for mode/destination. Window mode
/// needs a geometry (from the compositor); without one it is an
/// honest error, not a full-screen shot in disguise.
pub fn plan(
    opts: &CaptureOptions,
    region: Option<Region>,
    window: Option<Region>,
    save_path: PathBuf,
) -> Result<CapturePlan, String> {
    let mut args: Vec<String> = Vec::new();
    if opts.include_cursor {
        args.push("-c".into());
    }
    match opts.mode {
        CaptureMode::FullScreen => {}
        CaptureMode::Region => {
            let r = region.ok_or("Select a region first")?;
            args.push("-g".into());
            args.push(r.geometry());
        }
        CaptureMode::Window => {
            let r = window.ok_or(
                "Window geometry unavailable from compositor; use Region")?;
            args.push("-g".into());
            args.push(r.geometry());
        }
    }
    let save = opts.destination.saves().then_some(save_path);
    // grim writes to the save path, or stdout when copy-only.
    match &save {
        Some(p) => args.push(p.to_string_lossy().into_owned()),
        None => args.push("-".into()),
    }
    Ok(CapturePlan {
        grim_args: args,
        save_path: save,
        copy: opts.destination.copies(),
    })
}

pub fn screenshots_dir() -> PathBuf {
    if let Ok(x) = std::env::var("MATCHA_SCREENSHOT_DIR") {
        if !x.is_empty() {
            return PathBuf::from(x);
        }
    }
    let home = std::env::var("HOME").unwrap_or_default();
    // xdg-user-dir PICTURES when available, else ~/Pictures/Screenshots.
    if let Ok(out) = Command::new("xdg-user-dir").arg("PICTURES").output() {
        if out.status.success() {
            let p = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if p.starts_with('/') {
                return PathBuf::from(p).join("Screenshots");
            }
        }
    }
    PathBuf::from(home).join("Pictures/Screenshots")
}

pub fn save_path_now(dir: &Path) -> PathBuf {
    let secs = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| d.as_secs()).unwrap_or(0);
    dir.join(format!("Screenshot-{secs}.png"))
}

#[derive(Clone, Debug)]
pub struct CaptureOutcome {
    pub saved: Option<PathBuf>,
    pub copied: bool,
    pub png_bytes: usize,
    pub w: u32,
    pub h: u32,
}

/// Run a plan: delay, grim, optional wl-copy, PNG validation.
/// Copy+Save copies from the saved file so both are identical.
pub fn run(plan: &CapturePlan, delay_secs: u32) -> Result<CaptureOutcome, String> {
    if !tool_available("grim") {
        return Err("grim not installed (screenshot capture unavailable)".into());
    }
    if plan.copy && !tool_available("wl-copy") {
        return Err("wl-copy not installed (clipboard copy unavailable)".into());
    }
    if delay_secs > 0 {
        std::thread::sleep(Duration::from_secs(delay_secs as u64));
    }
    if let Some(p) = &plan.save_path {
        if let Some(parent) = p.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("create {}: {e}", parent.display()))?;
        }
    }
    let out = Command::new("grim")
        .args(&plan.grim_args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .map_err(|e| format!("grim: {e}"))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(format!("grim failed: {}", err.trim().chars().take(160).collect::<String>()));
    }
    let png: Vec<u8> = match &plan.save_path {
        Some(p) => std::fs::read(p)
            .map_err(|e| format!("read {}: {e}", p.display()))?,
        None => out.stdout,
    };
    let (w, h) = png_dimensions(&png)
        .ok_or("grim output was not a PNG")?;
    let copied = if plan.copy {
        copy_image_bytes(&png, "image/png")?
    } else {
        false
    };
    Ok(CaptureOutcome {
        saved: plan.save_path.clone(),
        copied,
        png_bytes: png.len(),
        w,
        h,
    })
}

/// PNG IHDR dimensions without a full decode.
pub fn png_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() < 24 || !bytes.starts_with(&[137, 80, 78, 71, 13, 10, 26, 10]) {
        return None;
    }
    let w = u32::from_be_bytes(bytes[16..20].try_into().ok()?);
    let h = u32::from_be_bytes(bytes[20..24].try_into().ok()?);
    (w > 0 && h > 0).then_some((w, h))
}

/// wl-copy an image with an explicit MIME type (paste targets ask
/// for image/png; a bare wl-copy would offer it as text).
pub fn copy_image_bytes(bytes: &[u8], mime: &str) -> Result<bool, String> {
    copy_image_file_bytes(bytes, mime)
}
fn copy_image_file_bytes(bytes: &[u8], mime: &str) -> Result<bool, String> {
    let mut child = Command::new("wl-copy")
        .args(["--type", mime])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("wl-copy: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(bytes).map_err(|e| format!("wl-copy write: {e}"))?;
    }
    let ok = child.wait().map(|s| s.success()).unwrap_or(false);
    Ok(ok)
}

pub fn copy_image_file(path: &Path, mime: &str) -> Result<bool, String> {
    let bytes = std::fs::read(path)
        .map_err(|e| format!("read {}: {e}", path.display()))?;
    copy_image_bytes(&bytes, mime)
}

// ------------------------------------------------------ clipboard images

pub fn clipboard_cache_dir() -> PathBuf {
    if let Ok(x) = std::env::var("XDG_CACHE_HOME") {
        if !x.is_empty() {
            return PathBuf::from(x).join("matcha/clipboard");
        }
    }
    let home = std::env::var("HOME").unwrap_or_default();
    PathBuf::from(home).join(".cache/matcha/clipboard")
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredImage {
    pub path: PathBuf,
    pub mime: String,
    pub w: u32,
    pub h: u32,
    pub bytes: u64,
}

/// Store image bytes in the clipboard cache (0700/0600), content-
/// addressed so re-copying the same image dedupes to one file.
pub fn store_clipboard_image(bytes: &[u8], mime: &str) -> Result<StoredImage, String> {
    store_clipboard_image_in(&clipboard_cache_dir(), bytes, mime)
}
pub fn store_clipboard_image_in(
    dir: &Path,
    bytes: &[u8],
    mime: &str,
) -> Result<StoredImage, String> {
    let ext = match mime {
        "image/png" => "png",
        "image/jpeg" => "jpg",
        "image/webp" => "webp",
        _ => return Err(format!("unsupported clipboard image type {mime}")),
    };
    if bytes.is_empty() || bytes.len() > 25_000_000 {
        return Err("clipboard image size out of range".into());
    }
    let (w, h) = match mime {
        "image/png" => png_dimensions(bytes).ok_or("not a PNG")?,
        // JPEG/WebP dims are best-effort (0 = unknown in history).
        _ => (0, 0),
    };
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
    }
    // FNV-1a content address (dedupe only, not security).
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for b in bytes {
        hash ^= *b as u64;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    let path = dir.join(format!("clip-{hash:016x}.{ext}"));
    if !path.is_file() {
        let tmp = dir.join(format!("clip-{hash:016x}.tmp"));
        std::fs::write(&tmp, bytes).map_err(|e| e.to_string())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
        }
        std::fs::rename(&tmp, &path).map_err(|e| e.to_string())?;
    }
    Ok(StoredImage {
        path,
        mime: mime.to_string(),
        w,
        h,
        bytes: bytes.len() as u64,
    })
}

/// `wl-paste --list-types` parsed: preferred image MIME, if any.
pub fn preferred_image_mime(types: &[String]) -> Option<&'static str> {
    for want in ["image/png", "image/jpeg", "image/webp"] {
        if types.iter().any(|t| t.trim() == want) {
            return Some(want);
        }
    }
    None
}

fn run_bounded(program: &str, args: &[&str], max: usize, timeout: Duration)
    -> Option<Vec<u8>>
{
    let mut cmd = Command::new(program);
    cmd.args(args).stdout(Stdio::piped()).stderr(Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    let mut child = cmd.spawn().ok()?;
    let mut stdout = child.stdout.take()?;
    let (tx, rx) = std::sync::mpsc::channel::<Vec<u8>>();
    let reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stdout.by_ref().take((max + 1) as u64).read_to_end(&mut buf);
        let _ = tx.send(buf);
    });
    let deadline = Instant::now() + timeout;
    let bytes = loop {
        match rx.try_recv() {
            Ok(b) => break Some(b),
            Err(std::sync::mpsc::TryRecvError::Disconnected) => break None,
            Err(std::sync::mpsc::TryRecvError::Empty) => {
                if Instant::now() >= deadline {
                    #[cfg(unix)]
                    unsafe {
                        libc_kill_group(child.id());
                    }
                    let _ = child.kill();
                    let _ = child.wait();
                    drop(reader);
                    return None;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    }?;
    let status = child.wait().ok()?;
    let _ = reader.join();
    (status.success() && bytes.len() <= max).then_some(bytes)
}

#[cfg(unix)]
unsafe fn libc_kill_group(pid: u32) {
    // No libc dep in the lib crate path used here; shell-ui binary
    // links libc, the lib stays std-only. Child kill above suffices
    // for wl-paste (single process).
    let _ = pid;
}

/// Read an image off the system clipboard, if one is offered.
/// Returns (mime, bytes). Bounded at 25 MB / 2s.
pub fn read_clipboard_image() -> Option<(String, Vec<u8>)> {
    let types_out = run_bounded(
        "wl-paste", &["--list-types"], 8192, Duration::from_millis(500))?;
    let types: Vec<String> = String::from_utf8_lossy(&types_out)
        .lines().map(str::to_string).collect();
    let mime = preferred_image_mime(&types)?;
    let bytes = run_bounded(
        "wl-paste", &["--type", mime], 25_000_000, Duration::from_secs(2))?;
    (!bytes.is_empty()).then(|| (mime.to_string(), bytes))
}

/// Fallback region picker via slurp when the in-shell overlay is
/// not driving (e.g. daemon verb from a keybind without panel).
pub fn slurp_region() -> Result<Region, String> {
    if !tool_available("slurp") {
        return Err("slurp not installed (region picker unavailable)".into());
    }
    let out = Command::new("slurp")
        .output()
        .map_err(|e| format!("slurp: {e}"))?;
    if !out.status.success() {
        return Err("Region selection cancelled".into());
    }
    parse_geometry(&String::from_utf8_lossy(&out.stdout))
        .ok_or_else(|| "slurp returned no geometry".into())
}

pub fn parse_geometry(s: &str) -> Option<Region> {
    // "x,y wxh"
    let (xy, wh) = s.trim().split_once(' ')?;
    let (x, y) = xy.split_once(',')?;
    let (w, h) = wh.split_once('x')?;
    Some(Region {
        x: x.parse().ok()?,
        y: y.parse().ok()?,
        w: w.parse().ok()?,
        h: h.parse().ok()?,
    })
}


/// Focused-window geometry from `hyprctl clients -j` (Hyprland-family
/// compositors incl. Umbriel if it keeps the IPC). None when the tool
/// or a focused window is absent: Window mode then errors honestly.
pub fn focused_window_geometry() -> Option<Region> {
    let out = Command::new("hyprctl").args(["clients", "-j"]).output().ok()?;
    if !out.status.success() {
        return None;
    }
    parse_hyprctl_clients(&String::from_utf8_lossy(&out.stdout))
}

pub fn parse_hyprctl_clients(json: &str) -> Option<Region> {
    // Minimal field extraction (no JSON dep): find the object with
    // "focusHistoryID": 0, then its "at": [x, y], "size": [w, h].
    for obj in json.split("},{") {
        if !obj.contains("\"focusHistoryID\": 0") && !obj.contains("\"focusHistoryID\":0") {
            continue;
        }
        let pair = |key: &str| -> Option<(f32, f32)> {
            let start = obj.find(key)? + key.len();
            let rest = &obj[start..];
            let open = rest.find('[')?;
            let close = rest.find(']')?;
            let mut it = rest[open + 1..close].split(',');
            Some((it.next()?.trim().parse().ok()?, it.next()?.trim().parse().ok()?))
        };
        let (x, y) = pair("\"at\"")?;
        let (w, h) = pair("\"size\"")?;
        if w > 0.0 && h > 0.0 {
            return Some(Region { x, y, w, h });
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use surfaces_core::screenshot::CaptureDestination;

    fn opts(mode: CaptureMode, dest: CaptureDestination) -> CaptureOptions {
        CaptureOptions { mode, destination: dest, delay_secs: 0, include_cursor: false }
    }

    #[test]
    fn plan_argv_truth_table() {
        let save = PathBuf::from("/tmp/Screenshot-1.png");
        let region = Region::from_drag(10.0, 20.0, 410.0, 320.0);
        let p = plan(&opts(CaptureMode::Region, CaptureDestination::CopyAndSave),
                     region, None, save.clone()).unwrap();
        assert_eq!(p.grim_args, ["-g", "10,20 400x300", "/tmp/Screenshot-1.png"]);
        assert!(p.copy && p.save_path.is_some());
        let p = plan(&opts(CaptureMode::FullScreen, CaptureDestination::Copy),
                     None, None, save.clone()).unwrap();
        assert_eq!(p.grim_args, ["-"]);
        assert!(p.save_path.is_none());
        // Window without geometry is honest, never fullscreen.
        assert!(plan(&opts(CaptureMode::Window, CaptureDestination::Save),
                     None, None, save.clone()).is_err());
        let p = plan(&opts(CaptureMode::Window, CaptureDestination::Save),
                     None, region, save).unwrap();
        assert_eq!(p.grim_args[1], "10,20 400x300");
        assert!(!p.copy);
    }

    #[test]
    fn hyprctl_focused_window_parse() {
        let json = r#"[{"at":[0,0],"size":[800,600],"focusHistoryID":1},{"at":[100,50],"size":[1024,768],"focusHistoryID":0}]"#;
        let r = parse_hyprctl_clients(json).unwrap();
        assert_eq!(r.geometry(), "100,50 1024x768");
        assert!(parse_hyprctl_clients("[]").is_none());
    }

    #[test]
    fn geometry_roundtrip_and_mime_preference() {
        let r = parse_geometry("100,50 800x600\n").unwrap();
        assert_eq!(r.geometry(), "100,50 800x600");
        assert!(parse_geometry("junk").is_none());
        let types = vec!["text/plain".into(), "image/jpeg".into(), "image/png".into()];
        assert_eq!(preferred_image_mime(&types), Some("image/png"));
        assert_eq!(preferred_image_mime(&["text/plain".into()]), None);
    }

    #[test]
    fn store_image_content_addressed_and_validated() {
        let dir = std::env::temp_dir()
            .join(format!("matcha-clip-img-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        // Minimal PNG header (IHDR dims only; store checks magic+dims).
        let mut png = vec![137, 80, 78, 71, 13, 10, 26, 10];
        png.extend_from_slice(&[0, 0, 0, 13]);
        png.extend_from_slice(b"IHDR");
        png.extend_from_slice(&640u32.to_be_bytes());
        png.extend_from_slice(&480u32.to_be_bytes());
        png.extend_from_slice(&[8, 6, 0, 0, 0]);
        let a = store_clipboard_image_in(&dir, &png, "image/png").unwrap();
        let b = store_clipboard_image_in(&dir, &png, "image/png").unwrap();
        assert_eq!(a.path, b.path, "same bytes dedupe");
        assert_eq!((a.w, a.h), (640, 480));
        assert!(store_clipboard_image_in(&dir, b"not png", "image/png").is_err());
        assert!(store_clipboard_image_in(&dir, &png, "text/plain").is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
