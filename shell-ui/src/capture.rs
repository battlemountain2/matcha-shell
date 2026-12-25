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

/// Reserve a unique screenshot path: timestamp + process counter,
/// created with O_EXCL (`create_new`) so two shots in the same
/// second never overwrite each other and a pre-planted symlink at
/// a candidate name is skipped, never followed by grim. The empty
/// placeholder is overwritten by grim; `run` removes it on failure.
/// If the directory cannot be created, the first candidate is
/// returned unreserved and `run` reports the real error.
pub fn save_path_now(dir: &Path) -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default();
    let start = COUNTER.fetch_add(1, Ordering::Relaxed);
    reserve_save_path(dir, now.as_secs(), now.subsec_millis(), start)
}

fn reserve_save_path(dir: &Path, secs: u64, millis: u32, start: u64) -> PathBuf {
    let candidate = |n: u64| {
        dir.join(format!("Screenshot-{secs}-{millis:03}-{n}.png"))
    };
    if std::fs::create_dir_all(dir).is_err() {
        return candidate(start);
    }
    for n in start..start.saturating_add(10_000) {
        let path = candidate(n);
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(_) => return path,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(_) => return path,
        }
    }
    candidate(start)
}

#[derive(Clone, Debug)]
pub struct CaptureOutcome {
    pub saved: Option<PathBuf>,
    pub copied: bool,
    /// Copy was requested and wl-copy failed, but the shot was
    /// saved (Copy+Save): caller must say so, not claim both.
    /// Copy-only failure is an `Err` from `run`, never this flag.
    pub copy_failed: bool,
    /// The exact grim PNG bytes. Copy-only history stores these,
    /// never a clipboard re-read (which could be someone else's
    /// later copy, or the stale image wl-copy failed to replace).
    pub png: Vec<u8>,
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
    run_with(plan, delay_secs, "grim", "wl-copy")
}

