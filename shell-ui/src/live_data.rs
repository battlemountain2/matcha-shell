//! Live launcher data: usage frecency, calendar (local ICS + private
//! ICS URL with 0600 storage & redacted status), weather (Open-Meteo
//! + cache), media (MPRIS via playerctl), battery. Honest states
//! everywhere: unknown is `None`/labeled, never a fabricated value.
//! Network calls are opt-in Private ICS URL (user-configured secret
//! URL, stored 0600, never logged) and opt-out-able Open-Meteo weather
//! (coordinates only, no account).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn home() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_default())
}
fn xdg(var: &str, fallback: &str) -> PathBuf {
    match std::env::var(var) {
        Ok(v) if !v.is_empty() => PathBuf::from(v),
        _ => home().join(fallback),
    }
}

/// Atomic write, private from creation: the temp file is created
/// `0600` (never world-readable, even briefly) under an unpredictable
/// name in the target directory, then renamed over the target. An
/// existing parent directory's permissions are never touched; only a
/// directory we create gets `0700`.
pub fn write_private(path: &Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    let dir = path.parent().filter(|d| !d.as_os_str().is_empty());
    if let Some(dir) = dir {
        if !dir.exists() {
            std::fs::create_dir_all(dir)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
            }
        }
    }
    let parent = dir.map(|d| d.to_path_buf()).unwrap_or_else(|| PathBuf::from("."));
    let stem = path.file_name().map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "matcha".into());
    // Unpredictable temp name; create_new so a pre-planted symlink or
    // file at a guessed path is never followed or truncated.
    let mut last_err = None;
    for attempt in 0..16u32 {
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos()).unwrap_or(0);
        let tmp = parent.join(format!(
            ".{stem}.tmp-{}-{nonce:x}-{attempt}", std::process::id()));
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        match opts.open(&tmp) {
            Ok(mut f) => {
                let res = f.write_all(text.as_bytes())
                    .and_then(|()| f.sync_all())
                    .and_then(|()| std::fs::rename(&tmp, path));
                if res.is_err() {
                    let _ = std::fs::remove_file(&tmp);
                }
                return res;
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                last_err = Some(e);
                continue;
            }
            Err(e) => return Err(e),
        }
    }
    Err(last_err.unwrap_or_else(|| std::io::Error::new(
        std::io::ErrorKind::AlreadyExists, "temp file collision")))
}

// ------------------------------------------------------------- usage
/// Frecency usage tracking. Privacy: stable app/command ids, launch
/// counts, and last-used Unix timestamps only (never query text,
/// clipboard, snippet bodies, or calc expressions), stored locally in
/// `$XDG_STATE_HOME/matcha/usage.txt` created 0600, never synced by
/// Matcha, capped + pruned, pause/clear supported from Mod+K.
/// Decay: boost = min(count,20)*3 + recency(30/20/10/0 by age in days),
/// so usage breaks ties but never buries an exact match.
#[derive(Clone, Debug, PartialEq)]
pub struct UsageStore {
    pub enabled: bool,
    entries: HashMap<String, (u32, i64)>, // id -> (count, last unix)
}
impl Default for UsageStore {
    fn default() -> Self {
        Self { enabled: true, entries: HashMap::new() }
    }
}
pub const USAGE_HEADER: &str = "# matcha usage v1 (local only: ids, counts, last-used timestamps; no query text)";
pub const USAGE_MAX_ENTRIES: usize = 200;
pub const USAGE_MAX_AGE_DAYS: i64 = 90;

impl UsageStore {
    pub fn path() -> PathBuf {
        if let Ok(p) = std::env::var("MATCHA_USAGE_PATH") {
            if !p.is_empty() {
                return PathBuf::from(p);
            }
        }
        xdg("XDG_STATE_HOME", ".local/state").join("matcha/usage.txt")
    }
    pub fn load() -> Self {
        std::fs::read_to_string(Self::path())
            .map(|t| Self::parse(&t))
            .unwrap_or_default()
    }
    pub fn save(&self) -> std::io::Result<()> {
        write_private(&Self::path(), &self.serialize())
    }
    pub fn parse(text: &str) -> Self {
        let mut store = UsageStore::default();
        for line in text.lines() {
            let mut parts = line.split('\t');
            match (parts.next(), parts.next(), parts.next(), parts.next()) {
                (Some("enabled"), Some(v), _, _) => store.enabled = v == "1",
                (Some("entry"), Some(id), Some(count), Some(last)) => {
                    if let (Ok(c), Ok(l)) = (count.parse(), last.parse()) {
                        store.entries.insert(unescape(id), (c, l));
                    }
                }
                _ => {}
            }
        }
        store
    }
    pub fn serialize(&self) -> String {
        let mut out = format!("{USAGE_HEADER}\nenabled\t{}\n", u8::from(self.enabled));
        let mut ids: Vec<&String> = self.entries.keys().collect();
        ids.sort();
        for id in ids {
            let (c, l) = self.entries[id];
            out.push_str(&format!("entry\t{}\t{c}\t{l}\n", escape(id)));
        }
        out
    }
    pub fn record(&mut self, id: &str, now: i64) {
        if !self.enabled || id.is_empty() {
            return;
        }
        let e = self.entries.entry(id.to_string()).or_insert((0, now));
        e.0 = e.0.saturating_add(1);
        e.1 = now;
        self.prune(now, None);
    }
    pub fn boost(&self, id: &str, now: i64) -> i32 {
        if !self.enabled {
            return 0;
        }
        match self.entries.get(id) {
            None => 0,
            Some(&(count, last)) => {
                let age_days = ((now - last).max(0)) / 86_400;
                let recency = if age_days == 0 {
                    30
                } else if age_days <= 7 {
                    20
                } else if age_days <= 30 {
                    10
                } else {
                    0
                };
                (count.min(20) as i32) * 3 + recency
            }
        }
    }
    /// Ids by frecency desc (for Suggestions when favorites are thin).
    pub fn top_ids(&self, now: i64, limit: usize) -> Vec<String> {
        let mut ids: Vec<(&String, i32)> =
            self.entries.keys().map(|id| (id, self.boost(id, now))).collect();
        ids.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
        ids.into_iter().take(limit).map(|(id, _)| id.clone()).collect()
    }
    pub fn prune(&mut self, now: i64, installed: Option<&[String]>) {
        self.entries.retain(|id, &mut (_, last)| {
            (now - last) <= USAGE_MAX_AGE_DAYS * 86_400
                && installed.map(|list| list.iter().any(|i| i == id)).unwrap_or(true)
        });
        if self.entries.len() > USAGE_MAX_ENTRIES {
            let keep: Vec<String> = self.top_ids(now, USAGE_MAX_ENTRIES);
            self.entries.retain(|id, _| keep.contains(id));
        }
    }
    pub fn clear(&mut self) {
        self.entries.clear();
    }
    pub fn len(&self) -> usize {
        self.entries.len()
    }
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}
fn escape(s: &str) -> String {
    s.replace('%', "%25").replace('\t', "%09").replace('\n', "%0A")
}
fn unescape(s: &str) -> String {
    s.replace("%0A", "\n").replace("%09", "\t").replace("%25", "%")
}

// ------------------------------------------------------------- dates
pub fn days_from_civil(y: i32, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y } as i64;
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = ((m + 9) % 12) as i64;
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}
pub fn civil_from_days(z: i64) -> (i32, u32, u32) {
    let z = z + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    ((if m <= 2 { y + 1 } else { y }) as i32, m, d)
}
pub const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];
pub const WEEKDAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
pub fn weekday_of(days: i64) -> usize {
    ((days + 4).rem_euclid(7)) as usize // 1970-01-01 Thursday
}
pub fn fmt_time(min: u32) -> String {
    let (h, m) = (min / 60, min % 60);
    let (h12, ap) = match h {
        0 => (12, "AM"),
        1..=11 => (h, "AM"),
        12 => (12, "PM"),
        _ => (h - 12, "PM"),
    };
    format!("{h12}:{m:02} {ap}")
}

// ------------------------------------------------------------- calendar
#[derive(Clone, Debug, PartialEq)]
pub struct CalEvent {
    pub id: String,
    pub title: String,
    pub start_days: i64,
    pub start_min: Option<u32>, // None = all day
    pub duration_min: u32,
    pub source: String,
    pub location: String,
}
impl CalEvent {
    /// Still ahead (or ongoing) at `now_min` on `today_days`. Timed
    /// events that already ended today are elapsed, not upcoming;
    /// all-day events count through their day.
    pub fn is_upcoming(&self, today_days: i64, now_min: u32) -> bool {
        match self.start_min {
            None => self.start_days >= today_days,
            Some(min) => {
                let end = self.start_days * 1440 + min as i64
                    + self.duration_min.max(1) as i64;
                end > today_days * 1440 + now_min as i64
            }
        }
    }
    pub fn when_label(&self, today_days: i64) -> String {
        let delta = self.start_days - today_days;
        let (_, m, d) = civil_from_days(self.start_days);
        let day = match delta {
            0 => "Today".to_string(),
            1 => "Tomorrow".to_string(),
            _ => format!(
                "{} {} {}",
                WEEKDAYS[weekday_of(self.start_days)],
                MONTHS[(m - 1) as usize],
                d
            ),
        };
        match self.start_min {
            Some(min) => format!("{day} {}", fmt_time(min)),
            None => format!("{day} · All day"),
        }
    }
}

pub fn calendar_dir() -> PathBuf {
    if let Ok(p) = std::env::var("MATCHA_CALENDAR_DIR") {
        if !p.is_empty() {
            return PathBuf::from(p);
        }
    }
    xdg("XDG_CONFIG_HOME", ".config").join("matcha/calendar")
}

pub const MAX_ICS_LINES: usize = 50_000;
pub const MAX_ICS_LINE_BYTES: usize = 8 * 1024;
pub const MAX_ICS_VEVENTS: usize = 10_000;
pub const MAX_ICS_FIELDS_PER_EVENT: usize = 128;
pub const MAX_ICS_EVENTS: usize = 4_000;

fn truncate_utf8_bytes(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

fn push_bounded_utf8(dst: &mut String, src: &str, max_bytes: usize) {
    let rem = max_bytes.saturating_sub(dst.len());
    if rem == 0 {
        return;
    }
    dst.push_str(truncate_utf8_bytes(src, rem));
}

/// Parse one ICS text, expanding simple RRULEs inside [from, to] days.
/// Floating and TZID times are read as local wall time (documented
/// limit); UTC (`Z`) times are converted with the local UTC offset
/// supplied by the caller so tests stay deterministic.
pub fn parse_ics(
    text: &str,
    source: &str,
    from_days: i64,
    to_days: i64,
    utc_offset_min: i32,
) -> Vec<CalEvent> {
    parse_ics_bounded(text, source, from_days, to_days, utc_offset_min, MAX_ICS_EVENTS)
}

/// Bounded ICS parser: streams continuation-line unfolding, enforces line,
/// byte, field, VEVENT, and aggregate event caps, ignores stray END:VEVENT
/// lines, and clears per-event state on every END:VEVENT.
pub fn parse_ics_bounded(
    text: &str,
    source: &str,
    from_days: i64,
    to_days: i64,
    utc_offset_min: i32,
    max_events: usize,
) -> Vec<CalEvent> {
    if max_events == 0 {
        return Vec::new();
    }
    let mut events = Vec::new();
    let mut cur: HashMap<String, String> = HashMap::new();
    let mut in_event = false;
    let mut vevent_count = 0usize;
    let mut pending = String::new();
    let mut have_pending = false;

    let process_line = |line: &str,
                            events: &mut Vec<CalEvent>,
                            cur: &mut HashMap<String, String>,
                            in_event: &mut bool,
                            vevent_count: &mut usize|
     -> bool {
        if events.len() >= max_events {
            return false;
        }
        if line == "BEGIN:VEVENT" {
            if *vevent_count >= MAX_ICS_VEVENTS {
                *in_event = false;
                cur.clear();
                return false;
            }
            *vevent_count += 1;
            *in_event = true;
            cur.clear();
            return true;
        }
        if line == "END:VEVENT" {
            if !*in_event {
                cur.clear();
                return true;
            }
            *in_event = false;
            let remaining = max_events.saturating_sub(events.len());
            if remaining > 0 {
                if let Some(mut evs) =
                    event_from_fields(cur, source, from_days, to_days, utc_offset_min, remaining)
                {
                    if evs.len() > remaining {
                        evs.truncate(remaining);
                    }
                    events.append(&mut evs);
                }
            }
            cur.clear();
            return events.len() < max_events;
        }
        if !*in_event {
            return true;
        }
        // NAME;PARAM=...:value
        if let Some((name_params, value)) = line.split_once(':') {
            let name = name_params.split(';').next().unwrap_or("").to_ascii_uppercase();
            if name == "EXDATE" {
                if cur.contains_key(&name) {
                    if let Some(v) = cur.get_mut(&name) {
                        if v.len() < MAX_ICS_LINE_BYTES {
                            v.push('\n');
                            push_bounded_utf8(v, value, MAX_ICS_LINE_BYTES);
                        }
                    }
                } else if cur.len() < MAX_ICS_FIELDS_PER_EVENT {
                    cur.insert(name, truncate_utf8_bytes(value, MAX_ICS_LINE_BYTES).to_string());
                }
            } else if cur.len() < MAX_ICS_FIELDS_PER_EVENT && !cur.contains_key(&name) {
                cur.insert(name, truncate_utf8_bytes(value, MAX_ICS_LINE_BYTES).to_string());
            }
        }
        true
    };

    for raw in text.lines().take(MAX_ICS_LINES) {
        if raw.starts_with(' ') || raw.starts_with('\t') {
            if have_pending {
                // Both ' ' and '\t' are 1-byte ASCII.
                let cont = raw.get(1..).unwrap_or("").trim_end();
                push_bounded_utf8(&mut pending, cont, MAX_ICS_LINE_BYTES);
            }
            continue;
        }
        if have_pending {
            if !process_line(&pending, &mut events, &mut cur, &mut in_event, &mut vevent_count) {
                have_pending = false;
                break;
            }
            pending.clear();
        }
        push_bounded_utf8(&mut pending, raw.trim_end(), MAX_ICS_LINE_BYTES);
        have_pending = true;
    }
    if have_pending && events.len() < max_events {
        let _ = process_line(&pending, &mut events, &mut cur, &mut in_event, &mut vevent_count);
    }
    events.sort_by_key(|e| (e.start_days, e.start_min.unwrap_or(0)));
    events.truncate(max_events);
    events
}

fn parse_ascii_digits(bytes: &[u8]) -> Option<u32> {
    if bytes.is_empty() || !bytes.iter().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let mut val = 0u32;
    for &b in bytes {
        val = val.checked_mul(10)?.checked_add((b - b'0') as u32)?;
    }
    Some(val)
}

fn parse_ics_datetime(v: &str, utc_offset_min: i32) -> Option<(i64, Option<u32>)> {
    let v = v.trim();
    let vb = v.as_bytes();
    // YYYYMMDD (all day)
    if vb.len() == 8 {
        let y = parse_ascii_digits(&vb[0..4])? as i32;
        let m = parse_ascii_digits(&vb[4..6])?;
        let d = parse_ascii_digits(&vb[6..8])?;
        if !(1..=9999).contains(&y) || !(1..=12).contains(&m) || d < 1 || d > days_in_month(y, m) {
            return None;
        }
        return Some((days_from_civil(y, m, d), None));
    }
    // YYYYMMDDTHHMMSS[Z]
    let utc = vb.ends_with(b"Z");
    let core = if utc { &vb[..vb.len() - 1] } else { vb };
    if core.len() < 15 || core.get(8) != Some(&b'T') {
        return None;
    }
    let y = parse_ascii_digits(&core[0..4])? as i32;
    let mo = parse_ascii_digits(&core[4..6])?;
    let d = parse_ascii_digits(&core[6..8])?;
    let h = parse_ascii_digits(&core[9..11])? as i32;
    let mi = parse_ascii_digits(&core[11..13])? as i32;
    let sec = parse_ascii_digits(&core[13..15])? as i32;
    if !(1..=9999).contains(&y)
        || !(1..=12).contains(&mo)
        || d < 1
        || d > days_in_month(y, mo)
        || !(0..=23).contains(&h)
        || !(0..=59).contains(&mi)
        || !(0..=60).contains(&sec)
    {
        return None;
    }
    let mut days = days_from_civil(y, mo, d);
    let mut min = h * 60 + mi;
    if utc {
        min += utc_offset_min;
        days += (min.div_euclid(1440)) as i64;
        min = min.rem_euclid(1440);
    }
    Some((days, Some(min as u32)))
}

fn event_from_fields(
    f: &HashMap<String, String>,
    source: &str,
    from_days: i64,
    to_days: i64,
    utc_offset_min: i32,
    max_out: usize,
) -> Option<Vec<CalEvent>> {
    if max_out == 0 {
        return None;
    }
    let title = f.get("SUMMARY").map(|s| unescape_ics(s)).filter(|s| !s.is_empty())?;
    let (start_days, start_min) = parse_ics_datetime(f.get("DTSTART")?, utc_offset_min)?;
    let duration_min = f
        .get("DTEND")
        .and_then(|v| parse_ics_datetime(v, utc_offset_min))
        .map(|(ed, em)| {
            let end = ed.saturating_mul(1440).saturating_add(em.unwrap_or(0) as i64);
            let start = start_days.saturating_mul(1440).saturating_add(start_min.unwrap_or(0) as i64);
            end.saturating_sub(start).clamp(0, 7 * 1440) as u32
        })
        .unwrap_or(if start_min.is_none() { 1440 } else { 60 });
    let base_id = f.get("UID").cloned().unwrap_or_else(|| format!("{title}-{start_days}"));
    let location = f.get("LOCATION").map(|s| unescape_ics(s)).unwrap_or_default();
    let mk = |days: i64| CalEvent {
        id: format!("{base_id}@{days}"),
        title: title.clone(),
        start_days: days,
        start_min,
        duration_min,
        source: source.to_string(),
        location: location.clone(),
    };
    // RRULE expansion with real calendar arithmetic (monthly keeps
    // day-of-month, yearly keeps month/day; invalid dates like
    // Jan 31 -> Feb or Feb 29 in common years are skipped, never
    // drifted to a nearby invented date). Unsupported RRULE parts
    // fall back to the DTSTART occurrence only.
    let mut days_list = vec![start_days];
    if let Some(rrule) = f.get("RRULE") {
        days_list = expand_rrule(
            rrule, start_days, start_min, from_days, to_days, utc_offset_min, max_out);
    }
    if let Some(ex) = f.get("EXDATE") {
        let excluded: std::collections::HashSet<i64> = ex
            .split(['\n', ','])
            .filter_map(|v| parse_ics_datetime(v.trim(), utc_offset_min))
            .map(|(d, _)| d)
            .collect();
        days_list.retain(|d| !excluded.contains(d));
    }
    Some(
        days_list
            .into_iter()
            .filter(|d| *d >= from_days && *d <= to_days)
            .take(max_out)
            .map(mk)
            .collect(),
    )
}

fn days_in_month(y: i32, m: u32) -> u32 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 { 29 } else { 28 },
        _ => 30,
    }
}