fn run_with(
    plan: &CapturePlan,
    delay_secs: u32,
    grim: &str,
    wl_copy: &str,
) -> Result<CaptureOutcome, String> {
    if delay_secs > 0 {
        std::thread::sleep(Duration::from_secs(delay_secs as u64));
    }
    if let Some(p) = &plan.save_path {
        if let Some(parent) = p.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("create {}: {e}", parent.display()))?;
        }
    }
    // On any failure after reserving the save path, remove the
    // placeholder/partial file so Pictures never gains empty shots.
    let fail = |msg: String| -> String {
        if let Some(p) = &plan.save_path {
            let _ = std::fs::remove_file(p);
        }
        msg
    };
    let out = Command::new(grim)
        .args(&plan.grim_args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .map_err(|e| fail(format!("grim: {e}")))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(fail(format!(
            "grim failed: {}",
            err.trim().chars().take(160).collect::<String>()
        )));
    }
    let png: Vec<u8> = match &plan.save_path {
        Some(p) => std::fs::read(p)
            .map_err(|e| fail(format!("read {}: {e}", p.display())))?,
        None => out.stdout,
    };
    let (w, h) = png_dimensions(&png)
        .ok_or_else(|| fail("grim output was not a PNG".into()))?;
    let mut copied = false;
    let mut copy_failed = false;
    if plan.copy {
        match copy_image_bytes_with(&png, "image/png", wl_copy) {
            Ok(true) => copied = true,
            Ok(false) | Err(_) if plan.save_path.is_none() => {
                // Copy-only: nothing was delivered. Error, never a
                // fake "captured" over whatever the clipboard held.
                return Err("wl-copy failed (screenshot not copied)".into());
            }
            Ok(false) => copy_failed = true,
            Err(e) => {
                copy_failed = true;
                eprintln!("screenshot copy failed, save kept: {e}");
            }
        }
    }
    Ok(CaptureOutcome {
        saved: plan.save_path.clone(),
        copied,
        copy_failed,
        png,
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

/// JPEG dimensions from the first SOF segment (no decode). Segment
/// walk skips APPn/DQT/DHT etc. by their length fields; SOS/EOI
/// before any SOF means no dimensions to report.
pub fn jpeg_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    if !bytes.starts_with(&[0xff, 0xd8]) {
        return None;
    }
    let mut i = 2usize;
    loop {
        // Markers are 0xFF + non-zero byte; 0xFF padding may repeat.
        if bytes.get(i) != Some(&0xff) {
            return None;
        }
        while bytes.get(i) == Some(&0xff) {
            i += 1;
        }
        let marker = *bytes.get(i)?;
        i += 1;
        match marker {
            // Standalone: TEM, RST0-7, SOI. EOI/SOS: no SOF seen.
            0x01 | 0xd0..=0xd8 => continue,
            0xd9 | 0xda => return None,
            _ => {}
        }
        let len = u16::from_be_bytes([
            *bytes.get(i)?,
            *bytes.get(i + 1)?,
        ]) as usize;
        if len < 2 || i + len > bytes.len() {
            return None;
        }
        // SOF0-15 except DHT (c4), JPG (c8), DAC (cc):
        // payload is precision(1), height(2), width(2).
        if (0xc0..=0xcf).contains(&marker)
            && !matches!(marker, 0xc4 | 0xc8 | 0xcc)
        {
            if len < 7 {
                return None;
            }
            let h = u16::from_be_bytes([bytes[i + 3], bytes[i + 4]]) as u32;
            let w = u16::from_be_bytes([bytes[i + 5], bytes[i + 6]]) as u32;
            return (w > 0 && h > 0).then_some((w, h));
        }
        i += len;
    }
}

/// WebP dimensions from the RIFF chunk header (no decode):
/// VP8X canvas size, VP8 lossy frame header, or VP8L bit-packed
/// 14-bit (width-1, height-1).
pub fn webp_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() < 21
        || !bytes.starts_with(b"RIFF")
        || &bytes[8..12] != b"WEBP"
    {
        return None;
    }
    let chunk = &bytes[12..16];
    let data = &bytes[20..];
    let le24 = |b: &[u8]| -> u32 {
        b[0] as u32 | (b[1] as u32) << 8 | (b[2] as u32) << 16
    };
    match chunk {
        b"VP8X" => {
            // flags(1) + reserved(3) + canvas w-1/h-1 (24-bit LE).
            if data.len() < 10 {
                return None;
            }
            Some((le24(&data[4..7]) + 1, le24(&data[7..10]) + 1))
        }
        b"VP8 " => {
            // Frame tag(3) + magic 9d 01 2a + scale/dims: 14-bit
            // width and height, each in a 16-bit LE field.
            if data.len() < 10 || data[3..6] != [0x9d, 0x01, 0x2a] {
                return None;
            }
            let w = u16::from_le_bytes([data[6], data[7]]) as u32 & 0x3fff;
            let h = u16::from_le_bytes([data[8], data[9]]) as u32 & 0x3fff;
            (w > 0 && h > 0).then_some((w, h))
        }
        b"VP8L" => {
            // Signature 0x2f, then 14 bits width-1, 14 bits height-1.
            if data.len() < 5 || data[0] != 0x2f {
                return None;
            }
            let bits = u32::from_le_bytes(data[1..5].try_into().ok()?);
            Some(((bits & 0x3fff) + 1, ((bits >> 14) & 0x3fff) + 1))
        }
        _ => None,
    }
}

/// Dimensions for any clipboard image MIME we accept.
pub fn image_dimensions(mime: &str, bytes: &[u8]) -> Option<(u32, u32)> {
    match mime {
        "image/png" => png_dimensions(bytes),
        "image/jpeg" => jpeg_dimensions(bytes),
        "image/webp" => webp_dimensions(bytes),
        _ => None,
    }
}