/// Expand an RRULE to occurrence days inside `[from_days, to_days]`.
/// COUNT/UNTIL are honored from DTSTART even when the series began
/// long before the window (iteration is capped, not occurrence-count
/// capped, so an old daily series still reaches today). Supported:
/// FREQ=DAILY/WEEKLY/MONTHLY/YEARLY, INTERVAL, COUNT, UNTIL, weekly
/// BYDAY, monthly BYDAY (incl. ordinals like 2TU / -1FR) and
/// BYMONTHDAY. Anything else yields only DTSTART.
fn expand_rrule(
    rrule: &str,
    start_days: i64,
    start_min: Option<u32>,
    from_days: i64,
    to_days: i64,
    utc_offset_min: i32,
    max_out: usize,
) -> Vec<i64> {
    let cap = max_out.min(366);
    if cap == 0 {
        return Vec::new();
    }
    let mut freq = "";
    let mut interval: i64 = 1;
    let mut count: Option<i64> = None;
    let mut until: Option<(i64, Option<u32>)> = None;
    let mut byday: Vec<(Option<i32>, usize)> = Vec::new(); // (ordinal, Sun=0)
    let mut bymonthday: Vec<i32> = Vec::new();
    let mut unsupported = false;
    for part in rrule.split(';') {
        let Some((k, v)) = part.split_once('=') else { continue };
        match k.trim().to_ascii_uppercase().as_str() {
            "FREQ" => freq = v.trim(),
            "INTERVAL" => interval = v.trim().parse().unwrap_or(1).clamp(1, 10_000),
            "COUNT" => count = v.trim().parse().ok(),
            "UNTIL" => until = parse_ics_datetime(v.trim(), utc_offset_min),
            "BYDAY" | "BYWEEKDAY" => {
                for tok in v.split(',') {
                    let tok = tok.trim();
                    if !tok.is_ascii() || tok.len() < 2 {
                        unsupported = true;
                        continue;
                    }
                    let tok = tok.to_ascii_uppercase();
                    let (num, wd) = tok.split_at(tok.len() - 2);
                    let weekday = match wd {
                        "SU" => 0, "MO" => 1, "TU" => 2, "WE" => 3,
                        "TH" => 4, "FR" => 5, "SA" => 6,
                        _ => { unsupported = true; continue; }
                    };
                    let ordinal = if num.is_empty() { None }
                        else { match num.parse::<i32>() {
                            Ok(n) if n != 0 => Some(n),
                            _ => { unsupported = true; continue; }
                        } };
                    byday.push((ordinal, weekday));
                }
            }
            "BYMONTHDAY" => {
                for tok in v.split(',') {
                    match tok.trim().parse::<i32>() {
                        Ok(n) if n != 0 && (-31..=31).contains(&n) => bymonthday.push(n),
                        _ => unsupported = true,
                    }
                }
            }
            "WKST" => {} // week anchor only; Sunday anchor below
            _ => unsupported = true,
        }
    }
    // BYDAY ordinals only make sense monthly; BYMONTHDAY only monthly
    // (or yearly same-month, which plain yearly already covers when it
    // matches DTSTART's day).
    let (sy, sm, sd) = civil_from_days(start_days);
    match freq {
        "DAILY" if bymonthday.is_empty() && byday.iter().all(|(o, _)| o.is_none()) => {}
        "WEEKLY" if bymonthday.is_empty() && byday.iter().all(|(o, _)| o.is_none()) => {}
        "MONTHLY" => {}
        "YEARLY" if byday.is_empty()
            && (bymonthday.is_empty() || bymonthday == [sd as i32]) => {}
        _ => unsupported = true,
    }
    if unsupported {
        return vec![start_days];
    }
    let mut out: Vec<i64> = Vec::new();
    let mut generated: i64 = 0;
    // Returns false when the series is exhausted (COUNT/UNTIL/window/cap).
    let mut emit = |d: i64, out: &mut Vec<i64>| -> bool {
        if d < start_days {
            return true;
        }
        if let Some((ud, umin)) = until {
            let past = match (umin, start_min) {
                (Some(um), Some(sm)) => {
                    d.saturating_mul(1440).saturating_add(sm as i64)
                        > ud.saturating_mul(1440).saturating_add(um as i64)
                }
                _ => d > ud,
            };
            if past {
                return false;
            }
        }
        generated += 1;
        if let Some(c) = count {
            if generated > c {
                return false;
            }
        }
        if d > to_days || out.len() >= cap {
            return false;
        }
        if d >= from_days {
            out.push(d);
        }
        out.len() < cap
    };
    const MAX_STEPS: i64 = 250_000;
    match freq {
        "DAILY" => {
            let mut d = start_days;
            let mut steps = 0;
            while steps < MAX_STEPS {
                steps += 1;
                if byday.is_empty() || byday.iter().any(|(_, w)| *w == weekday_of(d)) {
                    if !emit(d, &mut out) { break; }
                } else if d > to_days {
                    break;
                }
                d = match d.checked_add(interval) {
                    Some(nd) => nd,
                    None => break,
                };
            }
        }
        "WEEKLY" => {
            let mut wds: Vec<usize> = if byday.is_empty() {
                vec![weekday_of(start_days)]
            } else {
                byday.iter().map(|(_, w)| *w).collect()
            };
            wds.sort_unstable();
            wds.dedup();
            let mut week = start_days - weekday_of(start_days) as i64;
            let mut steps = 0;
            'weeks: while steps < MAX_STEPS {
                steps += 1;
                if week > to_days { break; }
                for wd in &wds {
                    if !emit(week + *wd as i64, &mut out) { break 'weeks; }
                }
                week = match week.checked_add(interval.saturating_mul(7)) {
                    Some(nw) => nw,
                    None => break,
                };
            }
        }
        "MONTHLY" => {
            let mut idx = sy as i64 * 12 + (sm as i64 - 1);
            let mut steps = 0;
            'months: while steps < MAX_STEPS {
                steps += 1;
                let (y, m) = ((idx.div_euclid(12)) as i32, (idx.rem_euclid(12) + 1) as u32);
                if y > 9999 || days_from_civil(y, m, 1) > to_days { break; }
                let dim = days_in_month(y, m);
                let mut cand: Vec<u32> = Vec::new();
                if !bymonthday.is_empty() {
                    for n in &bymonthday {
                        let day = if *n > 0 { *n as u32 }
                            else { (dim as i32 + n + 1).max(0) as u32 };
                        if (1..=dim).contains(&day) { cand.push(day); }
                    }
                } else if !byday.is_empty() {
                    for (ord, wd) in &byday {
                        let matches: Vec<u32> = (1..=dim)
                            .filter(|d| weekday_of(days_from_civil(y, m, *d)) == *wd)
                            .collect();
                        match ord {
                            None => cand.extend(matches),
                            Some(n) if *n > 0 => {
                                if let Some(d) = matches.get((*n - 1) as usize) {
                                    cand.push(*d);
                                }
                            }
                            Some(n) => {
                                if let Some(d) = matches.iter().rev()
                                    .nth((-n - 1) as usize) {
                                    cand.push(*d);
                                }
                            }
                        }
                    }
                } else if sd <= dim {
                    cand.push(sd);
                }
                cand.sort_unstable();
                cand.dedup();
                for day in cand {
                    if !emit(days_from_civil(y, m, day), &mut out) {
                        break 'months;
                    }
                }
                idx = match idx.checked_add(interval) {
                    Some(ni) => ni,
                    None => break,
                };
            }
        }
        "YEARLY" => {
            let mut y = sy;
            let mut steps = 0;
            while steps < MAX_STEPS {
                steps += 1;
                if y > 9999 || days_from_civil(y, sm, 1) > to_days { break; }
                if sd <= days_in_month(y, sm) {
                    if !emit(days_from_civil(y, sm, sd), &mut out) { break; }
                }
                y = match y.checked_add(interval as i32) {
                    Some(ny) if ny <= 9999 => ny,
                    _ => break,
                };
            }
        }
        _ => return vec![start_days],
    }
    out.sort_unstable();
    out.dedup();
    out
}
fn unescape_ics(s: &str) -> String {
    s.replace("\\n", " ").replace("\\,", ",").replace("\\;", ";").replace("\\\\", "\\")
}

/// Result of a calendar scan/refresh: malformed local files are failed
/// imports, never silently counted as an empty calendar source.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CalendarLoad {
    pub events: Vec<CalEvent>,
    /// Local files that parsed as a VCALENDAR (possibly with zero events).
    pub valid_files: usize,
    /// Local files present but unreadable, oversized, or not a VCALENDAR.
    pub invalid_files: usize,
    /// Honest, redacted state of the Private ICS URL source.
    pub private_state: PrivateIcsState,
    /// True when the Private ICS URL source contributed a valid cache (fresh or stale).
    pub private_has_source: bool,
    /// True when the Private ICS URL cache is stale or last refresh failed with cache.
    pub private_stale: bool,
    /// Number of parsed events originating from the Private ICS URL source.
    pub private_event_count: usize,
}
impl CalendarLoad {
    pub fn has_source(&self) -> bool {
        self.valid_files > 0 || self.private_has_source
    }
}

/// A file counts as a calendar only if it actually is one: a readable
/// text file with no VCALENDAR wrapper is a failed import.
pub fn is_valid_ics(text: &str) -> bool {
    let mut begin = false;
    for line in text.lines() {
        let l = line.trim();
        if l.eq_ignore_ascii_case("BEGIN:VCALENDAR") {
            begin = true;
        } else if l.eq_ignore_ascii_case("END:VCALENDAR") && begin {
            return true;
        }
    }
    false
}

/// Load every `*.ics` in the calendar dir. Bounded in aggregate
/// (files, per-file and total bytes, events) so a hostile or huge
/// import cannot stall the shell; callers run this off the UI thread.
pub fn load_local_calendar(
    today_days: i64,
    horizon_days: i64,
    utc_offset_min: i32,
) -> CalendarLoad {
    const MAX_FILES: usize = 32;
    const MAX_FILE_BYTES: u64 = 5_000_000;
    const MAX_TOTAL_BYTES: u64 = 10_000_000;
    let dir = calendar_dir();
    let mut load = CalendarLoad::default();
    let mut paths: Vec<PathBuf> = Vec::new();
    if let Ok(p) = std::env::var("MATCHA_ICS_PATH") {
        if !p.is_empty() {
            paths.push(PathBuf::from(p));
        }
    }
    if let Ok(rd) = std::fs::read_dir(&dir) {
        for e in rd.flatten() {
            let p = e.path();
            if p.extension().map(|x| x == "ics").unwrap_or(false) {
                paths.push(p);
            }
        }
    }
    paths.sort();
    paths.dedup();
    let mut total_bytes: u64 = 0;
    for p in paths.into_iter().take(MAX_FILES) {
        let size = std::fs::metadata(&p).map(|m| m.len()).unwrap_or(u64::MAX);
        total_bytes = total_bytes.saturating_add(size.min(MAX_FILE_BYTES));
        if size > MAX_FILE_BYTES || total_bytes > MAX_TOTAL_BYTES {
            load.invalid_files += 1;
            continue;
        }
        match std::fs::read_to_string(&p) {
            Ok(text) if is_valid_ics(&text) => {
                load.valid_files += 1;
                let remaining = MAX_ICS_EVENTS.saturating_sub(load.events.len());
                if remaining > 0 {
                    let name = p.file_stem().map(|s| s.to_string_lossy().into_owned())
                        .unwrap_or_else(|| "Local ICS".into());
                    load.events.extend(parse_ics_bounded(
                        &text,
                        &format!("ICS \u{b7} {name}"),
                        today_days - 31,
                        today_days + horizon_days,
                        utc_offset_min,
                        remaining,
                    ));
                }
            }
            _ => load.invalid_files += 1,
        }
    }
    load.events.sort_by_key(|e| (e.start_days, e.start_min.unwrap_or(0)));
    load.events.truncate(MAX_ICS_EVENTS);
    load
}

// --------------------------------------------------------- Private ICS
pub const PRIVATE_ICS_MAX_BYTES: usize = 5_000_000;
pub const PRIVATE_ICS_MAX_HEADER_BYTES: usize = 64 * 1024;
pub const PRIVATE_ICS_TIMEOUT_SECS: u64 = 8;
pub const PRIVATE_ICS_MAX_REDIRECTS: u32 = 3;
pub const PRIVATE_ICS_CACHE_TTL_SECS: i64 = 15 * 60;
pub const PRIVATE_ICS_MAX_URL_LEN: usize = 2048;
pub const PRIVATE_ICS_CACHE_HEADER: &str = "# matcha-private-ics-v2";
pub const PRIVATE_ICS_SOURCE_LABEL: &str = "Private ICS";

/// Minimal pure-Rust SHA-256 (FIPS 180-4) returning 64 lowercase hex chars.
/// Used to bind cached private calendars to their source URL without ever
/// storing the URL itself or pulling an extra crate.
pub fn sha256_hex(data: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
        0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
        0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
        0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
        0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
        0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
        0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a,
        0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
    ];
    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut msg = Vec::with_capacity(((data.len() + 9 + 63) / 64) * 64);
    msg.extend_from_slice(data);
    msg.push(0x80);
    while (msg.len() % 64) != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());
    let mut w = [0u32; 64];
    for chunk in msg.chunks_exact(64) {
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                chunk[i * 4], chunk[i * 4 + 1], chunk[i * 4 + 2], chunk[i * 4 + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = hh.wrapping_add(s1).wrapping_add(ch).wrapping_add(K[i]).wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(64);
    for word in h {
        for byte in word.to_be_bytes() {
            out.push(HEX[(byte >> 4) as usize] as char);
            out.push(HEX[(byte & 0x0f) as usize] as char);
        }
    }
    out
}

fn is_valid_sha256_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Redacted error codes for Private ICS URL validation, storage, cache,
/// and fetch. Never holds a URL, host, path, query token, HTTP status
/// line, body snippet, or raw curl/OS error text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PrivateIcsError {
    EmptyUrl,
    InvalidUrl,
    InsecureScheme,
    MissingHost,
    UserInfoDisallowed,
    UrlTooLong,
    ControlChars,
    UnsafeHost,
    InsecurePermissions,
    NotConfigured,
    StorageFailed,
    FetchFailed,
    Timeout,
    TooLarge,
    TooManyRedirects,
    UnsafeRedirect,
    InvalidCalendar,
}
impl PrivateIcsError {
    pub fn redacted_label(self) -> &'static str {
        match self {
            PrivateIcsError::EmptyUrl => "No URL entered",
            PrivateIcsError::InvalidUrl => "Invalid calendar URL",
            PrivateIcsError::InsecureScheme => "URL must use https:// or webcal://",
            PrivateIcsError::MissingHost => "URL is missing a host",
            PrivateIcsError::UserInfoDisallowed => "URL must not include credentials",
            PrivateIcsError::UrlTooLong => "URL exceeds maximum length",
            PrivateIcsError::ControlChars => "URL contains invalid characters",
            PrivateIcsError::UnsafeHost => "URL host is not allowed",
            PrivateIcsError::InsecurePermissions => "Stored URL file must be 0600",
            PrivateIcsError::NotConfigured => "Not configured",
            PrivateIcsError::StorageFailed => "Could not access stored URL",
            PrivateIcsError::FetchFailed => "Refresh failed",
            PrivateIcsError::Timeout => "Refresh timed out",
            PrivateIcsError::TooLarge => "Feed exceeded size limit",
            PrivateIcsError::TooManyRedirects => "Too many redirects",
            PrivateIcsError::UnsafeRedirect => "Redirect blocked (requires safe https://)",
            PrivateIcsError::InvalidCalendar => "Response is not a valid calendar",
        }
    }
    fn code(self) -> &'static str {
        match self {
            PrivateIcsError::EmptyUrl => "empty_url",
            PrivateIcsError::InvalidUrl => "invalid_url",
            PrivateIcsError::InsecureScheme => "insecure_scheme",
            PrivateIcsError::MissingHost => "missing_host",
            PrivateIcsError::UserInfoDisallowed => "userinfo_disallowed",
            PrivateIcsError::UrlTooLong => "url_too_long",
            PrivateIcsError::ControlChars => "control_chars",
            PrivateIcsError::UnsafeHost => "unsafe_host",
            PrivateIcsError::InsecurePermissions => "insecure_permissions",
            PrivateIcsError::NotConfigured => "not_configured",
            PrivateIcsError::StorageFailed => "storage_failed",
            PrivateIcsError::FetchFailed => "fetch_failed",
            PrivateIcsError::Timeout => "timeout",
            PrivateIcsError::TooLarge => "too_large",
            PrivateIcsError::TooManyRedirects => "too_many_redirects",
            PrivateIcsError::UnsafeRedirect => "unsafe_redirect",
            PrivateIcsError::InvalidCalendar => "invalid_calendar",
        }
    }
    fn from_code(s: &str) -> Option<Self> {
        Some(match s {
            "empty_url" => PrivateIcsError::EmptyUrl,
            "invalid_url" => PrivateIcsError::InvalidUrl,
            "insecure_scheme" => PrivateIcsError::InsecureScheme,
            "missing_host" => PrivateIcsError::MissingHost,
            "userinfo_disallowed" => PrivateIcsError::UserInfoDisallowed,
            "url_too_long" => PrivateIcsError::UrlTooLong,
            "control_chars" => PrivateIcsError::ControlChars,
            "unsafe_host" => PrivateIcsError::UnsafeHost,
            "insecure_permissions" => PrivateIcsError::InsecurePermissions,
            "not_configured" => PrivateIcsError::NotConfigured,
            "storage_failed" => PrivateIcsError::StorageFailed,
            "fetch_failed" => PrivateIcsError::FetchFailed,
            "timeout" => PrivateIcsError::Timeout,
            "too_large" => PrivateIcsError::TooLarge,
            "too_many_redirects" => PrivateIcsError::TooManyRedirects,
            "unsafe_redirect" => PrivateIcsError::UnsafeRedirect,
            "invalid_calendar" => PrivateIcsError::InvalidCalendar,
            _ => return None,
        })
    }
}
impl std::fmt::Display for PrivateIcsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.redacted_label())
    }
}

/// Validated secret ICS URL (normalized to `https://`). Debug and Display
/// always emit `"[redacted]"` so accidental formatting never leaks it.
#[derive(Clone, PartialEq, Eq)]
pub struct PrivateIcsUrl(String);

impl PrivateIcsUrl {
    pub fn as_str(&self) -> &str {
        &self.0
    }
    /// Non-reversible domain-separated SHA-256 hex digest identifying
    /// this source URL for cache binding without persisting the URL.
    pub fn source_hash(&self) -> String {
        let mut buf = Vec::with_capacity(self.0.len() + 32);
        buf.extend_from_slice(b"matcha-private-ics-url-v1\0");
        buf.extend_from_slice(self.0.as_bytes());
        sha256_hex(&buf)
    }
    /// Return `(host_without_brackets, port, is_ip_literal)`.
    pub fn authority_host_port(&self) -> Option<(String, u16, bool)> {
        let rest = self.0.strip_prefix("https://")?;
        let auth_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        let authority = &rest[..auth_end];
        if authority.starts_with('[') {
            let end = authority.find(']')?;
            let host = &authority[1..end];
            let after = &authority[end + 1..];
            let port = if after.is_empty() {
                443
            } else {
                after.strip_prefix(':')?.parse::<u16>().ok()?
            };
            Some((host.to_string(), port, true))
        } else if let Some((host, port_str)) = authority.split_once(':') {
            let port = port_str.parse::<u16>().ok()?;
            let is_ip = host.parse::<std::net::Ipv4Addr>().is_ok();
            Some((host.to_string(), port, is_ip))
        } else {
            let is_ip = authority.parse::<std::net::Ipv4Addr>().is_ok();
            Some((authority.to_string(), 443, is_ip))
        }
    }
}
impl std::fmt::Debug for PrivateIcsUrl {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PrivateIcsUrl(\"[redacted]\")")
    }
}
impl std::fmt::Display for PrivateIcsUrl {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("[redacted]")
    }
}