/// wl-copy an image with an explicit MIME type (paste targets ask
/// for image/png; a bare wl-copy would offer it as text).
pub fn copy_image_bytes(bytes: &[u8], mime: &str) -> Result<bool, String> {
    copy_image_bytes_with(bytes, mime, "wl-copy")
}
fn copy_image_bytes_with(
    bytes: &[u8],
    mime: &str,
    wl_copy: &str,
) -> Result<bool, String> {
    let mut child = Command::new(wl_copy)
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
    // Real dims for every accepted type: the daemon rejects 0x0,
    // so unknown dims must fail here, honestly, before history.
    let (w, h) = image_dimensions(mime, bytes)
        .ok_or_else(|| format!("not a valid {mime} image"))?;
    if w > 16384 || h > 16384 {
        return Err(format!("clipboard image {w}x{h} too large"));
    }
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

    fn unhex(s: &str) -> Vec<u8> {
        (0..s.len()).step_by(2)
            .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
            .collect()
    }
    // Real 8x4 red/blue fixtures (PIL-encoded), shared shape with
    // the shell-renderer decode tests.
    const JPEG_8X4: &str = concat!(
        "ffd8ffe000104a46494600010100000100010000ffdb0043000201010101010201010102020202020403020202020504",
        "040304060506060605060606070908060709070606080b08090a0a0a0a0a06080b0c0b0a0c090a0a0affdb0043010202",
        "02020202050303050a0706070a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a",
        "0a0a0a0a0a0a0a0a0a0a0a0a0a0affc00011080004000803012200021101031101ffc4001f0000010501010101010100",
        "000000000000000102030405060708090a0bffc400b5100002010303020403050504040000017d010203000411051221",
        "31410613516107227114328191a1082342b1c11552d1f02433627282090a161718191a25262728292a3435363738393a",
        "434445464748494a535455565758595a636465666768696a737475767778797a838485868788898a9293949596979899",
        "9aa2a3a4a5a6a7a8a9aab2b3b4b5b6b7b8b9bac2c3c4c5c6c7c8c9cad2d3d4d5d6d7d8d9dae1e2e3e4e5e6e7e8e9eaf1",
        "f2f3f4f5f6f7f8f9faffc4001f0100030101010101010101010000000000000102030405060708090a0bffc400b51100",
        "020102040403040705040400010277000102031104052131061241510761711322328108144291a1b1c109233352f015",
        "6272d10a162434e125f11718191a262728292a35363738393a434445464748494a535455565758595a63646566676869",
        "6a737475767778797a82838485868788898a92939495969798999aa2a3a4a5a6a7a8a9aab2b3b4b5b6b7b8b9bac2c3c4",
        "c5c6c7c8c9cad2d3d4d5d6d7d8d9dae2e3e4e5e6e7e8e9eaf2f3f4f5f6f7f8f9faffda000c03010002110311003f00f9",
        "8fc49ff2c7fe05fd28a28afec9fa3b7fc99ccb3fee37fea45523e937ff0027c336ff00b81ffa8d44ffd9");
    const WEBP_LOSSY_8X4: &str = concat!(
        "524946465c0000005745425056503820500000007003009d012a0800040000800825a80274ba01f801f8814a03f002bb",
        "ff700013761c8fc000fefd9ebd16277ff6daf5ac85dff5d1247735da6bfff5d13ffdfc8183aabcfe2b7f503075579ffc",
        "4e200000");
    const WEBP_LOSSLESS_8X4: &str =
        "5249464620000000574542505650384c140000002f07c000000f509433711f8576fea342e123fa1f";

    #[test]
    fn jpeg_webp_dimensions_and_store() {
        let jpeg = unhex(JPEG_8X4);
        assert_eq!(jpeg_dimensions(&jpeg), Some((8, 4)));
        assert_eq!(image_dimensions("image/jpeg", &jpeg), Some((8, 4)));
        assert_eq!(webp_dimensions(&unhex(WEBP_LOSSY_8X4)), Some((8, 4)));
        assert_eq!(webp_dimensions(&unhex(WEBP_LOSSLESS_8X4)), Some((8, 4)));
        // VP8X canvas: 640x480 stored minus one, 24-bit LE.
        let mut vp8x = b"RIFF\x16\0\0\0WEBPVP8X\x0a\0\0\0".to_vec();
        vp8x.extend_from_slice(&[0, 0, 0, 0, 0x7f, 0x02, 0, 0xdf, 0x01, 0]);
        assert_eq!(webp_dimensions(&vp8x), Some((640, 480)));
        // Truncated / wrong magic never reports dims.
        assert_eq!(jpeg_dimensions(&jpeg[..20]), None);
        assert_eq!(jpeg_dimensions(b"not a jpeg"), None);
        assert_eq!(webp_dimensions(b"RIFFxxxxWEBPVP8L"), None);
        // Store keeps real dims (daemon rejects 0x0) for both types.
        let dir = std::env::temp_dir()
            .join(format!("matcha-clip-jw-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let j = store_clipboard_image_in(&dir, &jpeg, "image/jpeg").unwrap();
        assert_eq!((j.w, j.h), (8, 4));
        assert!(j.path.to_string_lossy().ends_with(".jpg"));
        let w = store_clipboard_image_in(
            &dir, &unhex(WEBP_LOSSY_8X4), "image/webp").unwrap();
        assert_eq!((w.w, w.h), (8, 4));
        assert!(store_clipboard_image_in(&dir, b"junk", "image/jpeg").is_err());
        assert!(store_clipboard_image_in(&dir, b"junk", "image/webp").is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_path_reservation_unique_and_skips_symlink() {
        let dir = std::env::temp_dir()
            .join(format!("matcha-shot-name-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // Pre-planted symlink at the first candidate + existing file
        // at the second: both skipped, target never touched.
        let target = dir.join("victim.txt");
        std::fs::write(&target, "keep").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(
            &target, dir.join("Screenshot-100-005-0.png")).unwrap();
        std::fs::write(dir.join("Screenshot-100-005-1.png"), "old").unwrap();
        let p = reserve_save_path(&dir, 100, 5, 0);
        assert_eq!(p.file_name().unwrap(), "Screenshot-100-005-2.png");
        assert!(p.is_file() && !p.is_symlink());
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "keep");
        // Same-second second shot gets a fresh name.
        let q = reserve_save_path(&dir, 100, 5, 0);
        assert_ne!(p, q);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn copy_failure_is_error_copy_only_and_flagged_copy_save() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir()
            .join(format!("matcha-shot-run-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // Stub grim: writes a minimal PNG header to the save path
        // argument, or stdout for "-". Stub wl-copy: exits 1.
        let grim = dir.join("grim");
        std::fs::write(&grim, concat!(
            "#!/bin/sh\n",
            "for a in \"$@\"; do last=$a; done\n",
            "emit() { printf '\\211PNG\\r\\n\\032\\n\\000\\000\\000\\015IHDR",
            "\\000\\000\\000\\002\\000\\000\\000\\002\\010\\006\\000\\000\\000'; }\n",
            "if [ \"$last\" = \"-\" ]; then emit; else emit > \"$last\"; fi\n",
        )).unwrap();
        let wl_fail = dir.join("wl-copy-fail");
        std::fs::write(&wl_fail, "#!/bin/sh\ncat >/dev/null\nexit 1\n").unwrap();
        let wl_ok = dir.join("wl-copy-ok");
        std::fs::write(&wl_ok, "#!/bin/sh\ncat >/dev/null\nexit 0\n").unwrap();
        for f in [&grim, &wl_fail, &wl_ok] {
            std::fs::set_permissions(
                f, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let grim_s = grim.to_string_lossy().into_owned();
        let fail_s = wl_fail.to_string_lossy().into_owned();
        let ok_s = wl_ok.to_string_lossy().into_owned();

        // Copy-only + wl-copy exit 1: Err, no fake success.
        let plan_copy = plan(
            &opts(CaptureMode::FullScreen, CaptureDestination::Copy),
            None, None, dir.join("unused.png")).unwrap();
        let err = run_with(&plan_copy, 0, &grim_s, &fail_s).unwrap_err();
        assert!(err.contains("wl-copy failed"), "{err}");

        // Copy-only success keeps the exact grim bytes for history.
        let out = run_with(&plan_copy, 0, &grim_s, &ok_s).unwrap();
        assert!(out.copied && !out.copy_failed && out.saved.is_none());
        assert_eq!((out.w, out.h), (2, 2));
        assert_eq!(png_dimensions(&out.png), Some((2, 2)));

        // Copy+Save + wl-copy exit 1: saved, copy_failed flagged.
        let save = reserve_save_path(&dir, 100, 5, 0);
        let plan_both = plan(
            &opts(CaptureMode::FullScreen, CaptureDestination::CopyAndSave),
            None, None, save.clone()).unwrap();
        let out = run_with(&plan_both, 0, &grim_s, &fail_s).unwrap();
        assert!(!out.copied && out.copy_failed);
        assert_eq!(out.saved.as_deref(), Some(save.as_path()));
        assert!(save.is_file() && std::fs::metadata(&save).unwrap().len() > 0);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