/// Redacted state of the Private ICS URL source.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum PrivateIcsState {
    #[default]
    NotConfigured,
    ConfiguredNotSynced,
    Synced { fetched_unix: i64, stale: bool },
    Error { error: PrivateIcsError, cached_fetched_unix: Option<i64> },
}

fn format_cache_age(fetched_unix: i64, now: i64) -> String {
    if fetched_unix <= 0 || now < fetched_unix {
        return "age unknown".to_string();
    }
    let age = now - fetched_unix;
    if age < 60 {
        "just now".to_string()
    } else if age < 3600 {
        format!("{}m", age / 60)
    } else if age < 86_400 {
        format!("{}h", age / 3600)
    } else {
        format!("{}d", age / 86_400)
    }
}

impl PrivateIcsState {
    /// Honest, strictly redacted status string suitable for Sources tab,
    /// Settings subtitles, and status bars. Never contains a URL, host,
    /// path, query string, HTTP status, or raw error text.
    pub fn label(&self, now: i64) -> String {
        match self {
            PrivateIcsState::NotConfigured => "Not configured".into(),
            PrivateIcsState::ConfiguredNotSynced => {
                "Configured (redacted) \u{b7} awaiting refresh".into()
            }
            PrivateIcsState::Synced { fetched_unix, stale } => {
                let age = format_cache_age(*fetched_unix, now);
                if *stale {
                    format!("Connected (redacted) \u{b7} Stale \u{b7} {age} old")
                } else if age == "just now" {
                    "Connected (redacted) \u{b7} Updated just now".into()
                } else {
                    format!("Connected (redacted) \u{b7} Updated {age} ago")
                }
            }
            PrivateIcsState::Error { error, cached_fetched_unix: Some(ts) } => {
                let age = format_cache_age(*ts, now);
                format!(
                    "Connected (redacted) \u{b7} Stale \u{b7} {} (cached {age} old)",
                    error.redacted_label()
                )
            }
            PrivateIcsState::Error { error: PrivateIcsError::InsecurePermissions, cached_fetched_unix: None } => {
                "Unavailable \u{b7} URL file must be 0600".into()
            }
            PrivateIcsState::Error { error, cached_fetched_unix: None } => {
                format!("Configured (redacted) \u{b7} {}", error.redacted_label())
            }
        }
    }
    /// Short label for the Calendar month header.
    pub fn short_label(&self, now: i64) -> Option<String> {
        match self {
            PrivateIcsState::NotConfigured => None,
            PrivateIcsState::ConfiguredNotSynced => Some("Private ICS \u{b7} awaiting refresh".into()),
            PrivateIcsState::Synced { fetched_unix, stale } => {
                let age = format_cache_age(*fetched_unix, now);
                if *stale {
                    Some(format!("Private ICS \u{b7} Stale ({age})"))
                } else if age == "just now" {
                    Some("Private ICS \u{b7} Live".into())
                } else {
                    Some(format!("Private ICS \u{b7} {age} ago"))
                }
            }
            PrivateIcsState::Error { cached_fetched_unix: Some(ts), .. } => {
                let age = format_cache_age(*ts, now);
                Some(format!("Private ICS \u{b7} Stale ({age})"))
            }
            PrivateIcsState::Error { error, cached_fetched_unix: None } => {
                Some(format!("Private ICS \u{b7} {}", error.redacted_label()))
            }
        }
    }
    /// True only when a valid calendar cache is actually available.
    pub fn is_source(&self) -> bool {
        matches!(
            self,
            PrivateIcsState::Synced { .. }
                | PrivateIcsState::Error { cached_fetched_unix: Some(_), .. }
        )
    }
    pub fn is_stale(&self) -> bool {
        matches!(
            self,
            PrivateIcsState::Synced { stale: true, .. }
                | PrivateIcsState::Error { cached_fetched_unix: Some(_), .. }
        )
    }
}

pub fn private_ics_instructions() -> &'static str {
    "Paste a private https:// or webcal:// ICS URL (stored 0600, redacted, never logged). \
     Local .ics files also work in ~/.config/matcha/calendar/."
}

pub fn private_ics_url_path() -> PathBuf {
    if let Ok(p) = std::env::var("MATCHA_PRIVATE_ICS_URL_PATH") {
        if !p.is_empty() {
            return PathBuf::from(p);
        }
    }
    xdg("XDG_CONFIG_HOME", ".config").join("matcha/private-calendar-url.txt")
}

pub fn private_ics_cache_path() -> PathBuf {
    if let Ok(p) = std::env::var("MATCHA_PRIVATE_ICS_CACHE_PATH") {
        if !p.is_empty() {
            return PathBuf::from(p);
        }
    }
    xdg("XDG_CACHE_HOME", ".cache").join("matcha/private-calendar.ics")
}

fn is_disallowed_ipv4(ip: std::net::Ipv4Addr) -> bool {
    let o = ip.octets();
    ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_unspecified()
        || ip.is_broadcast()
        || ip.is_multicast()
        || o[0] == 0
        // CGNAT 100.64.0.0/10
        || (o[0] == 100 && (64..=127).contains(&o[1]))
        // Benchmarking 198.18.0.0/15
        || (o[0] == 198 && (18..=19).contains(&o[1]))
        // Reserved 240.0.0.0/4
        || o[0] >= 240
}

fn is_disallowed_ipv6(ip: std::net::Ipv6Addr) -> bool {
    if let Some(v4) = ip.to_ipv4_mapped() {
        return is_disallowed_ipv4(v4);
    }
    let segs = ip.segments();
    let seg0 = segs[0];
    // Deprecated IPv4-compatible ::a.b.c.d (other than :: and ::1)
    if segs[..6] == [0; 6] && !ip.is_unspecified() && !ip.is_loopback() {
        return true;
    }
    // NAT64 well-known prefix 64:ff9b::/96 wrapping a disallowed IPv4
    if seg0 == 0x0064 && segs[1] == 0xff9b {
        let embedded = std::net::Ipv4Addr::from([
            (segs[6] >> 8) as u8, segs[6] as u8, (segs[7] >> 8) as u8, segs[7] as u8,
        ]);
        if is_disallowed_ipv4(embedded) {
            return true;
        }
    }
    ip.is_loopback()
        || ip.is_unspecified()
        || ip.is_multicast()
        // Unique local fc00::/7
        || (seg0 & 0xfe00) == 0xfc00
        // Link-local fe80::/10
        || (seg0 & 0xffc0) == 0xfe80
}

fn is_disallowed_ip(ip: std::net::IpAddr) -> bool {
    match ip {
        std::net::IpAddr::V4(v4) => is_disallowed_ipv4(v4),
        std::net::IpAddr::V6(v6) => is_disallowed_ipv6(v6),
    }
}

fn validate_host(host: &str) -> Result<(), PrivateIcsError> {
    if host.is_empty() {
        return Err(PrivateIcsError::MissingHost);
    }
    let lower = host.to_ascii_lowercase();
    if lower == "localhost"
        || lower.ends_with(".localhost")
        || lower.ends_with(".local")
        || lower.ends_with(".internal")
        || lower.ends_with(".home.arpa")
        || lower == "metadata.google.internal"
    {
        return Err(PrivateIcsError::UnsafeHost);
    }
    if host.starts_with('[') && host.ends_with(']') {
        let inner = &host[1..host.len() - 1];
        let ip = inner.parse::<std::net::Ipv6Addr>()
            .map_err(|_| PrivateIcsError::InvalidUrl)?;
        if is_disallowed_ipv6(ip) {
            return Err(PrivateIcsError::UnsafeHost);
        }
        return Ok(());
    }
    if let Ok(ip) = host.parse::<std::net::Ipv4Addr>() {
        if is_disallowed_ipv4(ip) {
            return Err(PrivateIcsError::UnsafeHost);
        }
        return Ok(());
    }
    // Hostname characters only (ASCII LDH + dots; no percent/space/backslash).
    if host.starts_with('.') || host.ends_with('.') || host.contains("..") {
        return Err(PrivateIcsError::InvalidUrl);
    }
    if !host.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.') {
        return Err(PrivateIcsError::InvalidUrl);
    }
    Ok(())
}

fn strip_ascii_prefix<'a>(s: &'a str, prefix: &[u8]) -> Option<&'a str> {
    let bytes = s.as_bytes();
    if bytes.len() >= prefix.len() && bytes[..prefix.len()].eq_ignore_ascii_case(prefix) {
        s.get(prefix.len()..)
    } else {
        None
    }
}

/// Validate and normalize a private ICS URL. Only `https://` is accepted;
/// `webcal://` and `webcals://` are upgraded to `https://`. Rejects
/// credentials (userinfo), control chars, whitespace, quotes/backslashes,
/// non-HTTPS schemes, invalid ports, localhost, and private/loopback/
/// link-local literal IP addresses.
pub fn validate_private_ics_url(raw: &str) -> Result<PrivateIcsUrl, PrivateIcsError> {
    let s = raw.trim();
    if s.is_empty() {
        return Err(PrivateIcsError::EmptyUrl);
    }
    if s.len() > PRIVATE_ICS_MAX_URL_LEN {
        return Err(PrivateIcsError::UrlTooLong);
    }
    if s.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(PrivateIcsError::ControlChars);
    }
    if s.contains('"') || s.contains('\\') {
        return Err(PrivateIcsError::InvalidUrl);
    }
    let rest = strip_ascii_prefix(s, b"https://")
        .or_else(|| strip_ascii_prefix(s, b"webcal://"))
        .or_else(|| strip_ascii_prefix(s, b"webcals://"))
        .ok_or(PrivateIcsError::InsecureScheme)?;
    let auth_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..auth_end];
    let suffix = &rest[auth_end..];
    if authority.is_empty() {
        return Err(PrivateIcsError::MissingHost);
    }
    if authority.contains('@') {
        return Err(PrivateIcsError::UserInfoDisallowed);
    }
    let (host, port_opt) = if authority.starts_with('[') {
        let end = authority.find(']').ok_or(PrivateIcsError::InvalidUrl)?;
        let h = &authority[..=end];
        let after = &authority[end + 1..];
        if after.is_empty() {
            (h, None)
        } else if let Some(p) = after.strip_prefix(':') {
            (h, Some(p))
        } else {
            return Err(PrivateIcsError::InvalidUrl);
        }
    } else if let Some((h, p)) = authority.split_once(':') {
        if p.contains(':') {
            return Err(PrivateIcsError::InvalidUrl);
        }
        (h, Some(p))
    } else {
        (authority, None)
    };
    validate_host(host)?;
    if let Some(port_str) = port_opt {
        if port_str.is_empty() || !port_str.bytes().all(|b| b.is_ascii_digit()) {
            return Err(PrivateIcsError::InvalidUrl);
        }
        let port: u16 = port_str.parse().map_err(|_| PrivateIcsError::InvalidUrl)?;
        if port == 0 {
            return Err(PrivateIcsError::InvalidUrl);
        }
    }
    Ok(PrivateIcsUrl(format!("https://{authority}{suffix}")))
}

/// Format curl `-K -` stdin config lines: URL, proxy bypass disable, and
/// per-hop DNS pinning (`resolve = "HOST:PORT:IP"`) so curl never performs
/// an unvalidated lookup or leaks host/token/IP in argv.
fn curl_config_lines(url: &PrivateIcsUrl, pinned_ip: Option<std::net::IpAddr>) -> String {
    let mut cfg = String::with_capacity(url.0.len() + 96);
    cfg.push_str("url = \"");
    for ch in url.0.chars() {
        match ch {
            '\\' => cfg.push_str("\\\\"),
            '"' => cfg.push_str("\\\""),
            _ => cfg.push(ch),
        }
    }
    cfg.push_str("\"\n");
    cfg.push_str("noproxy = \"*\"\n");
    if let Some(ip) = pinned_ip {
        if let Some((host, port, false)) = url.authority_host_port() {
            match ip {
                std::net::IpAddr::V4(v4) => {
                    cfg.push_str(&format!("resolve = \"{host}:{port}:{v4}\"\n"));
                }
                std::net::IpAddr::V6(v6) => {
                    cfg.push_str(&format!("resolve = \"{host}:{port}:[{v6}]\"\n"));
                }
            }
        }
    }
    cfg
}

/// Resolve a hostname with a bounded deadline via a detached thread so a
/// stalled DNS resolver cannot hang past the fetch timeout.
fn resolve_host_bounded(
    host: &str,
    port: u16,
    deadline: std::time::Instant,
) -> Result<Vec<std::net::IpAddr>, PrivateIcsError> {
    use std::net::ToSocketAddrs;
    let remaining = deadline.saturating_duration_since(std::time::Instant::now());
    if remaining.is_zero() {
        return Err(PrivateIcsError::Timeout);
    }
    let host_owned = host.to_string();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let res = (host_owned.as_str(), port)
            .to_socket_addrs()
            .map(|iter| iter.map(|sa| sa.ip()).collect::<Vec<_>>());
        let _ = tx.send(res);
    });
    match rx.recv_timeout(remaining) {
        Ok(Ok(addrs)) => Ok(addrs),
        Ok(Err(_)) => Err(PrivateIcsError::FetchFailed),
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => Err(PrivateIcsError::Timeout),
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => Err(PrivateIcsError::FetchFailed),
    }
}

/// Validate destination IP(s) for a single hop. For literal IPs, checks
/// safety directly without DNS lookup and returns `Ok(None)`. For
/// hostnames, resolves DNS, rejects the hop if ANY resolved address is
/// disallowed or empty, and returns the first approved IP to pin in curl.
fn resolve_and_pin_target<R>(
    url: &PrivateIcsUrl,
    deadline: std::time::Instant,
    resolver: &R,
    err_on_unsafe: PrivateIcsError,
) -> Result<Option<std::net::IpAddr>, PrivateIcsError>
where
    R: Fn(&str, u16, std::time::Instant) -> Result<Vec<std::net::IpAddr>, PrivateIcsError>,
{
    let (host, port, is_ip) = url.authority_host_port().ok_or(err_on_unsafe)?;
    if is_ip {
        let ip: std::net::IpAddr = host.parse().map_err(|_| err_on_unsafe)?;
        if is_disallowed_ip(ip) {
            return Err(err_on_unsafe);
        }
        return Ok(None);
    }
    let addrs = resolver(&host, port, deadline)?;
    if addrs.is_empty() {
        return Err(err_on_unsafe);
    }
    for &ip in &addrs {
        if is_disallowed_ip(ip) {
            return Err(err_on_unsafe);
        }
    }
    Ok(Some(addrs[0]))
}

/// Safely open and read a private regular file: atomic `O_NOFOLLOW |
/// O_CLOEXEC | O_NONBLOCK`, `fstat` ownership (`uid == geteuid()`),
/// strict `0600` mode check (`mode & 0o077 == 0`), and bounded read.
fn read_private_file_bounded(
    path: &Path,
    max_bytes: usize,
) -> Result<Option<String>, PrivateIcsError> {
    use std::io::Read;
    let mut opts = std::fs::OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK);
    }
    let f = match opts.open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(PrivateIcsError::StorageFailed),
    };
    let meta = f.metadata().map_err(|_| PrivateIcsError::StorageFailed)?;
    if !meta.file_type().is_file() {
        return Err(PrivateIcsError::StorageFailed);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        if meta.uid() != unsafe { libc::geteuid() } {
            return Err(PrivateIcsError::InsecurePermissions);
        }
        if meta.permissions().mode() & 0o077 != 0 {
            return Err(PrivateIcsError::InsecurePermissions);
        }
    }
    if meta.len() > max_bytes as u64 {
        return Err(PrivateIcsError::TooLarge);
    }
    let mut buf = Vec::new();
    f.take((max_bytes + 1) as u64)
        .read_to_end(&mut buf)
        .map_err(|_| PrivateIcsError::StorageFailed)?;
    if buf.len() > max_bytes {
        return Err(PrivateIcsError::TooLarge);
    }
    let text = String::from_utf8(buf).map_err(|_| PrivateIcsError::StorageFailed)?;
    Ok(Some(text))
}

fn private_ics_lock_path(url_path: &Path) -> PathBuf {
    let parent = url_path.parent().filter(|d| !d.as_os_str().is_empty());
    let stem = url_path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "private-calendar-url".into());
    let name = format!(".{stem}.lock");
    match parent {
        Some(dir) => dir.join(name),
        None => PathBuf::from(name),
    }
}

struct PrivateIcsLock {
    #[cfg(unix)]
    _file: std::fs::File,
}

#[cfg(unix)]
fn acquire_private_ics_lock(
    url_path: &Path,
    create_parent: bool,
) -> Result<Option<PrivateIcsLock>, PrivateIcsError> {
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
    use std::os::unix::io::AsRawFd;
    let lock_path = private_ics_lock_path(url_path);
    if let Some(dir) = lock_path.parent().filter(|d| !d.as_os_str().is_empty()) {
        if !dir.exists() {
            if !create_parent {
                return Ok(None);
            }
            std::fs::create_dir_all(dir).map_err(|_| PrivateIcsError::StorageFailed)?;
            let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
        }
    }
    let mut opts = std::fs::OpenOptions::new();
    opts.read(true).write(true).create(true);
    opts.mode(0o600);
    opts.custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC);
    let file = opts.open(&lock_path).map_err(|_| PrivateIcsError::StorageFailed)?;
    let meta = file.metadata().map_err(|_| PrivateIcsError::StorageFailed)?;
    if !meta.file_type().is_file() {
        return Err(PrivateIcsError::StorageFailed);
    }
    if meta.uid() != unsafe { libc::geteuid() } {
        return Err(PrivateIcsError::InsecurePermissions);
    }
    loop {
        let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) };
        if rc == 0 {
            break;
        }
        let err = std::io::Error::last_os_error();
        if err.kind() == std::io::ErrorKind::Interrupted {
            continue;
        }
        return Err(PrivateIcsError::StorageFailed);
    }
    Ok(Some(PrivateIcsLock { _file: file }))
}

#[cfg(not(unix))]
fn acquire_private_ics_lock(
    _url_path: &Path,
    _create_parent: bool,
) -> Result<Option<PrivateIcsLock>, PrivateIcsError> {
    Ok(Some(PrivateIcsLock {}))
}

fn remove_file_if_exists(path: &Path) -> Result<(), PrivateIcsError> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(_) => Err(PrivateIcsError::StorageFailed),
    }
}

/// Persist the validated private ICS URL atomically with `0600` mode,
/// invalidating the cache file FIRST when the URL changes so a partial
/// storage failure never leaves a new URL pointing at stale events.
pub fn save_private_ics_url(raw: &str) -> Result<PrivateIcsUrl, PrivateIcsError> {
    save_private_ics_url_with_cache_at(&private_ics_url_path(), &private_ics_cache_path(), raw)
}
pub fn save_private_ics_url_with_cache_at(
    url_path: &Path,
    cache_path: &Path,
    raw: &str,
) -> Result<PrivateIcsUrl, PrivateIcsError> {
    let url = validate_private_ics_url(raw)?;
    let new_hash = url.source_hash();
    let _lock = acquire_private_ics_lock(url_path, true)?;
    let unchanged = matches!(
        load_private_ics_url_at(url_path),
        Ok(Some(ref prev)) if prev.source_hash() == new_hash
    );
    if !unchanged {
        remove_file_if_exists(cache_path)?;
    }
    write_private(url_path, &format!("{}\n", url.as_str()))
        .map_err(|_| PrivateIcsError::StorageFailed)?;
    Ok(url)
}
pub fn save_private_ics_url_at(path: &Path, raw: &str) -> Result<PrivateIcsUrl, PrivateIcsError> {
    let url = validate_private_ics_url(raw)?;
    let _lock = acquire_private_ics_lock(path, true)?;
    write_private(path, &format!("{}\n", url.as_str()))
        .map_err(|_| PrivateIcsError::StorageFailed)?;
    Ok(url)
}

/// Load the stored private ICS URL. Uses `O_NOFOLLOW` and `fstat` to
/// refuse symlinks, non-regular files, wrong owner, and any file
/// readable/writable by group or others (`mode & 0o077 != 0`).
pub fn load_private_ics_url() -> Result<Option<PrivateIcsUrl>, PrivateIcsError> {
    load_private_ics_url_at(&private_ics_url_path())
}
pub fn load_private_ics_url_at(path: &Path) -> Result<Option<PrivateIcsUrl>, PrivateIcsError> {
    let text = match read_private_file_bounded(path, PRIVATE_ICS_MAX_URL_LEN + 16) {
        Ok(Some(t)) => t,
        Ok(None) => return Ok(None),
        Err(PrivateIcsError::TooLarge) => return Err(PrivateIcsError::UrlTooLong),
        Err(e) => return Err(e),
    };
    let url = validate_private_ics_url(&text)?;
    Ok(Some(url))
}

/// Remove the cached calendar file first, then the stored private ICS URL.
/// Always attempts both removals even on partial failure and coordinates
/// with save/refresh via the shared file lock.
pub fn clear_private_ics_url() -> Result<(), PrivateIcsError> {
    clear_private_ics_url_at(&private_ics_url_path(), &private_ics_cache_path())
}
pub fn clear_private_ics_url_at(url_path: &Path, cache_path: &Path) -> Result<(), PrivateIcsError> {
    let lock_res = acquire_private_ics_lock(url_path, false);
    let mut first_err: Option<PrivateIcsError> = lock_res.as_ref().err().copied();
    for p in [cache_path, url_path] {
        if let Err(err) = remove_file_if_exists(p) {
            if first_err.is_none() {
                first_err = Some(err);
            }
        }
    }
    drop(lock_res);
    match first_err {
        Some(err) => Err(err),
        None => Ok(()),
    }
}

/// Local cache of a fetched private ICS calendar. Stored `0600` with a
/// metadata header line binding it to a SHA-256 hash of the source URL;
/// never contains the source URL itself.
#[derive(Clone, Debug, PartialEq)]
pub struct PrivateIcsCache {
    pub fetched_unix: i64,
    pub source_hash: String,
    pub ics_text: String,
    pub last_error: Option<PrivateIcsError>,
}
impl PrivateIcsCache {
    pub fn is_fresh(&self, now: i64) -> bool {
        self.last_error.is_none()
            && self.fetched_unix > 0
            && now >= self.fetched_unix
            && (now - self.fetched_unix) < PRIVATE_ICS_CACHE_TTL_SECS
    }
    pub fn stale_label(&self, now: i64) -> String {
        let age = format_cache_age(self.fetched_unix, now);
        if self.is_fresh(now) {
            if age == "just now" {
                "Updated just now".into()
            } else {
                format!("Updated {age} ago")
            }
        } else {
            format!("Stale \u{b7} {age} old")
        }
    }
    pub fn serialize(&self) -> String {
        let err_code = self.last_error.map(|e| e.code()).unwrap_or("none");
        format!(
            "{PRIVATE_ICS_CACHE_HEADER}\tfetched={}\terr={err_code}\tsrc={}\n{}",
            self.fetched_unix, self.source_hash, self.ics_text
        )
    }
    pub fn parse(text: &str) -> Option<Self> {
        let (header, body) = text.split_once('\n')?;
        let mut parts = header.split('\t');
        if parts.next()? != PRIVATE_ICS_CACHE_HEADER {
            return None;
        }
        let mut fetched_unix: Option<i64> = None;
        let mut last_error: Option<PrivateIcsError> = None;
        let mut source_hash: Option<String> = None;
        for part in parts {
            if let Some(v) = part.strip_prefix("fetched=") {
                fetched_unix = v.parse::<i64>().ok();
            } else if let Some(v) = part.strip_prefix("err=") {
                last_error = if v == "none" { None } else { PrivateIcsError::from_code(v) };
            } else if let Some(v) = part.strip_prefix("src=") {
                if is_valid_sha256_hex(v) {
                    source_hash = Some(v.to_string());
                } else {
                    return None;
                }
            }
        }
        let fetched_unix = fetched_unix?;
        let source_hash = source_hash?;
        if !is_valid_ics(body) {
            return None;
        }
        Some(PrivateIcsCache {
            fetched_unix,
            source_hash,
            ics_text: body.to_string(),
            last_error,
        })
    }
}

pub fn load_private_ics_cache() -> Option<PrivateIcsCache> {
    load_private_ics_cache_at(&private_ics_cache_path())
}
pub fn load_private_ics_cache_at(path: &Path) -> Option<PrivateIcsCache> {
    let text = read_private_file_bounded(path, PRIVATE_ICS_MAX_BYTES + 256).ok()??;
    PrivateIcsCache::parse(&text)
}
pub fn save_private_ics_cache_at(path: &Path, cache: &PrivateIcsCache) -> Result<(), PrivateIcsError> {
    write_private(path, &cache.serialize()).map_err(|_| PrivateIcsError::StorageFailed)
}

/// Redacted status of the stored Private ICS URL (no fetch).
pub fn private_ics_status_label(now: i64) -> String {
    let cache = load_private_ics_cache();
    match load_private_ics_url() {
        Ok(None) => PrivateIcsState::NotConfigured.label(now),
        Err(e) => PrivateIcsState::Error { error: e, cached_fetched_unix: None }.label(now),
        Ok(Some(url)) => {
            let expected_hash = url.source_hash();
            match cache.filter(|c| c.source_hash == expected_hash) {
                Some(c) => {
                    if let Some(err) = c.last_error {
                        PrivateIcsState::Error {
                            error: err,
                            cached_fetched_unix: Some(c.fetched_unix),
                        }.label(now)
                    } else {
                        PrivateIcsState::Synced {
                            fetched_unix: c.fetched_unix,
                            stale: !c.is_fresh(now),
                        }.label(now)
                    }
                }
                None => PrivateIcsState::ConfiguredNotSynced.label(now),
            }
        }
    }
}

struct HttpResponse {
    status: u16,
    location: Option<String>,
    body: Vec<u8>,
}

/// Parse curl `-i` output, skipping intermediate `1xx` and proxy
/// `200 Connection established` header blocks.
fn parse_http_response(raw: &[u8]) -> Result<HttpResponse, PrivateIcsError> {
    let mut pos = 0usize;
    loop {
        let rest = &raw[pos..];
        let (hdr_end, sep_len) = find_header_end(rest).ok_or(PrivateIcsError::FetchFailed)?;
        let header_bytes = &rest[..hdr_end];
        let body = &rest[hdr_end + sep_len..];
        let header_str = std::str::from_utf8(header_bytes).map_err(|_| PrivateIcsError::FetchFailed)?;
        let mut lines = header_str.split(['\r', '\n']).filter(|l| !l.is_empty());
        let status_line = lines.next().ok_or(PrivateIcsError::FetchFailed)?;
        let mut parts = status_line.split_whitespace();
        let proto = parts.next().unwrap_or("");
        if !proto.starts_with("HTTP/") {
            return Err(PrivateIcsError::FetchFailed);
        }
        let status: u16 = parts.next().and_then(|s| s.parse().ok())
            .ok_or(PrivateIcsError::FetchFailed)?;
        let reason = parts.collect::<Vec<_>>().join(" ");
        // Skip informational 1xx or HTTP CONNECT tunnel establishment.
        if (100..200).contains(&status)
            || (status == 200
                && reason.eq_ignore_ascii_case("Connection established")
                && body.starts_with(b"HTTP/"))
        {
            pos += hdr_end + sep_len;
            continue;
        }
        let mut location = None;
        for line in lines {
            if let Some((name, val)) = line.split_once(':') {
                if name.trim().eq_ignore_ascii_case("location") {
                    location = Some(val.trim().to_string());
                }
            }
        }
        return Ok(HttpResponse { status, location, body: body.to_vec() });
    }
}

fn find_header_end(bytes: &[u8]) -> Option<(usize, usize)> {
    if let Some(i) = bytes.windows(4).position(|w| w == b"\r\n\r\n") {
        return Some((i, 4));
    }
    bytes.windows(2).position(|w| w == b"\n\n").map(|i| (i, 2))
}

fn resolve_redirect(base: &PrivateIcsUrl, location: &str) -> Result<PrivateIcsUrl, PrivateIcsError> {
    let loc = location.trim();
    if loc.is_empty() {
        return Err(PrivateIcsError::UnsafeRedirect);
    }
    let resolved = if loc.contains("://") {
        loc.to_string()
    } else if loc.starts_with('/') {
        let after_scheme = base.as_str().strip_prefix("https://")
            .ok_or(PrivateIcsError::UnsafeRedirect)?;
        let origin_end = after_scheme.find(['/', '?', '#']).unwrap_or(after_scheme.len());
        let origin = &after_scheme[..origin_end];
        format!("https://{origin}{loc}")
    } else {
        return Err(PrivateIcsError::UnsafeRedirect);
    };
    validate_private_ics_url(&resolved).map_err(|_| PrivateIcsError::UnsafeRedirect)
}

fn fetch_one_hop(
    program: &str,
    url: &PrivateIcsUrl,
    pinned_ip: Option<std::net::IpAddr>,
    deadline: std::time::Instant,
    max_bytes: usize,
) -> Result<HttpResponse, PrivateIcsError> {
    use std::io::{Read, Write};
    use std::process::{Command, Stdio};
    let remaining = deadline.saturating_duration_since(std::time::Instant::now());
    if remaining.is_zero() {
        return Err(PrivateIcsError::Timeout);
    }
    let max_time_secs = remaining.as_secs().max(1);
    let max_filesize = max_bytes.to_string();
    let max_time_str = max_time_secs.to_string();
    // Security: `-q` first disables .curlrc; URL and `--resolve` pin go
    // strictly on stdin via `-K -` (never argv / /proc/<pid>/cmdline);
    // stderr goes to null so curl never leaks URL, host, IP, or token.
    let mut cmd = Command::new(program);
    cmd.args([
        "-q",
        "-s",
        "--proto", "=https",
        "--proto-redir", "=https",
        "--max-redirs", "0",
        "--connect-timeout", "5",
        "--max-time", &max_time_str,
        "--max-filesize", &max_filesize,
        "-i",
        "-K", "-",
    ])
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .stderr(Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    let mut child = cmd.spawn().map_err(|_| PrivateIcsError::FetchFailed)?;
    let kill_child = |c: &mut std::process::Child| {
        #[cfg(unix)]
        {
            let pgid = c.id() as libc::pid_t;
            if pgid > 0 {
                unsafe {
                    libc::kill(-pgid, libc::SIGKILL);
                }
            }
        }
        let _ = c.kill();
        let _ = c.wait();
    };
    if let Some(mut si) = child.stdin.take() {
        let cfg = curl_config_lines(url, pinned_ip);
        let _ = si.write_all(cfg.as_bytes());
        drop(si);
    }
    let total_cap = max_bytes.saturating_add(PRIVATE_ICS_MAX_HEADER_BYTES);
    let stdout = child.stdout.take().ok_or(PrivateIcsError::FetchFailed)?;
    let (tx, rx) = std::sync::mpsc::channel::<Result<Vec<u8>, PrivateIcsError>>();
    let reader = std::thread::spawn(move || {
        let mut buf: Vec<u8> = Vec::new();
        let mut chunk = [0u8; 8192];
        let mut src = stdout;
        loop {
            match src.read(&mut chunk) {
                Ok(0) => {
                    let _ = tx.send(Ok(buf));
                    return;
                }
                Ok(n) => {
                    if buf.len().saturating_add(n) > total_cap {
                        let _ = tx.send(Err(PrivateIcsError::TooLarge));
                        return;
                    }
                    buf.extend_from_slice(&chunk[..n]);
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => {
                    let _ = tx.send(Err(PrivateIcsError::FetchFailed));
                    return;
                }
            }
        }
    });
    let read_res = loop {
        match rx.try_recv() {
            Ok(res) => break res,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                break Err(PrivateIcsError::FetchFailed);
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {
                if std::time::Instant::now() >= deadline {
                    kill_child(&mut child);
                    break Err(PrivateIcsError::Timeout);
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        }
    };
    let raw = match read_res {
        Ok(b) => b,
        Err(e) => {
            kill_child(&mut child);
            drop(rx);
            drop(reader);
            return Err(e);
        }
    };
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) if std::time::Instant::now() < deadline => {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            _ => {
                kill_child(&mut child);
                drop(rx);
                drop(reader);
                return Err(PrivateIcsError::Timeout);
            }
        }
    };
    let _ = reader.join();
    if !status.success() {
        // Exit code 63 in curl is CURLE_FILESIZE_EXCEEDED.
        if status.code() == Some(63) {
            return Err(PrivateIcsError::TooLarge);
        }
        // Exit code 28 in curl is CURLE_OPERATION_TIMEDOUT.
        if status.code() == Some(28) {
            return Err(PrivateIcsError::Timeout);
        }
        return Err(PrivateIcsError::FetchFailed);
    }
    let resp = parse_http_response(&raw)?;
    if resp.body.len() > max_bytes {
        return Err(PrivateIcsError::TooLarge);
    }
    Ok(resp)
}

/// Fetch a validated private ICS URL safely via curl (no URL/host/IP in
/// argv, DNS validated and pinned per hop, bounded size, bounded timeout,
/// bounded HTTPS-only redirects).
pub fn fetch_private_ics(url: &PrivateIcsUrl) -> Result<String, PrivateIcsError> {
    fetch_private_ics_with(
        "curl",
        url,
        std::time::Duration::from_secs(PRIVATE_ICS_TIMEOUT_SECS),
        PRIVATE_ICS_MAX_BYTES,
        PRIVATE_ICS_MAX_REDIRECTS,
    )
}

pub fn fetch_private_ics_with(
    program: &str,
    url: &PrivateIcsUrl,
    timeout: std::time::Duration,
    max_bytes: usize,
    max_redirects: u32,
) -> Result<String, PrivateIcsError> {
    fetch_private_ics_with_resolver(
        program,
        url,
        timeout,
        max_bytes,
        max_redirects,
        resolve_host_bounded,
    )
}

pub fn fetch_private_ics_with_resolver<R>(
    program: &str,
    url: &PrivateIcsUrl,
    timeout: std::time::Duration,
    max_bytes: usize,
    max_redirects: u32,
    resolver: R,
) -> Result<String, PrivateIcsError>
where
    R: Fn(&str, u16, std::time::Instant) -> Result<Vec<std::net::IpAddr>, PrivateIcsError>,
{
    let deadline = std::time::Instant::now() + timeout;
    let mut current = url.clone();
    let mut hops = 0u32;
    loop {
        let err_on_unsafe = if hops == 0 {
            PrivateIcsError::UnsafeHost
        } else {
            PrivateIcsError::UnsafeRedirect
        };
        let pinned_ip = resolve_and_pin_target(&current, deadline, &resolver, err_on_unsafe)?;
        let resp = fetch_one_hop(program, &current, pinned_ip, deadline, max_bytes)?;
        match resp.status {
            200..=299 => {
                let text = String::from_utf8(resp.body)
                    .map_err(|_| PrivateIcsError::InvalidCalendar)?;
                if !is_valid_ics(&text) {
                    return Err(PrivateIcsError::InvalidCalendar);
                }
                return Ok(text);
            }
            301 | 302 | 303 | 307 | 308 => {
                if hops >= max_redirects {
                    return Err(PrivateIcsError::TooManyRedirects);
                }
                let loc = resp.location.as_deref()
                    .ok_or(PrivateIcsError::UnsafeRedirect)?;
                current = resolve_redirect(&current, loc)?;
                hops += 1;
            }
            _ => return Err(PrivateIcsError::FetchFailed),
        }
    }
}

/// Result of refreshing the Private ICS URL source.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PrivateIcsRefresh {
    pub events: Vec<CalEvent>,
    pub state: PrivateIcsState,
    pub has_source: bool,
    pub stale: bool,
}

fn parse_ics_checked(
    text: &str,
    source: &str,
    from_days: i64,
    to_days: i64,
    utc_offset_min: i32,
    max_events: usize,
) -> Result<Vec<CalEvent>, PrivateIcsError> {
    if !is_valid_ics(text) {
        return Err(PrivateIcsError::InvalidCalendar);
    }
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        parse_ics_bounded(text, source, from_days, to_days, utc_offset_min, max_events)
    }))
    .map_err(|_| PrivateIcsError::InvalidCalendar)
}

/// Refresh Private ICS using injectable paths and fetcher (source-hash
/// cache binding, invalidate on mismatch, parse-before-cache, URL
/// re-check before cache write, TTL, force refresh, stale fallback).
#[allow(clippy::too_many_arguments)]
pub fn refresh_private_ics_with<F>(
    url_path: &Path,
    cache_path: &Path,
    today_days: i64,
    horizon_days: i64,
    utc_offset_min: i32,
    now: i64,
    force_refresh: bool,
    fetcher: F,
) -> PrivateIcsRefresh
where
    F: FnOnce(&PrivateIcsUrl) -> Result<String, PrivateIcsError>,
{
    refresh_private_ics_with_cap(
        url_path,
        cache_path,
        today_days,
        horizon_days,
        utc_offset_min,
        now,
        force_refresh,
        MAX_ICS_EVENTS,
        fetcher,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn refresh_private_ics_with_cap<F>(
    url_path: &Path,
    cache_path: &Path,
    today_days: i64,
    horizon_days: i64,
    utc_offset_min: i32,
    now: i64,
    force_refresh: bool,
    max_events: usize,
    fetcher: F,
) -> PrivateIcsRefresh
where
    F: FnOnce(&PrivateIcsUrl) -> Result<String, PrivateIcsError>,
{
    refresh_private_ics_with_hooks(
        url_path,
        cache_path,
        today_days,
        horizon_days,
        utc_offset_min,
        now,
        force_refresh,
        max_events,
        fetcher,
        parse_ics_checked,
    )
}

#[allow(clippy::too_many_arguments)]
fn refresh_private_ics_with_hooks<F, P>(
    url_path: &Path,
    cache_path: &Path,
    today_days: i64,
    horizon_days: i64,
    utc_offset_min: i32,
    now: i64,
    force_refresh: bool,
    max_events: usize,
    fetcher: F,
    parser: P,
) -> PrivateIcsRefresh
where
    F: FnOnce(&PrivateIcsUrl) -> Result<String, PrivateIcsError>,
    P: Fn(&str, &str, i64, i64, i32, usize) -> Result<Vec<CalEvent>, PrivateIcsError>,
{
    // Read URL and cache (dropping mismatched cache) under the shared file
    // lock, then release the lock before network fetch and parsing so UI
    // clear/save never stalls.
    let (url, existing) = {
        let _lock = match acquire_private_ics_lock(url_path, false) {
            Ok(l) => l,
            Err(err) => {
                return PrivateIcsRefresh {
                    events: Vec::new(),
                    state: PrivateIcsState::Error { error: err, cached_fetched_unix: None },
                    has_source: false,
                    stale: false,
                };
            }
        };
        let url = match load_private_ics_url_at(url_path) {
            Ok(Some(u)) => u,
            Ok(None) => return PrivateIcsRefresh::default(),
            Err(err) => {
                return PrivateIcsRefresh {
                    events: Vec::new(),
                    state: PrivateIcsState::Error { error: err, cached_fetched_unix: None },
                    has_source: false,
                    stale: false,
                };
            }
        };
        let url_hash = url.source_hash();
        let existing = match load_private_ics_cache_at(cache_path) {
            Some(c) if c.source_hash == url_hash => Some(c),
            Some(_) => {
                // Cache belongs to a different source URL: drop it immediately
                // so events can never cross between calendars.
                let _ = std::fs::remove_file(cache_path);
                None
            }
            None => None,
        };
        (url, existing)
    };
    let url_hash = url.source_hash();
    let check_url_still_active = || -> Result<(), PrivateIcsRefresh> {
        match load_private_ics_url_at(url_path) {
            Ok(Some(ref cur)) if cur.source_hash() == url_hash => Ok(()),
            Ok(None) => Err(PrivateIcsRefresh::default()),
            Ok(Some(_)) => Err(PrivateIcsRefresh {
                events: Vec::new(),
                state: PrivateIcsState::ConfiguredNotSynced,
                has_source: false,
                stale: false,
            }),
            Err(err) => Err(PrivateIcsRefresh {
                events: Vec::new(),
                state: PrivateIcsState::Error { error: err, cached_fetched_unix: None },
                has_source: false,
                stale: false,
            }),
        }
    };
    let fallback_from_cache = |mut c: PrivateIcsCache, err: PrivateIcsError| -> PrivateIcsRefresh {
        // Re-check active URL and persist error metadata atomically under the
        // shared lock so cleared/replaced sources neither resurrect cache nor
        // return stale events.
        let parsed = parser(
            &c.ics_text,
            PRIVATE_ICS_SOURCE_LABEL,
            today_days - 31,
            today_days + horizon_days,
            utc_offset_min,
            max_events,
        );
        match acquire_private_ics_lock(url_path, false) {
            Ok(Some(_lock)) => {
                if let Err(early) = check_url_still_active() {
                    return early;
                }
                c.last_error = Some(err);
                let _ = save_private_ics_cache_at(cache_path, &c);
            }
            Ok(None) => return PrivateIcsRefresh::default(),
            Err(lock_err) => {
                return PrivateIcsRefresh {
                    events: Vec::new(),
                    state: PrivateIcsState::Error { error: lock_err, cached_fetched_unix: None },
                    has_source: false,
                    stale: false,
                };
            }
        }
        match parsed {
            Ok(events) => PrivateIcsRefresh {
                events,
                state: PrivateIcsState::Error {
                    error: err,
                    cached_fetched_unix: Some(c.fetched_unix),
                },
                has_source: true,
                stale: true,
            },
            Err(parse_err) => PrivateIcsRefresh {
                events: Vec::new(),
                state: PrivateIcsState::Error {
                    error: parse_err,
                    cached_fetched_unix: None,
                },
                has_source: false,
                stale: false,
            },
        }
    };
    if !force_refresh {
        if let Some(ref c) = existing {
            if c.is_fresh(now) {
                if let Ok(events) = parser(
                    &c.ics_text,
                    PRIVATE_ICS_SOURCE_LABEL,
                    today_days - 31,
                    today_days + horizon_days,
                    utc_offset_min,
                    max_events,
                ) {
                    return PrivateIcsRefresh {
                        events,
                        state: PrivateIcsState::Synced {
                            fetched_unix: c.fetched_unix,
                            stale: false,
                        },
                        has_source: true,
                        stale: false,
                    };
                }
            }
        }
    }
    match fetcher(&url) {
        Ok(ics_text) => {
            // Fast-path check to skip parsing when URL was already cleared or
            // replaced during fetch; authoritative re-check happens under the
            // lock immediately before writing cache.
            if let Err(early) = check_url_still_active() {
                return early;
            }
            // Validate and parse before acquiring lock / writing cache so a
            // malformed or panicking feed never overwrites a working cache,
            // and slow parsing never blocks clear/save.
            let events = match parser(
                &ics_text,
                PRIVATE_ICS_SOURCE_LABEL,
                today_days - 31,
                today_days + horizon_days,
                utc_offset_min,
                max_events,
            ) {
                Ok(evs) => evs,
                Err(err) => {
                    return if let Some(c) = existing {
                        fallback_from_cache(c, err)
                    } else {
                        PrivateIcsRefresh {
                            events: Vec::new(),
                            state: PrivateIcsState::Error {
                                error: err,
                                cached_fetched_unix: None,
                            },
                            has_source: false,
                            stale: false,
                        }
                    };
                }
            };
            let cache = PrivateIcsCache {
                fetched_unix: now,
                source_hash: url_hash.clone(),
                ics_text,
                last_error: None,
            };
            match acquire_private_ics_lock(url_path, false) {
                Ok(Some(_lock)) => {
                    if let Err(early) = check_url_still_active() {
                        return early;
                    }
                    let _ = save_private_ics_cache_at(cache_path, &cache);
                }
                Ok(None) => return PrivateIcsRefresh::default(),
                Err(err) => {
                    return PrivateIcsRefresh {
                        events: Vec::new(),
                        state: PrivateIcsState::Error { error: err, cached_fetched_unix: None },
                        has_source: false,
                        stale: false,
                    };
                }
            }
            PrivateIcsRefresh {
                events,
                state: PrivateIcsState::Synced {
                    fetched_unix: now,
                    stale: false,
                },
                has_source: true,
                stale: false,
            }
        }
        Err(err) => {
            if let Some(c) = existing {
                fallback_from_cache(c, err)
            } else {
                PrivateIcsRefresh {
                    events: Vec::new(),
                    state: PrivateIcsState::Error {
                        error: err,
                        cached_fetched_unix: None,
                    },
                    has_source: false,
                    stale: false,
                }
            }
        }
    }
}

/// Load both local ICS files and the configured Private ICS URL (cached
/// with TTL and honest stale labeling). Never logs URL, errors, or status.
pub fn load_all_calendar(
    today_days: i64,
    horizon_days: i64,
    utc_offset_min: i32,
    now: i64,
    force_refresh: bool,
) -> CalendarLoad {
    let mut load = load_local_calendar(today_days, horizon_days, utc_offset_min);
    let remaining = MAX_ICS_EVENTS.saturating_sub(load.events.len());
    let priv_res = refresh_private_ics_with_cap(
        &private_ics_url_path(),
        &private_ics_cache_path(),
        today_days,
        horizon_days,
        utc_offset_min,
        now,
        force_refresh,
        remaining,
        fetch_private_ics,
    );
    load.private_event_count = priv_res.events.len();
    load.private_state = priv_res.state;
    load.private_has_source = priv_res.has_source;
    load.private_stale = priv_res.stale;
    load.events.extend(priv_res.events);
    load.events.sort_by_key(|e| (e.start_days, e.start_min.unwrap_or(0)));
    load.events.truncate(MAX_ICS_EVENTS);
    load
}

// ------------------------------------------------------------- weather
#[derive(Clone, Debug, PartialEq)]
pub struct WeatherCache {
    pub temp_f: f64,
    pub city: String,
    pub condition: String,
    /// Daily extrema; `None` when the forecast did not provide them.
    /// Never substituted with the current temperature.
    pub high_f: Option<f64>,
    pub low_f: Option<f64>,
    pub fetched_unix: i64,
}
impl WeatherCache {
    pub fn cache_path() -> PathBuf {
        xdg("XDG_CACHE_HOME", ".cache").join("matcha/weather.txt")
    }
    pub fn load() -> Option<Self> {
        let text = std::fs::read_to_string(Self::cache_path()).ok()?;
        let mut w = WeatherCache {
            temp_f: 0.0,
            city: String::new(),
            condition: String::new(),
            high_f: None,
            low_f: None,
            fetched_unix: 0,
        };
        for line in text.lines() {
            if let Some((k, v)) = line.split_once('\t') {
                match k {
                    "temp_f" => w.temp_f = v.parse().ok()?,
                    "city" => w.city = v.into(),
                    "condition" => w.condition = v.into(),
                    "high_f" => w.high_f = v.parse().ok(),
                    "low_f" => w.low_f = v.parse().ok(),
                    "fetched" => w.fetched_unix = v.parse().ok()?,
                    _ => {}
                }
            }
        }
        (!w.city.is_empty()).then_some(w)
    }
    pub fn save(&self) {
        let opt = |v: Option<f64>| v.map(|n| n.to_string()).unwrap_or_else(|| "none".into());
        let text = format!(
            "temp_f\t{}\ncity\t{}\ncondition\t{}\nhigh_f\t{}\nlow_f\t{}\nfetched\t{}\n",
            self.temp_f, self.city, self.condition,
            opt(self.high_f), opt(self.low_f), self.fetched_unix
        );
        let _ = write_private(&Self::cache_path(), &text);
    }
    pub fn stale_label(&self, now: i64) -> String {
        let age = (now - self.fetched_unix).max(0);
        if age < 3600 {
            format!("Updated {}m ago", (age / 60).max(1))
        } else if age < 86_400 {
            format!("Stale · {}h old", age / 3600)
        } else {
            format!("Stale · {}d old", age / 86_400)
        }
    }
    /// "H:52° L:28°", partial when only one extremum is known,
    /// empty when neither is. Never fabricated.
    pub fn high_low_label(&self) -> String {
        let deg = |v: f64| format!("{}°", v.round() as i64);
        match (self.high_f, self.low_f) {
            (Some(h), Some(l)) => format!("H:{} L:{}", deg(h), deg(l)),
            (Some(h), None) => format!("H:{}", deg(h)),
            (None, Some(l)) => format!("L:{}", deg(l)),
            (None, None) => String::new(),
        }
    }
}
pub fn weather_code_label(code: i64) -> &'static str {
    match code {
        0 => "Clear",
        1..=2 => "Mostly clear",
        3 => "Overcast",
        45 | 48 => "Fog",
        51..=57 => "Drizzle",
        61..=67 => "Rain",
        71..=77 => "Snow",
        80..=82 => "Showers",
        85 | 86 => "Snow showers",
        95..=99 => "Thunderstorm",
        _ => "Unknown",
    }
}
pub fn parse_open_meteo(json: &str, city: &str, now: i64) -> Option<WeatherCache> {
    // Structural parse: `current_units`/`daily_units` objects carry
    // the same key names with string values and may precede the data
    // objects, so substring search is not an option.
    let root = Json::parse(json)?;
    let current = root.get("current")?;
    let temp = current.get("temperature_2m")?.as_f64()?;
    let code = current.get("weather_code").and_then(Json::as_f64)
        .map(|c| c as i64).unwrap_or(-1);
    let daily_first = |key: &str| -> Option<f64> {
        root.get("daily")?.get(key)?.as_arr()?.first()?.as_f64()
    };
    Some(WeatherCache {
        temp_f: temp,
        city: city.to_string(),
        condition: weather_code_label(code).into(),
        high_f: daily_first("temperature_2m_max"),
        low_f: daily_first("temperature_2m_min"),
        fetched_unix: now,
    })
}

/// Minimal JSON value parser (no serde in this workspace). Bounded
/// depth; rejects trailing garbage. Numbers/strings/objects/arrays
/// only as far as weather needs, but parses the full grammar.
#[derive(Clone, Debug, PartialEq)]
enum Json {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    Arr(Vec<Json>),
    Obj(Vec<(String, Json)>),
}
impl Json {
    fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Obj(pairs) => pairs.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }
    fn as_f64(&self) -> Option<f64> {
        match self {
            Json::Num(n) if n.is_finite() => Some(*n),
            _ => None,
        }
    }
    fn as_arr(&self) -> Option<&[Json]> {
        match self {
            Json::Arr(a) => Some(a),
            _ => None,
        }
    }
    fn parse(text: &str) -> Option<Json> {
        let bytes = text.as_bytes();
        let mut pos = 0usize;
        let v = Self::value(bytes, &mut pos, 0)?;
        Self::ws(bytes, &mut pos);
        (pos == bytes.len()).then_some(v)
    }
    fn ws(b: &[u8], pos: &mut usize) {
        while *pos < b.len() && matches!(b[*pos], b' ' | b'\t' | b'\n' | b'\r') {
            *pos += 1;
        }
    }
    fn value(b: &[u8], pos: &mut usize, depth: u32) -> Option<Json> {
        if depth > 64 {
            return None;
        }
        Self::ws(b, pos);
        match *b.get(*pos)? {
            b'{' => {
                *pos += 1;
                let mut pairs = Vec::new();
                Self::ws(b, pos);
                if b.get(*pos) == Some(&b'}') {
                    *pos += 1;
                    return Some(Json::Obj(pairs));
                }
                loop {
                    let key = match Self::value(b, pos, depth + 1)? {
                        Json::Str(s) => s,
                        _ => return None,
                    };
                    Self::ws(b, pos);
                    if b.get(*pos) != Some(&b':') {
                        return None;
                    }
                    *pos += 1;
                    let val = Self::value(b, pos, depth + 1)?;
                    pairs.push((key, val));
                    Self::ws(b, pos);
                    match b.get(*pos) {
                        Some(b',') => *pos += 1,
                        Some(b'}') => {
                            *pos += 1;
                            return Some(Json::Obj(pairs));
                        }
                        _ => return None,
                    }
                }
            }
            b'[' => {
                *pos += 1;
                let mut items = Vec::new();
                Self::ws(b, pos);
                if b.get(*pos) == Some(&b']') {
                    *pos += 1;
                    return Some(Json::Arr(items));
                }
                loop {
                    items.push(Self::value(b, pos, depth + 1)?);
                    Self::ws(b, pos);
                    match b.get(*pos) {
                        Some(b',') => *pos += 1,
                        Some(b']') => {
                            *pos += 1;
                            return Some(Json::Arr(items));
                        }
                        _ => return None,
                    }
                }
            }
            b'"' => Self::string(b, pos).map(Json::Str),
            b't' => Self::lit(b, pos, "true").map(|()| Json::Bool(true)),
            b'f' => Self::lit(b, pos, "false").map(|()| Json::Bool(false)),
            b'n' => Self::lit(b, pos, "null").map(|()| Json::Null),
            _ => {
                let start = *pos;
                while *pos < b.len()
                    && matches!(b[*pos], b'0'..=b'9' | b'-' | b'+' | b'.' | b'e' | b'E')
                {
                    *pos += 1;
                }
                if *pos == start {
                    return None;
                }
                std::str::from_utf8(&b[start..*pos]).ok()?
                    .parse::<f64>().ok().map(Json::Num)
            }
        }
    }
    fn lit(b: &[u8], pos: &mut usize, word: &str) -> Option<()> {
        if b[*pos..].starts_with(word.as_bytes()) {
            *pos += word.len();
            Some(())
        } else {
            None
        }
    }
    fn string(b: &[u8], pos: &mut usize) -> Option<String> {
        if b.get(*pos) != Some(&b'"') {
            return None;
        }
        *pos += 1;
        let mut out = String::new();
        loop {
            let c = *b.get(*pos)?;
            *pos += 1;
            match c {
                b'"' => return Some(out),
                b'\\' => {
                    let e = *b.get(*pos)?;
                    *pos += 1;
                    match e {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'b' => out.push('\u{8}'),
                        b'f' => out.push('\u{c}'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        b'u' => {
                            let hex = std::str::from_utf8(b.get(*pos..*pos + 4)?).ok()?;
                            let mut cp = u32::from_str_radix(hex, 16).ok()?;
                            *pos += 4;
                            // Surrogate pair.
                            if (0xD800..0xDC00).contains(&cp)
                                && b.get(*pos..*pos + 2) == Some(b"\\u".as_slice())
                            {
                                let hex2 = std::str::from_utf8(
                                    b.get(*pos + 2..*pos + 6)?).ok()?;
                                let lo = u32::from_str_radix(hex2, 16).ok()?;
                                if (0xDC00..0xE000).contains(&lo) {
                                    cp = 0x10000 + ((cp - 0xD800) << 10) + (lo - 0xDC00);
                                    *pos += 6;
                                }
                            }
                            out.push(char::from_u32(cp).unwrap_or('\u{fffd}'));
                        }
                        _ => return None,
                    }
                }
                _ => {
                    // Copy one UTF-8 scalar.
                    let rest = std::str::from_utf8(&b[*pos - 1..]).ok()?;
                    let ch = rest.chars().next()?;
                    out.push(ch);
                    *pos += ch.len_utf8() - 1;
                }
            }
        }
    }
}
/// Fetch Open-Meteo (no key, coordinates only). Default location is
/// Albuquerque per config; override with MATCHA_WEATHER_LAT/LON/CITY,
/// disable entirely with MATCHA_WEATHER=off. Uses curl with a hard
/// timeout; failure returns None and the caller keeps the cache.
pub fn fetch_weather() -> Option<WeatherCache> {
    if std::env::var("MATCHA_WEATHER").map(|v| v == "off").unwrap_or(false) {
        return None;
    }
    let lat = std::env::var("MATCHA_WEATHER_LAT").unwrap_or_else(|_| "35.0844".into());
    let lon = std::env::var("MATCHA_WEATHER_LON").unwrap_or_else(|_| "-106.6504".into());
    let city = std::env::var("MATCHA_WEATHER_CITY").unwrap_or_else(|_| "Albuquerque".into());
    let url = format!(
        "https://api.open-meteo.com/v1/forecast?latitude={lat}&longitude={lon}\
         &current=temperature_2m,weather_code&daily=temperature_2m_max,temperature_2m_min\
         &temperature_unit=fahrenheit&timezone=auto&forecast_days=1"
    );
    let out = std::process::Command::new("curl")
        .args(["-fsS", "--max-time", "4", &url])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let w = parse_open_meteo(&String::from_utf8_lossy(&out.stdout), &city, now_unix())?;
    w.save();
    Some(w)
}

// ------------------------------------------------------------- media
#[derive(Clone, Debug, PartialEq)]
pub enum MediaState {
    Playing { artist: String, title: String },
    Paused { artist: String, title: String },
    NotPlaying,
}
/// Parse `playerctl -a metadata --format '{{status}}\t{{artist}}\t{{title}}'`
/// output (one line per player). First Playing wins, then Paused.
pub fn parse_playerctl(text: &str) -> MediaState {
    let mut paused: Option<MediaState> = None;
    for line in text.lines() {
        let mut p = line.split('\t');
        let (Some(status), Some(artist), Some(title)) = (p.next(), p.next(), p.next()) else {
            continue;
        };
        if title.trim().is_empty() {
            continue;
        }
        match status.trim() {
            "Playing" => {
                return MediaState::Playing {
                    artist: artist.trim().into(),
                    title: title.trim().into(),
                }
            }
            "Paused" if paused.is_none() => {
                paused = Some(MediaState::Paused {
                    artist: artist.trim().into(),
                    title: title.trim().into(),
                });
            }
            _ => {}
        }
    }
    paused.unwrap_or(MediaState::NotPlaying)
}
/// MPRIS via playerctl (present on matcha; absent = honest Not
/// Playing). Hard 800ms timeout: a hung player/D-Bus must never
/// stall the shell. Callers also run this off the UI thread.
pub fn probe_media() -> MediaState {
    probe_media_with("playerctl", std::time::Duration::from_millis(800))
}
pub fn probe_media_with(program: &str, timeout: std::time::Duration) -> MediaState {
    use std::io::Read;
    let mut child = match std::process::Command::new(program)
        .args([
            "-a",
            "metadata",
            "--format",
            "{{status}}\t{{artist}}\t{{title}}",
        ])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
    {
        Ok(c) => c,
        Err(_) => return MediaState::NotPlaying,
    };
    let deadline = std::time::Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break Some(st),
            Ok(None) if std::time::Instant::now() < deadline => {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
        }
    };
    match status {
        Some(st) if st.success() => {
            let mut out = String::new();
            if let Some(mut so) = child.stdout.take() {
                // Output is one short line per player; cap the read.
                let _ = so.by_ref().take(64 * 1024).read_to_string(&mut out);
            }
            parse_playerctl(&out)
        }
        _ => MediaState::NotPlaying,
    }
}

// ------------------------------------------------------------- battery
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BatteryState {
    Charging,
    Discharging,
    /// Plugged in and full: not charging, no bolt.
    Full,
    /// Plugged in but held below full (charge threshold), or the
    /// kernel does not know. Fill shows the real percent, no bolt.
    NotCharging,
    Unknown,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BatteryStatus {
    pub percent: u8,
    pub state: BatteryState,
}
impl BatteryStatus {
    pub fn charging(&self) -> bool {
        self.state == BatteryState::Charging
    }
}

/// Battery from /sys/class/power_supply; None on desktops. Percent
/// is always the real capacity, including while charging.
pub fn battery_status() -> Option<BatteryStatus> {
    battery_status_in(Path::new("/sys/class/power_supply"))
}
pub fn battery_status_in(root: &Path) -> Option<BatteryStatus> {
    for entry in std::fs::read_dir(root).ok()?.flatten() {
        let dir = entry.path();
        let read = |n: &str| {
            std::fs::read_to_string(dir.join(n)).ok().map(|s| s.trim().to_string())
        };
        if read("type").as_deref() == Some("Battery") {
            let pct: u8 = read("capacity")?.parse().ok()?;
            let state = match read("status").as_deref() {
                Some("Charging") => BatteryState::Charging,
                Some("Discharging") => BatteryState::Discharging,
                Some("Full") => BatteryState::Full,
                Some("Not charging") => BatteryState::NotCharging,
                _ => BatteryState::Unknown,
            };
            return Some(BatteryStatus { percent: pct.min(100), state });
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn usage_frecency_decay_prune_and_privacy_format() {
        let mut u = UsageStore::default();
        let now = 1_700_000_000;
        for _ in 0..5 {
            u.record("com.mitchellh.ghostty", now);
        }
        u.record("steam", now - 40 * 86_400);
        assert!(u.boost("com.mitchellh.ghostty", now) > u.boost("steam", now));
        assert_eq!(u.top_ids(now, 1), ["com.mitchellh.ghostty"]);
        let text = u.serialize();
        assert!(text.contains("no query text"));
        assert_eq!(UsageStore::parse(&text), u);
        // Disabled tracking records nothing and boosts nothing.
        u.enabled = false;
        u.record("ardia", now);
        assert_eq!(u.boost("com.mitchellh.ghostty", now), 0);
        assert_eq!(u.len(), 2);
        // Prune stale + uninstalled.
        u.enabled = true;
        u.prune(now, Some(&["steam".to_string()]));
        assert_eq!(u.len(), 1, "ghostty uninstalled pruned, steam kept");
        u.prune(now + 100 * 86_400, None);
        assert_eq!(u.len(), 0, "entries older than 90 days pruned");
    }
    #[test]
    fn ics_parse_allday_timed_utc_rrule() {
        let ics = "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:a1\r\nSUMMARY:Dentist\r\n\
                   DTSTART:20261224T190000Z\r\nDTEND:20261224T200000Z\r\nLOCATION:Clinic\r\nEND:VEVENT\r\n\
                   BEGIN:VEVENT\r\nUID:b2\r\nSUMMARY:Christmas\r\nDTSTART;VALUE=DATE:20261225\r\nEND:VEVENT\r\n\
                   BEGIN:VEVENT\r\nUID:c3\r\nSUMMARY:Standup\r\nDTSTART:20261221T090000\r\n\
                   RRULE:FREQ=WEEKLY;COUNT=3\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
        let today = days_from_civil(2026, 12, 24);
        // UTC-7 (Albuquerque MST): 19:00Z = 12:00 local.
        let evs = parse_ics(ics, "ICS · test", today - 31, today + 60, -420);
        assert_eq!(evs.len(), 5, "{evs:?}");
        let dentist = evs.iter().find(|e| e.title == "Dentist").unwrap();
        assert_eq!(dentist.start_min, Some(12 * 60));
        assert_eq!(dentist.when_label(today), "Today 12:00 PM");
        let xmas = evs.iter().find(|e| e.title == "Christmas").unwrap();
        assert_eq!(xmas.start_min, None);
        assert_eq!(xmas.when_label(today), "Tomorrow · All day");
        assert_eq!(evs.iter().filter(|e| e.title == "Standup").count(), 3);
    }
    #[test]
    fn weather_parse_and_stale_label() {
        let json = r#"{"current":{"temperature_2m":41.2,"weather_code":0},
            "daily":{"temperature_2m_max":[52.1],"temperature_2m_min":[28.4]}}"#;
        let w = parse_open_meteo(json, "Albuquerque", 1000).unwrap();
        assert_eq!(w.condition, "Clear");
        assert_eq!(w.high_f, Some(52.1));
        assert_eq!(w.low_f, Some(28.4));
        assert_eq!(w.stale_label(1000 + 600), "Updated 10m ago");
        assert!(w.stale_label(1000 + 90_000).starts_with("Stale"));
        assert!(parse_open_meteo("{}", "X", 0).is_none());
    }
    #[test]
    fn media_parse_prefers_playing() {
        assert_eq!(parse_playerctl(""), MediaState::NotPlaying);
        assert_eq!(
            parse_playerctl("Paused\tA\tT1\nPlaying\tB\tT2\n"),
            MediaState::Playing { artist: "B".into(), title: "T2".into() }
        );
        assert!(matches!(
            parse_playerctl("Paused\tA\tT1\n"),
            MediaState::Paused { .. }
        ));
    }
    #[test]
    fn private_ics_validation_and_webcal_upgrade() {
        let ok = validate_private_ics_url(
            "  https://calendar.google.com/calendar/ical/private-SECRETTOKEN/basic.ics  "
        ).unwrap();
        assert_eq!(
            ok.as_str(),
            "https://calendar.google.com/calendar/ical/private-SECRETTOKEN/basic.ics"
        );
        // webcal:// and webcals:// normalize to https://
        let wc = validate_private_ics_url("WEBCAL://example.com/feed/tok.ics?k=1").unwrap();
        assert_eq!(wc.as_str(), "https://example.com/feed/tok.ics?k=1");
        let wcs = validate_private_ics_url("webcals://example.com:8443/feed.ics").unwrap();
        assert_eq!(wcs.as_str(), "https://example.com:8443/feed.ics");
        // Public IPv6 literal with port allowed.
        assert!(validate_private_ics_url("https://[2606:2800:220:1:248:1893:25c8:1946]:443/cal.ics").is_ok());

        for (bad, want) in [
            ("", PrivateIcsError::EmptyUrl),
            ("   ", PrivateIcsError::EmptyUrl),
            ("http://calendar.google.com/cal.ics", PrivateIcsError::InsecureScheme),
            ("file:///etc/passwd", PrivateIcsError::InsecureScheme),
            ("ftp://example.com/cal.ics", PrivateIcsError::InsecureScheme),
            ("javascript:alert(1)", PrivateIcsError::InsecureScheme),
            ("https://", PrivateIcsError::MissingHost),
            ("https:///path", PrivateIcsError::MissingHost),
            ("https://user:pass@example.com/cal.ics", PrivateIcsError::UserInfoDisallowed),
            ("https://example.com/a\nb", PrivateIcsError::ControlChars),
            ("https://example.com/a b", PrivateIcsError::ControlChars),
            ("https://example.com/a\"b", PrivateIcsError::InvalidUrl),
            ("https://example.com/a\\b", PrivateIcsError::InvalidUrl),
            ("https://example.com:0/cal.ics", PrivateIcsError::InvalidUrl),
            ("https://example.com:99999/cal.ics", PrivateIcsError::InvalidUrl),
            ("https://example.com:/cal.ics", PrivateIcsError::InvalidUrl),
            ("https://localhost/cal.ics", PrivateIcsError::UnsafeHost),
            ("https://sub.localhost/cal.ics", PrivateIcsError::UnsafeHost),
            ("https://127.0.0.1/cal.ics", PrivateIcsError::UnsafeHost),
            ("https://10.0.0.5/cal.ics", PrivateIcsError::UnsafeHost),
            ("https://172.16.1.1/cal.ics", PrivateIcsError::UnsafeHost),
            ("https://192.168.1.1/cal.ics", PrivateIcsError::UnsafeHost),
            ("https://169.254.169.254/latest/meta-data", PrivateIcsError::UnsafeHost),
            ("https://[::1]/cal.ics", PrivateIcsError::UnsafeHost),
            ("https://[fe80::1]/cal.ics", PrivateIcsError::UnsafeHost),
            ("https://[fc00::1]/cal.ics", PrivateIcsError::UnsafeHost),
            ("https://[::ffff:127.0.0.1]/cal.ics", PrivateIcsError::UnsafeHost),
            ("https://metadata.google.internal/x", PrivateIcsError::UnsafeHost),
        ] {
            assert_eq!(validate_private_ics_url(bad), Err(want), "input={bad:?}");
        }
        let too_long = format!("https://example.com/{}", "a".repeat(PRIVATE_ICS_MAX_URL_LEN));
        assert_eq!(validate_private_ics_url(&too_long), Err(PrivateIcsError::UrlTooLong));
    }

    #[test]
    fn private_ics_redaction_never_leaks_url_or_secret() {
        let secret = "SUPER_SECRET_CAL_TOKEN_987654";
        let host = "secret-cal.example.org";
        let url = validate_private_ics_url(&format!("https://{host}/ical/{secret}/basic.ics")).unwrap();
        let dbg = format!("{url:?}");
        let disp = format!("{url}");
        assert!(!dbg.contains(secret) && !dbg.contains(host), "dbg leaked: {dbg}");
        assert!(!disp.contains(secret) && !disp.contains(host), "disp leaked: {disp}");
        assert!(dbg.contains("redacted") && disp.contains("redacted"));

        let now = 1_700_000_000;
        let states = [
            PrivateIcsState::NotConfigured,
            PrivateIcsState::ConfiguredNotSynced,
            PrivateIcsState::Synced { fetched_unix: now - 120, stale: false },
            PrivateIcsState::Synced { fetched_unix: now - 3600, stale: true },
            PrivateIcsState::Error { error: PrivateIcsError::FetchFailed, cached_fetched_unix: Some(now - 7200) },
            PrivateIcsState::Error { error: PrivateIcsError::Timeout, cached_fetched_unix: None },
            PrivateIcsState::Error { error: PrivateIcsError::InsecurePermissions, cached_fetched_unix: None },
        ];
        for st in &states {
            let lbl = st.label(now);
            assert!(!lbl.contains(secret) && !lbl.contains(host), "label leaked: {lbl}");
            assert!(!lbl.contains("http://") && !lbl.contains("https://"), "label leaked scheme: {lbl}");
            if let Some(short) = st.short_label(now) {
                assert!(!short.contains(secret) && !short.contains(host), "short leaked: {short}");
            }
        }
        assert!(!PrivateIcsState::NotConfigured.is_source());
        assert!(!PrivateIcsState::ConfiguredNotSynced.is_source());
        assert!(!PrivateIcsState::Error { error: PrivateIcsError::FetchFailed, cached_fetched_unix: None }.is_source());
        assert!(PrivateIcsState::Synced { fetched_unix: now, stale: false }.is_source());
        assert!(PrivateIcsState::Error { error: PrivateIcsError::FetchFailed, cached_fetched_unix: Some(now - 3600) }.is_source());
    }

    #[cfg(unix)]
    #[test]
    fn private_ics_storage_0600_and_rejects_loose_perms_or_symlink() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir()
            .join(format!("matcha-priv-ics-store-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let url_path = dir.join("private-calendar-url.txt");
        let cache_path = dir.join("private-calendar.ics");
        let secret_url = "webcal://example.com/private/TOKEN_ABC/basic.ics";

        let saved = save_private_ics_url_at(&url_path, secret_url).unwrap();
        assert_eq!(saved.as_str(), "https://example.com/private/TOKEN_ABC/basic.ics");
        let mode = std::fs::metadata(&url_path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "URL file must be 0600");
        let dmode = std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777;
        assert_eq!(dmode, 0o700, "newly created parent dir must be 0700");

        let loaded = load_private_ics_url_at(&url_path).unwrap().unwrap();
        assert_eq!(loaded, saved);

        // Loose permissions (0644 / 0640) are rejected without reading.
        for bad_mode in [0o644, 0o640, 0o604] {
            std::fs::set_permissions(&url_path, std::fs::Permissions::from_mode(bad_mode)).unwrap();
            assert_eq!(
                load_private_ics_url_at(&url_path),
                Err(PrivateIcsError::InsecurePermissions),
                "mode={bad_mode:o}"
            );
        }
        std::fs::set_permissions(&url_path, std::fs::Permissions::from_mode(0o600)).unwrap();

        // Symlink refused.
        let link = dir.join("link.txt");
        std::os::unix::fs::symlink(&url_path, &link).unwrap();
        assert_eq!(load_private_ics_url_at(&link), Err(PrivateIcsError::StorageFailed));

        // Cache file is also 0600, rejects loose perms & symlinks, and never contains URL.
        let cache = PrivateIcsCache {
            fetched_unix: 1_700_000_000,
            source_hash: saved.source_hash(),
            ics_text: "BEGIN:VCALENDAR\r\nEND:VCALENDAR\r\n".into(),
            last_error: None,
        };
        save_private_ics_cache_at(&cache_path, &cache).unwrap();
        let cmode = std::fs::metadata(&cache_path).unwrap().permissions().mode() & 0o777;
        assert_eq!(cmode, 0o600, "cache file must be 0600");
        let cache_raw = std::fs::read_to_string(&cache_path).unwrap();
        assert!(!cache_raw.contains("TOKEN_ABC") && !cache_raw.contains("example.com"));
        assert!(cache_raw.contains(&format!("src={}", saved.source_hash())));
        assert_eq!(load_private_ics_cache_at(&cache_path), Some(cache.clone()));

        // Loose cache permissions (0644 / 0640 / 0604) are rejected without returning data.
        for bad_mode in [0o644, 0o640, 0o604] {
            std::fs::set_permissions(&cache_path, std::fs::Permissions::from_mode(bad_mode)).unwrap();
            assert_eq!(
                load_private_ics_cache_at(&cache_path),
                None,
                "cache mode={bad_mode:o} must be rejected"
            );
        }
        std::fs::set_permissions(&cache_path, std::fs::Permissions::from_mode(0o600)).unwrap();

        // Symlinked cache refused via O_NOFOLLOW.
        let clink = dir.join("cache-link.ics");
        std::os::unix::fs::symlink(&cache_path, &clink).unwrap();
        assert_eq!(load_private_ics_cache_at(&clink), None);

        // Old v1 unbound header rejected.
        let v1_path = dir.join("cache-v1.ics");
        write_private(
            &v1_path,
            "# matcha-private-ics-v1\tfetched=1700000000\terr=none\nBEGIN:VCALENDAR\r\nEND:VCALENDAR\r\n",
        ).unwrap();
        assert_eq!(load_private_ics_cache_at(&v1_path), None);

        clear_private_ics_url_at(&url_path, &cache_path).unwrap();
        assert_eq!(load_private_ics_url_at(&url_path), Ok(None));
        assert_eq!(load_private_ics_cache_at(&cache_path), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn private_ics_cache_ttl_stale_and_refresh_fallback() {
        let dir = std::env::temp_dir()
            .join(format!("matcha-priv-ics-cache-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let url_path = dir.join("url.txt");
        let cache_path = dir.join("cache.ics");
        save_private_ics_url_at(&url_path, "https://example.com/private/fixture.ics").unwrap();

        let fixture = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\n\
            BEGIN:VEVENT\r\nUID:p1\r\nSUMMARY:Private Standup\r\n\
            DTSTART:20261224T170000Z\r\nDTEND:20261224T173000Z\r\nLOCATION:Zoom\r\nEND:VEVENT\r\n\
            BEGIN:VEVENT\r\nUID:p2\r\nSUMMARY:Holiday Dinner\r\n\
            DTSTART;VALUE=DATE:20261225\r\nEND:VEVENT\r\n\
            BEGIN:VEVENT\r\nUID:p3\r\nSUMMARY:Weekly Sync\r\n\
            DTSTART:20261224T090000\r\nRRULE:FREQ=WEEKLY;COUNT=2\r\nEND:VEVENT\r\n\
            END:VCALENDAR\r\n";
        let today = days_from_civil(2026, 12, 24);
        let t0 = 1_798_000_000i64;

        // 1. Cold cache fetches and parses fixture events.
        let mut called = 0;
        let r1 = refresh_private_ics_with(
            &url_path, &cache_path, today, 60, -420, t0, false,
            |_| { called += 1; Ok(fixture.into()) },
        );
        assert_eq!(called, 1);
        assert!(r1.has_source && !r1.stale);
        assert_eq!(r1.events.len(), 4, "{:?}", r1.events);
        assert!(r1.events.iter().all(|e| e.source == PRIVATE_ICS_SOURCE_LABEL));
        let standup = r1.events.iter().find(|e| e.title == "Private Standup").unwrap();
        assert_eq!(standup.start_min, Some(10 * 60)); // 17:00Z at UTC-7 = 10:00 AM
        assert_eq!(standup.location, "Zoom");
        assert!(r1.state.label(t0 + 120).contains("Updated 2m ago"));

        // 2. Within TTL: cache hit, fetcher not called.
        let r2 = refresh_private_ics_with(
            &url_path, &cache_path, today, 60, -420, t0 + 300, false,
            |_| { called += 1; Err(PrivateIcsError::FetchFailed) },
        );
        assert_eq!(called, 1, "cache hit inside TTL");
        assert!(r2.has_source && !r2.stale);
        assert_eq!(r2.events.len(), 4);

        // 3. Past TTL + fetch failure: keeps cached events, labeled Stale.
        let r3 = refresh_private_ics_with(
            &url_path, &cache_path, today, 60, -420, t0 + PRIVATE_ICS_CACHE_TTL_SECS + 60, false,
            |_| { called += 1; Err(PrivateIcsError::Timeout) },
        );
        assert_eq!(called, 2, "expired cache triggers refresh");
        assert!(r3.has_source && r3.stale);
        assert_eq!(r3.events.len(), 4);
        let lbl3 = r3.state.label(t0 + PRIVATE_ICS_CACHE_TTL_SECS + 60);
        assert!(lbl3.contains("Stale") && lbl3.contains("timed out"), "{lbl3}");

        // 4. Force refresh inside TTL still fetches.
        let r4 = refresh_private_ics_with(
            &url_path, &cache_path, today, 60, -420, t0 + PRIVATE_ICS_CACHE_TTL_SECS + 90, true,
            |_| { called += 1; Ok(fixture.into()) },
        );
        assert_eq!(called, 3);
        assert!(r4.has_source && !r4.stale);
        assert_eq!(r4.state, PrivateIcsState::Synced {
            fetched_unix: t0 + PRIVATE_ICS_CACHE_TTL_SECS + 90,
            stale: false,
        });

        // 5. Clock skew (future timestamp) is not treated as fresh.
        let c = PrivateIcsCache {
            fetched_unix: t0 + 9999,
            source_hash: sha256_hex(b"test"),
            ics_text: fixture.into(),
            last_error: None,
        };
        assert!(!c.is_fresh(t0));
        assert!(c.stale_label(t0).starts_with("Stale"));

        // 6. Failed forced refresh within TTL marks cache NOT fresh so next
        // ordinary refresh retries instead of falsely reporting Synced.
        let r5 = refresh_private_ics_with(
            &url_path, &cache_path, today, 60, -420, t0 + PRIVATE_ICS_CACHE_TTL_SECS + 100, true,
            |_| { called += 1; Err(PrivateIcsError::FetchFailed) },
        );
        assert!(r5.stale);
        let saved_err_cache = load_private_ics_cache_at(&cache_path).unwrap();
        assert_eq!(saved_err_cache.last_error, Some(PrivateIcsError::FetchFailed));
        assert!(!saved_err_cache.is_fresh(t0 + PRIVATE_ICS_CACHE_TTL_SECS + 105));
        assert!(saved_err_cache.stale_label(t0 + PRIVATE_ICS_CACHE_TTL_SECS + 105).starts_with("Stale"));
        let r6 = refresh_private_ics_with(
            &url_path, &cache_path, today, 60, -420, t0 + PRIVATE_ICS_CACHE_TTL_SECS + 110, false,
            |_| { called += 1; Err(PrivateIcsError::FetchFailed) },
        );
        assert_eq!(called, 5, "ordinary refresh must retry after recorded last_error");
        assert!(r6.stale);
        assert!(matches!(r6.state, PrivateIcsState::Error { error: PrivateIcsError::FetchFailed, cached_fetched_unix: Some(_) }));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn private_ics_fetch_bounded_safe_no_argv_url_and_redirects() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir()
            .join(format!("matcha-priv-ics-fetch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let mk_script = |name: &str, body: &str| {
            let p = dir.join(name);
            std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
            p
        };

        let secret_url = validate_private_ics_url(
            "https://calendar.example.com/private/MY_SECRET_TOKEN_XYZ/basic.ics"
        ).unwrap();

        // 1. Check argv has NO URL/token, stdin has `-K -` url line, stderr ignored.
        let argv_log = dir.join("argv.log");
        let stdin_log = dir.join("stdin.log");
        let ok_curl = mk_script("curl_ok", &format!(
            "printf '%s\\n' \"$@\" > {argv}\n\
             cat > {stdin}\n\
             echo 'LEAKED_STDERR MY_SECRET_TOKEN_XYZ' >&2\n\
             printf 'HTTP/1.1 200 Connection established\\r\\n\\r\\n'\n\
             printf 'HTTP/2 200 \\r\\ncontent-type: text/calendar\\r\\n\\r\\n'\n\
             printf 'BEGIN:VCALENDAR\\r\\nBEGIN:VEVENT\\r\\nSUMMARY:Hi\\r\\nDTSTART:20261224T120000Z\\r\\nEND:VEVENT\\r\\nEND:VCALENDAR\\r\\n'",
            argv = argv_log.display(),
            stdin = stdin_log.display(),
        ));
        let public_resolver = |_: &str, _: u16, _: std::time::Instant| {
            Ok(vec![std::net::IpAddr::V4(std::net::Ipv4Addr::new(93, 184, 216, 34))])
        };
        let body = fetch_private_ics_with_resolver(
            ok_curl.to_str().unwrap(),
            &secret_url,
            std::time::Duration::from_secs(3),
            4096,
            3,
            public_resolver,
        ).unwrap();
        assert!(is_valid_ics(&body));
        let argv_text = std::fs::read_to_string(&argv_log).unwrap();
        assert!(!argv_text.contains("MY_SECRET_TOKEN_XYZ"), "token leaked in argv: {argv_text}");
        assert!(!argv_text.contains("calendar.example.com"), "host leaked in argv: {argv_text}");
        assert!(!argv_text.contains("93.184.216.34"), "resolved IP leaked in argv: {argv_text}");
        assert!(argv_text.contains("--proto") && argv_text.contains("=https"));
        assert!(argv_text.contains("-q"), "first arg disables curlrc");
        assert!(argv_text.lines().next() == Some("-q"));
        let stdin_text = std::fs::read_to_string(&stdin_log).unwrap();
        assert!(stdin_text.contains("url = \"https://calendar.example.com/private/MY_SECRET_TOKEN_XYZ/basic.ics\""));
        assert!(stdin_text.contains("noproxy = \"*\""));
        assert!(stdin_text.contains("resolve = \"calendar.example.com:443:93.184.216.34\""));

        // 1b. DNS resolving to private/loopback or mixed public+loopback is blocked.
        let bad_resolver = |_: &str, _: u16, _: std::time::Instant| {
            Ok(vec![
                std::net::IpAddr::V4(std::net::Ipv4Addr::new(93, 184, 216, 34)),
                std::net::IpAddr::V4(std::net::Ipv4Addr::new(127, 0, 0, 1)),
            ])
        };
        assert_eq!(
            fetch_private_ics_with_resolver(
                ok_curl.to_str().unwrap(), &secret_url,
                std::time::Duration::from_secs(3), 4096, 3, bad_resolver,
            ),
            Err(PrivateIcsError::UnsafeHost)
        );
        // 1c. Redirect hop re-validates DNS and blocks DNS rebinding to metadata IP.
        let hop_calls = std::cell::Cell::new(0u32);
        let rebind_resolver = |_: &str, _: u16, _: std::time::Instant| {
            let n = hop_calls.get();
            hop_calls.set(n + 1);
            if n == 0 {
                Ok(vec![std::net::IpAddr::V4(std::net::Ipv4Addr::new(93, 184, 216, 34))])
            } else {
                Ok(vec![std::net::IpAddr::V4(std::net::Ipv4Addr::new(169, 254, 169, 254))])
            }
        };
        let rebind_redir = mk_script("curl_rebind",
            "cat >/dev/null\nprintf 'HTTP/1.1 302 Found\\r\\nLocation: https://rebind.example.com/cal.ics\\r\\n\\r\\n'");
        assert_eq!(
            fetch_private_ics_with_resolver(
                rebind_redir.to_str().unwrap(), &secret_url,
                std::time::Duration::from_secs(3), 4096, 3, rebind_resolver,
            ),
            Err(PrivateIcsError::UnsafeRedirect)
        );
        assert_eq!(hop_calls.get(), 2, "DNS must be re-validated on redirect hop");

        // 1d. IPv6 DNS pin is bracketed properly in curl config.
        let v6_stdin = dir.join("v6_stdin.log");
        let v6_curl = mk_script("curl_v6", &format!(
            "cat > {}\nprintf 'HTTP/1.1 200 OK\\r\\n\\r\\nBEGIN:VCALENDAR\\r\\nEND:VCALENDAR\\r\\n'",
            v6_stdin.display()
        ));
        let v6_resolver = |_: &str, _: u16, _: std::time::Instant| {
            Ok(vec!["2606:2800:220:1:248:1893:25c8:1946".parse().unwrap()])
        };
        assert!(fetch_private_ics_with_resolver(
            v6_curl.to_str().unwrap(), &secret_url,
            std::time::Duration::from_secs(3), 4096, 3, v6_resolver,
        ).is_ok());
        assert!(std::fs::read_to_string(&v6_stdin).unwrap()
            .contains("resolve = \"calendar.example.com:443:[2606:2800:220:1:248:1893:25c8:1946]\""));

        // 2. HTTPS redirect followed (1 hop), relative redirect supported.
        let count_file = dir.join("hops");
        let redir_ok = mk_script("curl_redir_ok", &format!(
            "cat >/dev/null\n\
             if [ ! -f {c} ]; then\n\
               echo 1 > {c}\n\
               printf 'HTTP/1.1 302 Found\\r\\nLocation: /next/cal.ics\\r\\n\\r\\n'\n\
             else\n\
               printf 'HTTP/1.1 200 OK\\r\\n\\r\\nBEGIN:VCALENDAR\\r\\nEND:VCALENDAR\\r\\n'\n\
             fi",
            c = count_file.display(),
        ));
        assert!(fetch_private_ics_with_resolver(
            redir_ok.to_str().unwrap(), &secret_url,
            std::time::Duration::from_secs(3), 4096, 3, public_resolver,
        ).is_ok());

        // 3. Redirect to http:// blocked.
        let redir_http = mk_script("curl_redir_http",
            "cat >/dev/null\nprintf 'HTTP/1.1 302 Found\\r\\nLocation: http://evil.example/a.ics\\r\\n\\r\\n'");
        assert_eq!(
            fetch_private_ics_with_resolver(
                redir_http.to_str().unwrap(), &secret_url,
                std::time::Duration::from_secs(3), 4096, 3, public_resolver,
            ),
            Err(PrivateIcsError::UnsafeRedirect)
        );

        // 4. Redirect to loopback IP blocked.
        let redir_loop = mk_script("curl_redir_loop",
            "cat >/dev/null\nprintf 'HTTP/1.1 302 Found\\r\\nLocation: https://127.0.0.1/secret\\r\\n\\r\\n'");
        assert_eq!(
            fetch_private_ics_with_resolver(
                redir_loop.to_str().unwrap(), &secret_url,
                std::time::Duration::from_secs(3), 4096, 3, public_resolver,
            ),
            Err(PrivateIcsError::UnsafeRedirect)
        );

        // 5. Too many redirects blocked.
        let redir_many = mk_script("curl_redir_many",
            "cat >/dev/null\nprintf 'HTTP/1.1 302 Found\\r\\nLocation: https://calendar.example.com/loop\\r\\n\\r\\n'");
        assert_eq!(
            fetch_private_ics_with_resolver(
                redir_many.to_str().unwrap(), &secret_url,
                std::time::Duration::from_secs(3), 4096, 2, public_resolver,
            ),
            Err(PrivateIcsError::TooManyRedirects)
        );

        // 6. Oversized response rejected (both Content-Length-less body cap and huge stream).
        let big = mk_script("curl_big",
            "cat >/dev/null\nprintf 'HTTP/1.1 200 OK\\r\\n\\r\\n'\nhead -c 200000 /dev/zero | tr '\\0' 'A'");
        assert_eq!(
            fetch_private_ics_with_resolver(
                big.to_str().unwrap(), &secret_url,
                std::time::Duration::from_secs(3), 1024, 3, public_resolver,
            ),
            Err(PrivateIcsError::TooLarge)
        );

        // 7. Hung process times out quickly.
        let slow = mk_script("curl_slow", "cat >/dev/null\nsleep 30");
        let t0 = std::time::Instant::now();
        assert_eq!(
            fetch_private_ics_with_resolver(
                slow.to_str().unwrap(), &secret_url,
                std::time::Duration::from_millis(250), 4096, 3, public_resolver,
            ),
            Err(PrivateIcsError::Timeout)
        );
        assert!(t0.elapsed() < std::time::Duration::from_secs(5));

        // 8. Non-ICS 200 response rejected.
        let html = mk_script("curl_html",
            "cat >/dev/null\nprintf 'HTTP/1.1 200 OK\\r\\n\\r\\n<html>nope</html>'");
        assert_eq!(
            fetch_private_ics_with_resolver(
                html.to_str().unwrap(), &secret_url,
                std::time::Duration::from_secs(3), 4096, 3, public_resolver,
            ),
            Err(PrivateIcsError::InvalidCalendar)
        );

        // 9. HTTP 404/500 returns redacted FetchFailed (no status/body/url).
        let err_404 = mk_script("curl_404",
            "cat >/dev/null\nprintf 'HTTP/1.1 404 Not Found\\r\\n\\r\\nMY_SECRET_TOKEN_XYZ'");
        assert_eq!(
            fetch_private_ics_with_resolver(
                err_404.to_str().unwrap(), &secret_url,
                std::time::Duration::from_secs(3), 4096, 3, public_resolver,
            ),
            Err(PrivateIcsError::FetchFailed)
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
    #[test]
    fn weather_full_response_with_units_and_null_extrema() {
        // Real Open-Meteo shape: *_units objects (same key names,
        // string values) precede the data objects.
        let json = r#"{"latitude":35.08,"longitude":-106.65,
            "current_units":{"time":"iso8601","temperature_2m":"°F","weather_code":"wmo code"},
            "current":{"time":"2026-12-24T17:00","temperature_2m":41.2,"weather_code":3},
            "daily_units":{"time":"iso8601","temperature_2m_max":"°F","temperature_2m_min":"°F"},
            "daily":{"time":["2026-12-24"],"temperature_2m_max":[52.1],"temperature_2m_min":[28.4]}}"#;
        let w = parse_open_meteo(json, "Albuquerque", 1000).unwrap();
        assert!((w.temp_f - 41.2).abs() < 0.01);
        assert_eq!(w.condition, "Overcast");
        assert_eq!(w.high_low_label(), "H:52° L:28°");
        // Missing/null extrema stay unavailable, never = current temp.
        let json2 = r#"{"current":{"temperature_2m":41.2,"weather_code":0},
            "daily":{"temperature_2m_max":[null],"temperature_2m_min":[]}}"#;
        let w2 = parse_open_meteo(json2, "X", 0).unwrap();
        assert_eq!(w2.high_f, None);
        assert_eq!(w2.low_f, None);
        assert_eq!(w2.high_low_label(), "");
        let json3 = r#"{"current":{"temperature_2m":41.2}}"#;
        assert_eq!(parse_open_meteo(json3, "X", 0).unwrap().high_f, None);
        // Trailing garbage and unit-string-as-temp are rejected.
        assert!(parse_open_meteo("{\"current\":{\"temperature_2m\":1}} junk", "X", 0).is_none());
        assert!(parse_open_meteo(
            "{\"current_units\":{\"temperature_2m\":\"F\"}}", "X", 0).is_none());
    }

    #[cfg(unix)]
    #[test]
    fn write_private_0600_from_creation_parent_untouched() {
        use std::os::unix::fs::PermissionsExt;
        let base = std::env::temp_dir()
            .join(format!("matcha-write-private-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        std::fs::set_permissions(&base, std::fs::Permissions::from_mode(0o755)).unwrap();
        let path = base.join("usage.txt");
        write_private(&path, "secret-ish").unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "file created private");
        let dmode = std::fs::metadata(&base).unwrap().permissions().mode() & 0o777;
        assert_eq!(dmode, 0o755, "existing parent permissions untouched");
        // Overwrite keeps 0600 and leaves no temp litter.
        write_private(&path, "v2").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "v2");
        assert_eq!(std::fs::read_dir(&base).unwrap().count(), 1);
        // A directory we create gets 0700.
        let nested = base.join("newdir").join("usage.txt");
        write_private(&nested, "x").unwrap();
        let nmode = std::fs::metadata(base.join("newdir")).unwrap()
            .permissions().mode() & 0o777;
        assert_eq!(nmode, 0o700);
        let _ = std::fs::remove_dir_all(&base);
    }
    #[test]
    fn calendar_elapsed_malformed_and_recurrence() {
        let today = days_from_civil(2026, 12, 24);
        let mk = |min: Option<u32>, dur: u32| CalEvent {
            id: "x".into(), title: "T".into(), start_days: today,
            start_min: min, duration_min: dur,
            source: "s".into(), location: String::new(),
        };
        // 09:00-10:00 at 18:00 is elapsed; ongoing and later count.
        assert!(!mk(Some(540), 60).is_upcoming(today, 18 * 60));
        assert!(mk(Some(17 * 60 + 30), 60).is_upcoming(today, 18 * 60));
        assert!(mk(Some(19 * 60), 60).is_upcoming(today, 18 * 60));
        assert!(mk(None, 1440).is_upcoming(today, 23 * 60));
        // Malformed ICS is not a source; empty VCALENDAR is.
        assert!(!is_valid_ics("hello\nSUMMARY:x\n"));
        assert!(!is_valid_ics(""));
        assert!(is_valid_ics("BEGIN:VCALENDAR\nEND:VCALENDAR\n"));
        // Monthly keeps day-of-month, skips short months (no drift).
        let ics = "BEGIN:VCALENDAR\nBEGIN:VEVENT\nUID:m\nSUMMARY:Rent\n\
                   DTSTART:20260131T090000\nRRULE:FREQ=MONTHLY\nEND:VEVENT\nEND:VCALENDAR\n";
        let evs = parse_ics(ics, "t", days_from_civil(2026, 1, 1),
                            days_from_civil(2026, 6, 1), 0);
        let days: Vec<(i32, u32, u32)> = evs.iter()
            .map(|e| civil_from_days(e.start_days)).collect();
        assert_eq!(days, [(2026, 1, 31), (2026, 3, 31), (2026, 5, 31)]);
        // Yearly Feb 29 only in leap years.
        let ics = "BEGIN:VCALENDAR\nBEGIN:VEVENT\nUID:y\nSUMMARY:Leap\n\
                   DTSTART:20240229T090000\nRRULE:FREQ=YEARLY\nEND:VEVENT\nEND:VCALENDAR\n";
        let evs = parse_ics(ics, "t", days_from_civil(2024, 1, 1),
                            days_from_civil(2033, 1, 1), 0);
        let years: Vec<i32> = evs.iter()
            .map(|e| civil_from_days(e.start_days).0).collect();
        assert_eq!(years, [2024, 2028, 2032]);
        // Daily series started years ago still reaches the window,
        // and COUNT is honored from DTSTART.
        let ics = "BEGIN:VCALENDAR\nBEGIN:VEVENT\nUID:d\nSUMMARY:Daily\n\
                   DTSTART:20200101T090000\nRRULE:FREQ=DAILY\nEND:VEVENT\n\
                   BEGIN:VEVENT\nUID:c\nSUMMARY:Counted\n\
                   DTSTART:20200101T090000\nRRULE:FREQ=DAILY;COUNT=10\nEND:VEVENT\n\
                   END:VCALENDAR\n";
        let evs = parse_ics(ics, "t", today - 2, today + 2, 0);
        assert_eq!(evs.iter().filter(|e| e.title == "Daily").count(), 5);
        assert_eq!(evs.iter().filter(|e| e.title == "Counted").count(), 0);
        // Weekly BYDAY + EXDATE.
        let ics = "BEGIN:VCALENDAR\nBEGIN:VEVENT\nUID:w\nSUMMARY:Gym\n\
                   DTSTART:20261221T070000\nRRULE:FREQ=WEEKLY;BYDAY=MO,WE,FR\n\
                   EXDATE:20261225T070000\nEND:VEVENT\nEND:VCALENDAR\n";
        // 2026-12-21 is a Monday; window Mon..next Mon.
        let evs = parse_ics(ics, "t", days_from_civil(2026, 12, 21),
                            days_from_civil(2026, 12, 28), 0);
        let dom: Vec<u32> = evs.iter()
            .map(|e| civil_from_days(e.start_days).2).collect();
        assert_eq!(dom, [21, 23, 28], "Fri 25 excluded by EXDATE");
        // Monthly ordinal BYDAY: second Tuesday.
        let ics = "BEGIN:VCALENDAR\nBEGIN:VEVENT\nUID:o\nSUMMARY:Board\n\
                   DTSTART:20261208T100000\nRRULE:FREQ=MONTHLY;BYDAY=2TU\n\
                   END:VEVENT\nEND:VCALENDAR\n";
        let evs = parse_ics(ics, "t", days_from_civil(2026, 12, 1),
                            days_from_civil(2027, 3, 1), 0);
        let dom: Vec<(u32, u32)> = evs.iter()
            .map(|e| { let (_, m, d) = civil_from_days(e.start_days); (m, d) })
            .collect();
        assert_eq!(dom, [(12, 8), (1, 12), (2, 9)]);
    }
    #[test]
    fn battery_states_keep_real_percent() {
        let base = std::env::temp_dir()
            .join(format!("matcha-batt-test-{}", std::process::id()));
        let bat = base.join("BAT0");
        std::fs::create_dir_all(&bat).unwrap();
        std::fs::write(bat.join("type"), "Battery\n").unwrap();
        for (cap, status, want) in [
            ("10", "Charging", BatteryState::Charging),
            ("50", "Charging", BatteryState::Charging),
            ("100", "Full", BatteryState::Full),
            ("80", "Not charging", BatteryState::NotCharging),
            ("42", "Discharging", BatteryState::Discharging),
        ] {
            std::fs::write(bat.join("capacity"), cap).unwrap();
            std::fs::write(bat.join("status"), status).unwrap();
            let st = battery_status_in(&base).unwrap();
            assert_eq!(st.percent, cap.parse::<u8>().unwrap(), "{status}");
            assert_eq!(st.state, want, "{status}");
            assert_eq!(st.charging(), want == BatteryState::Charging);
        }
        let _ = std::fs::remove_dir_all(&base);
    }
    #[cfg(unix)]
    #[test]
    fn media_probe_times_out_on_hung_player() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir()
            .join(format!("matcha-media-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let fake = dir.join("playerctl");
        std::fs::write(&fake, "#!/bin/sh\nsleep 30\n").unwrap();
        std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
        let t0 = std::time::Instant::now();
        let st = probe_media_with(fake.to_str().unwrap(),
                                  std::time::Duration::from_millis(200));
        assert_eq!(st, MediaState::NotPlaying);
        assert!(t0.elapsed() < std::time::Duration::from_secs(5),
                "hung playerctl bounded: {:?}", t0.elapsed());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sha256_known_vector() {
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn private_ics_cache_source_binding_prevents_cross_calendar_leak() {
        let dir = std::env::temp_dir()
            .join(format!("matcha-priv-ics-bind-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let url_path = dir.join("url.txt");
        let cache_path = dir.join("cache.ics");
        let today = days_from_civil(2026, 12, 24);
        let t0 = 1_798_000_000i64;
        let cal_a = "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:a1\r\nSUMMARY:Secret A\r\nDTSTART:20261224T170000Z\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";

        save_private_ics_url_with_cache_at(&url_path, &cache_path, "https://a.example.com/cal-a.ics").unwrap();
        let r1 = refresh_private_ics_with(
            &url_path, &cache_path, today, 60, 0, t0, false,
            |_| Ok(cal_a.into()),
        );
        assert_eq!(r1.events.len(), 1);
        assert_eq!(r1.events[0].title, "Secret A");

        // Replace URL A with URL B: cache is removed immediately.
        save_private_ics_url_with_cache_at(&url_path, &cache_path, "https://b.example.com/cal-b.ics").unwrap();
        assert_eq!(load_private_ics_cache_at(&cache_path), None);

        // Even if URL A's cache file were somehow still on disk when B fails,
        // source_hash mismatch rejects it and deletes it.
        let url_a = validate_private_ics_url("https://a.example.com/cal-a.ics").unwrap();
        save_private_ics_cache_at(&cache_path, &PrivateIcsCache {
            fetched_unix: t0,
            source_hash: url_a.source_hash(),
            ics_text: cal_a.into(),
            last_error: None,
        }).unwrap();
        let r2 = refresh_private_ics_with(
            &url_path, &cache_path, today, 60, 0, t0 + 10, false,
            |_| Err(PrivateIcsError::FetchFailed),
        );
        assert!(r2.events.is_empty(), "A's events must NEVER leak under B");
        assert!(!r2.has_source && !r2.stale);
        assert_eq!(load_private_ics_cache_at(&cache_path), None, "mismatched cache removed");

        // In-flight worker race: clearing URL during fetch must not resurrect cache.
        let r3 = refresh_private_ics_with(
            &url_path, &cache_path, today, 60, 0, t0 + 20, true,
            |_| {
                clear_private_ics_url_at(&url_path, &cache_path).unwrap();
                Ok(cal_a.into())
            },
        );
        assert!(r3.events.is_empty());
        assert_eq!(r3.state, PrivateIcsState::NotConfigured);
        assert_eq!(load_private_ics_cache_at(&cache_path), None);

        // In-flight worker race: replacing URL during fetch must not write old cache.
        save_private_ics_url_with_cache_at(&url_path, &cache_path, "https://a.example.com/cal-a.ics").unwrap();
        let r4 = refresh_private_ics_with(
            &url_path, &cache_path, today, 60, 0, t0 + 30, true,
            |_| {
                save_private_ics_url_with_cache_at(&url_path, &cache_path, "https://b.example.com/cal-b.ics").unwrap();
                Ok(cal_a.into())
            },
        );
        assert!(r4.events.is_empty());
        assert_eq!(r4.state, PrivateIcsState::ConfiguredNotSynced);
        assert_eq!(load_private_ics_cache_at(&cache_path), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ics_malformed_utf8_and_event_limits_never_panic_or_explode() {
        let today = days_from_civil(2026, 12, 24);
        // Multi-byte UTF-8 inside DTSTART and RRULE BYDAY must not panic.
        let hostile = "BEGIN:VCALENDAR\r\n\
            BEGIN:VEVENT\r\nUID:u1\r\nSUMMARY:Bad UTF8\r\nDTSTART:2026é123T000000Z\r\nEND:VEVENT\r\n\
            BEGIN:VEVENT\r\nUID:u2\r\nSUMMARY:Bad BYDAY\r\nDTSTART:20261224T120000Z\r\nRRULE:FREQ=MONTHLY;BYDAY=2é\r\nEND:VEVENT\r\n\
            BEGIN:VEVENT\r\nUID:u3\r\nSUMMARY:Bad Date\r\nDTSTART:20260231T120000Z\r\nEND:VEVENT\r\n\
            BEGIN:VEVENT\r\nUID:u4\r\nSUMMARY:Huge Interval\r\nDTSTART:20261224T120000Z\r\nRRULE:FREQ=YEARLY;INTERVAL=999999999999\r\nEND:VEVENT\r\n\
            END:VCALENDAR\r\n";
        let evs = parse_ics_bounded(hostile, "Private ICS", today - 31, today + 60, 0, 100);
        // u1/u3 dropped (invalid datetime), u2/u4 fall back safely without panic.
        assert!(evs.iter().all(|e| e.title != "Bad UTF8" && e.title != "Bad Date"));

        // Repeated END:VEVENT lines must NOT duplicate the previous event.
        let mut spam = String::from("BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:s1\r\nSUMMARY:Once\r\nDTSTART:20261224T120000Z\r\n");
        for _ in 0..1000 {
            spam.push_str("END:VEVENT\r\n");
        }
        spam.push_str("END:VCALENDAR\r\n");
        let spam_evs = parse_ics_bounded(&spam, "Private ICS", today - 31, today + 60, 0, 100);
        assert_eq!(spam_evs.len(), 1, "stray END:VEVENT must be ignored");

        // Aggregate event cap enforced during parsing.
        let mut many = String::from("BEGIN:VCALENDAR\r\n");
        for i in 0..200 {
            many.push_str(&format!(
                "BEGIN:VEVENT\r\nUID:m{i}\r\nSUMMARY:Ev {i}\r\nDTSTART:20261224T120000Z\r\nEND:VEVENT\r\n"
            ));
        }
        many.push_str("END:VCALENDAR\r\n");
        let capped = parse_ics_bounded(&many, "Private ICS", today - 31, today + 60, 0, 25);
        assert_eq!(capped.len(), 25, "aggregate event cap must hold");

        // Unicode scheme lookalike (long s -> 's') must not panic validate_private_ics_url.
        assert_eq!(
            validate_private_ics_url("http\u{017f}://example.com/cal.ics"),
            Err(PrivateIcsError::InsecureScheme)
        );
    }

    #[test]
    fn private_ics_clear_or_replace_during_parse_never_resurrects_cache() {
        let dir = std::env::temp_dir()
            .join(format!("matcha-priv-ics-parse-race-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let url_path = dir.join("url.txt");
        let cache_path = dir.join("cache.ics");
        let today = days_from_civil(2026, 12, 24);
        let t0 = 1_798_000_000i64;
        let cal_a = "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:a1\r\nSUMMARY:Secret A\r\nDTSTART:20261224T170000Z\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";

        // 1) Clearing URL during parsing (after pre-parse URL check) must not write cache.
        save_private_ics_url_with_cache_at(&url_path, &cache_path, "https://a.example.com/cal-a.ics").unwrap();
        let r_clear = refresh_private_ics_with_hooks(
            &url_path, &cache_path, today, 60, 0, t0, true, MAX_ICS_EVENTS,
            |_| Ok(cal_a.into()),
            |text, src, from, to, off, cap| {
                clear_private_ics_url_at(&url_path, &cache_path).unwrap();
                parse_ics_checked(text, src, from, to, off, cap)
            },
        );
        assert!(r_clear.events.is_empty());
        assert_eq!(r_clear.state, PrivateIcsState::NotConfigured);
        assert!(!r_clear.has_source && !r_clear.stale);
        assert_eq!(load_private_ics_cache_at(&cache_path), None, "cleared cache must not resurrect");

        // 2) Replacing URL during parsing must not write old URL's cache or return old events.
        save_private_ics_url_with_cache_at(&url_path, &cache_path, "https://a.example.com/cal-a.ics").unwrap();
        let r_replace = refresh_private_ics_with_hooks(
            &url_path, &cache_path, today, 60, 0, t0 + 10, true, MAX_ICS_EVENTS,
            |_| Ok(cal_a.into()),
            |text, src, from, to, off, cap| {
                save_private_ics_url_with_cache_at(&url_path, &cache_path, "https://b.example.com/cal-b.ics").unwrap();
                parse_ics_checked(text, src, from, to, off, cap)
            },
        );
        assert!(r_replace.events.is_empty());
        assert_eq!(r_replace.state, PrivateIcsState::ConfiguredNotSynced);
        assert!(!r_replace.has_source && !r_replace.stale);
        assert_eq!(load_private_ics_cache_at(&cache_path), None, "replaced URL must not get old cache");

        // 3) Clearing URL during fallback_from_cache parse must neither write error cache nor leak stale events.
        save_private_ics_url_with_cache_at(&url_path, &cache_path, "https://a.example.com/cal-a.ics").unwrap();
        let url_a = load_private_ics_url_at(&url_path).unwrap().unwrap();
        save_private_ics_cache_at(&cache_path, &PrivateIcsCache {
            fetched_unix: t0,
            source_hash: url_a.source_hash(),
            ics_text: cal_a.into(),
            last_error: None,
        }).unwrap();
        let r_fallback = refresh_private_ics_with_hooks(
            &url_path, &cache_path, today, 60, 0, t0 + 20, true, MAX_ICS_EVENTS,
            |_| Err(PrivateIcsError::FetchFailed),
            |text, src, from, to, off, cap| {
                clear_private_ics_url_at(&url_path, &cache_path).unwrap();
                parse_ics_checked(text, src, from, to, off, cap)
            },
        );
        assert!(r_fallback.events.is_empty());
        assert_eq!(r_fallback.state, PrivateIcsState::NotConfigured);
        assert!(!r_fallback.has_source && !r_fallback.stale);
        assert_eq!(load_private_ics_cache_at(&cache_path), None, "fallback must not resurrect cleared cache");

        // 4) Shared file lock serializes refresh write against an active clear holder.
        save_private_ics_url_with_cache_at(&url_path, &cache_path, "https://a.example.com/cal-a.ics").unwrap();
        let (entered_tx, entered_rx) = std::sync::mpsc::channel();
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        let url_p = url_path.clone();
        let cache_p = cache_path.clone();
        let lock = acquire_private_ics_lock(&url_path, true).unwrap();
        let worker = std::thread::spawn(move || {
            let r = refresh_private_ics_with_hooks(
                &url_p, &cache_p, today, 60, 0, t0 + 30, true, MAX_ICS_EVENTS,
                |_| Ok(cal_a.into()),
                |text, src, from, to, off, cap| {
                    let _ = entered_tx.send(());
                    parse_ics_checked(text, src, from, to, off, cap)
                },
            );
            let _ = done_tx.send(r);
        });
        // Worker blocks on initial lock until we remove the URL and release the lock.
        let _ = entered_rx.try_recv();
        remove_file_if_exists(&cache_path).unwrap();
        remove_file_if_exists(&url_path).unwrap();
        drop(lock);
        let r_locked = done_rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
        worker.join().unwrap();
        assert!(r_locked.events.is_empty());
        assert_eq!(r_locked.state, PrivateIcsState::NotConfigured);
        assert_eq!(load_private_ics_cache_at(&cache_path), None);

        // 5) Lock held during post-parse write waits until clear completes and sees cleared URL.
        save_private_ics_url_with_cache_at(&url_path, &cache_path, "https://a.example.com/cal-a.ics").unwrap();
        let (parsed_tx, parsed_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let (done2_tx, done2_rx) = std::sync::mpsc::channel();
        let url_p2 = url_path.clone();
        let cache_p2 = cache_path.clone();
        let worker2 = std::thread::spawn(move || {
            let r = refresh_private_ics_with_hooks(
                &url_p2, &cache_p2, today, 60, 0, t0 + 40, true, MAX_ICS_EVENTS,
                |_| Ok(cal_a.into()),
                |text, src, from, to, off, cap| {
                    let res = parse_ics_checked(text, src, from, to, off, cap);
                    let _ = parsed_tx.send(());
                    let _ = release_rx.recv();
                    res
                },
            );
            let _ = done2_tx.send(r);
        });
        parsed_rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
        let lock2 = acquire_private_ics_lock(&url_path, true).unwrap();
        let _ = release_tx.send(());
        // Worker must block waiting for lock2 rather than writing cache.
        assert!(
            done2_rx.recv_timeout(std::time::Duration::from_millis(120)).is_err(),
            "refresh must wait on shared file lock before cache write"
        );
        remove_file_if_exists(&cache_path).unwrap();
        remove_file_if_exists(&url_path).unwrap();
        drop(lock2);
        let r_locked2 = done2_rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
        worker2.join().unwrap();
        assert!(r_locked2.events.is_empty());
        assert_eq!(r_locked2.state, PrivateIcsState::NotConfigured);
        assert_eq!(load_private_ics_cache_at(&cache_path), None, "post-parse lock must prevent resurrection");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn private_ics_partial_storage_failure_orders_cache_delete_first() {
        let dir = std::env::temp_dir()
            .join(format!("matcha-priv-ics-partial-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let url_path = dir.join("url.txt");
        let cache_dir_as_file = dir.join("cache-dir.ics");
        let url_a = "https://a.example.com/cal-a.ics";
        let url_b = "https://b.example.com/cal-b.ics";

        save_private_ics_url_at(&url_path, url_a).unwrap();
        // Make cache_path a non-empty directory so remove_file(cache_path) fails.
        std::fs::create_dir_all(cache_dir_as_file.join("blocker")).unwrap();

        // save with changed URL must fail deleting cache FIRST and keep URL A intact.
        let save_err = save_private_ics_url_with_cache_at(&url_path, &cache_dir_as_file, url_b);
        assert_eq!(save_err, Err(PrivateIcsError::StorageFailed));
        assert_eq!(
            load_private_ics_url_at(&url_path).unwrap().unwrap().as_str(),
            url_a,
            "URL must not change when cache deletion fails"
        );

        // clear must still remove URL even when cache deletion fails, and return Err.
        let clear_err = clear_private_ics_url_at(&url_path, &cache_dir_as_file);
        assert_eq!(clear_err, Err(PrivateIcsError::StorageFailed));
        assert_eq!(
            load_private_ics_url_at(&url_path),
            Ok(None),
            "clear must still remove URL after cache deletion failure"
        );
        assert!(cache_dir_as_file.exists());

        // Reverse partial failure: cache writable, URL deletion fails (url_path is a dir).
        let _ = std::fs::remove_dir_all(&dir);
        let url_as_dir = dir.join("url-dir.txt");
        let cache_path = dir.join("cache.ics");
        std::fs::create_dir_all(url_as_dir.join("blocker")).unwrap();
        let url_a_val = validate_private_ics_url(url_a).unwrap();
        save_private_ics_cache_at(&cache_path, &PrivateIcsCache {
            fetched_unix: 1_798_000_000,
            source_hash: url_a_val.source_hash(),
            ics_text: "BEGIN:VCALENDAR\r\nEND:VCALENDAR\r\n".into(),
            last_error: None,
        }).unwrap();
        let clear_err2 = clear_private_ics_url_at(&url_as_dir, &cache_path);
        assert_eq!(clear_err2, Err(PrivateIcsError::StorageFailed));
        assert!(!cache_path.exists(), "cache must be deleted before URL removal fails");
        assert!(url_as_dir.exists());

        let _ = std::fs::remove_dir_all(&dir);
    }

}
