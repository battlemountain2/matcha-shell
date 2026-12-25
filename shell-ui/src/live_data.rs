//! Live launcher data: usage frecency, calendar (local ICS + Google
//! stub), weather (Open-Meteo + cache), media (MPRIS via playerctl),
//! battery. Honest states everywhere: unknown is `None`/labeled, never
//! a fabricated value. No network except opt-out-able Open-Meteo
//! weather (coordinates only, no account); Google Calendar is a stub
//! interface with a real not-connected state until OAuth lands
//! (see docs/CALENDAR.md).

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
    // Unfold continuation lines (leading space/tab).
    let mut lines: Vec<String> = Vec::new();
    for raw in text.lines() {
        if (raw.starts_with(' ') || raw.starts_with('\t')) && !lines.is_empty() {
            lines.last_mut().unwrap().push_str(raw[1..].trim_end());
        } else {
            lines.push(raw.trim_end().to_string());
        }
    }
    let mut events = Vec::new();
    let mut cur: HashMap<String, String> = HashMap::new();
    let mut in_event = false;
    for line in &lines {
        if line == "BEGIN:VEVENT" {
            in_event = true;
            cur.clear();
            continue;
        }
        if line == "END:VEVENT" {
            in_event = false;
            if let Some(mut evs) = event_from_fields(&cur, source, from_days, to_days, utc_offset_min)
            {
                events.append(&mut evs);
            }
            continue;
        }
        if !in_event {
            continue;
        }
        // NAME;PARAM=...:value
        if let Some((name_params, value)) = line.split_once(':') {
            let name = name_params.split(';').next().unwrap_or("").to_uppercase();
            if name == "EXDATE" {
                // Repeated EXDATE lines accumulate (newline-joined).
                cur.entry(name).and_modify(|v| { v.push('\n'); v.push_str(value); })
                    .or_insert_with(|| value.to_string());
            } else {
                cur.entry(name).or_insert_with(|| value.to_string());
            }
        }
    }
    events.sort_by_key(|e| (e.start_days, e.start_min.unwrap_or(0)));
    events
}

fn parse_ics_datetime(v: &str, utc_offset_min: i32) -> Option<(i64, Option<u32>)> {
    let v = v.trim();
    // YYYYMMDD (all day)
    if v.len() == 8 && v.chars().all(|c| c.is_ascii_digit()) {
        let (y, m, d) = (v[0..4].parse().ok()?, v[4..6].parse().ok()?, v[6..8].parse().ok()?);
        return Some((days_from_civil(y, m, d), None));
    }
    // YYYYMMDDTHHMMSS[Z]
    let utc = v.ends_with('Z');
    let core = v.trim_end_matches('Z');
    if core.len() < 15 || core.as_bytes().get(8) != Some(&b'T') {
        return None;
    }
    let (y, mo, d) = (
        core[0..4].parse::<i32>().ok()?,
        core[4..6].parse::<u32>().ok()?,
        core[6..8].parse::<u32>().ok()?,
    );
    let (h, mi) = (core[9..11].parse::<i32>().ok()?, core[11..13].parse::<i32>().ok()?);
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
) -> Option<Vec<CalEvent>> {
    let title = f.get("SUMMARY").map(|s| unescape_ics(s)).filter(|s| !s.is_empty())?;
    let (start_days, start_min) = parse_ics_datetime(f.get("DTSTART")?, utc_offset_min)?;
    let duration_min = f
        .get("DTEND")
        .and_then(|v| parse_ics_datetime(v, utc_offset_min))
        .map(|(ed, em)| {
            let end = ed * 1440 + em.unwrap_or(0) as i64;
            let start = start_days * 1440 + start_min.unwrap_or(0) as i64;
            (end - start).clamp(0, 7 * 1440) as u32
        })
        .unwrap_or(if start_min.is_none() { 1440 } else { 60 });
    let base_id = f.get("UID").cloned().unwrap_or_else(|| format!("{title}-{start_days}"));
    let mk = |days: i64| CalEvent {
        id: format!("{base_id}@{days}"),
        title: title.clone(),
        start_days: days,
        start_min,
        duration_min,
        source: source.to_string(),
        location: f.get("LOCATION").map(|s| unescape_ics(s)).unwrap_or_default(),
    };
    // RRULE expansion with real calendar arithmetic (monthly keeps
    // day-of-month, yearly keeps month/day; invalid dates like
    // Jan 31 -> Feb or Feb 29 in common years are skipped, never
    // drifted to a nearby invented date). Unsupported RRULE parts
    // fall back to the DTSTART occurrence only.
    let mut days_list = vec![start_days];
    if let Some(rrule) = f.get("RRULE") {
        days_list = expand_rrule(
            rrule, start_days, start_min, from_days, to_days, utc_offset_min);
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
) -> Vec<i64> {
    let mut freq = "";
    let mut interval: i64 = 1;
    let mut count: Option<i64> = None;
    let mut until: Option<(i64, Option<u32>)> = None;
    let mut byday: Vec<(Option<i32>, usize)> = Vec::new(); // (ordinal, Sun=0)
    let mut bymonthday: Vec<i32> = Vec::new();
    let mut unsupported = false;
    for part in rrule.split(';') {
        let Some((k, v)) = part.split_once('=') else { continue };
        match k.trim().to_uppercase().as_str() {
            "FREQ" => freq = v.trim(),
            "INTERVAL" => interval = v.trim().parse().unwrap_or(1).max(1),
            "COUNT" => count = v.trim().parse().ok(),
            "UNTIL" => until = parse_ics_datetime(v.trim(), utc_offset_min),
            "BYDAY" | "BYWEEKDAY" => {
                for tok in v.split(',') {
                    let tok = tok.trim().to_uppercase();
                    if tok.len() < 2 { unsupported = true; continue; }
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
    // Returns false when the series is exhausted (COUNT/UNTIL/window).
    let mut emit = |d: i64, out: &mut Vec<i64>| -> bool {
        if d < start_days {
            return true;
        }
        if let Some((ud, umin)) = until {
            let past = match (umin, start_min) {
                (Some(um), Some(sm)) => d * 1440 + sm as i64 > ud * 1440 + um as i64,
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
        if d > to_days {
            return false;
        }
        if d >= from_days && out.len() < 366 {
            out.push(d);
        }
        true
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
                d += interval;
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
                week += interval * 7;
            }
        }
        "MONTHLY" => {
            let mut idx = sy as i64 * 12 + (sm as i64 - 1);
            let mut steps = 0;
            'months: while steps < MAX_STEPS {
                steps += 1;
                let (y, m) = ((idx.div_euclid(12)) as i32, (idx.rem_euclid(12) + 1) as u32);
                if days_from_civil(y, m, 1) > to_days { break; }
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
                idx += interval;
            }
        }
        "YEARLY" => {
            let mut y = sy;
            let mut steps = 0;
            while steps < MAX_STEPS {
                steps += 1;
                if days_from_civil(y, sm, 1) > to_days { break; }
                if sd <= days_in_month(y, sm) {
                    if !emit(days_from_civil(y, sm, sd), &mut out) { break; }
                }
                y += interval as i32;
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

/// Result of a local ICS scan: a malformed file is a failed import,
/// never silently counted as an empty calendar source.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CalendarLoad {
    pub events: Vec<CalEvent>,
    /// Files that parsed as a VCALENDAR (possibly with zero events).
    pub valid_files: usize,
    /// Files present but unreadable, oversized, or not a VCALENDAR.
    pub invalid_files: usize,
}
impl CalendarLoad {
    pub fn has_source(&self) -> bool {
        self.valid_files > 0
    }
}

/// A file counts as a calendar only if it actually is one: a readable
/// text file with no VCALENDAR wrapper is a failed import.
pub fn is_valid_ics(text: &str) -> bool {
    let mut begin = false;
    for line in text.lines() {
        let l = line.trim().to_ascii_uppercase();
        if l == "BEGIN:VCALENDAR" {
            begin = true;
        } else if l == "END:VCALENDAR" && begin {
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
    const MAX_EVENTS: usize = 4_000;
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
                let name = p.file_stem().map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "Local ICS".into());
                load.events.extend(parse_ics(
                    &text,
                    &format!("ICS \u{b7} {name}"),
                    today_days - 31,
                    today_days + horizon_days,
                    utc_offset_min,
                ));
            }
            _ => load.invalid_files += 1,
        }
    }
    load.events.sort_by_key(|e| (e.start_days, e.start_min.unwrap_or(0)));
    load.events.truncate(MAX_EVENTS);
    load
}

// ------------------------------------------------------------- Google
/// Google Calendar connection state. Stub interface: real OAuth
/// (authorization code + PKCE, loopback redirect, read-only scope,
/// tokens in keyring or 0600 file) is designed in docs/CALENDAR.md
/// but not yet implemented. A token file on disk proves nothing --
/// it may be empty, malformed, expired, or for another account -- so
/// its contents are never read and it never counts as a connected
/// source or produces a "Connected" label.
#[derive(Clone, Debug, PartialEq)]
pub enum GoogleState {
    NotConnected,
    /// A token file exists; sign-in/sync are still unavailable.
    TokenFilePresent,
    Unavailable(String),
}
impl GoogleState {
    pub fn label(&self) -> String {
        match self {
            GoogleState::NotConnected => "Not connected".into(),
            GoogleState::TokenFilePresent => {
                "Token file present \u{b7} sign-in unavailable".into()
            }
            GoogleState::Unavailable(e) => format!("Unavailable: {e}"),
        }
    }
    /// Only a functioning authenticated provider is a calendar
    /// source. The stub never is.
    pub fn is_source(&self) -> bool {
        false
    }
}
pub fn google_token_path() -> PathBuf {
    xdg("XDG_CONFIG_HOME", ".config").join("matcha/google-calendar-token.json")
}
pub fn google_state() -> GoogleState {
    google_state_at(&google_token_path())
}
pub fn google_state_at(path: &Path) -> GoogleState {
    // Metadata only: token contents are never read, parsed, or shown.
    match std::fs::metadata(path) {
        Ok(m) if m.is_file() => GoogleState::TokenFilePresent,
        Ok(_) => GoogleState::Unavailable("token path is not a file".into()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => GoogleState::NotConnected,
        Err(e) => GoogleState::Unavailable(e.to_string()),
    }
}
pub const GOOGLE_SCOPE: &str = "https://www.googleapis.com/auth/calendar.readonly";
pub fn google_connect_instructions() -> &'static str {
    "Google sign-in is not wired yet. Planned: browser OAuth (PKCE, \
     loopback redirect), read-only scope, tokens in the system keyring \
     or a 0600 file, disconnect revokes + deletes. Until then, export \
     an .ics from Google Calendar into ~/.config/matcha/calendar/."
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
    fn google_stub_is_honest_not_connected() {
        // No token file in the test env path override.
        std::env::set_var("XDG_CONFIG_HOME", "/nonexistent-matcha-test");
        assert_eq!(google_state(), GoogleState::NotConnected);
        assert!(google_connect_instructions().contains("not wired yet"));
        assert!(GOOGLE_SCOPE.ends_with("calendar.readonly"));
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
    #[test]
    fn google_empty_or_malformed_token_never_connected() {
        let dir = std::env::temp_dir()
            .join(format!("matcha-google-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let tok = dir.join("google-calendar-token.json");
        for contents in ["", "not json", "{\"account\":\"a@b.c\"}", "{}"] {
            std::fs::write(&tok, contents).unwrap();
            let st = google_state_at(&tok);
            assert_eq!(st, GoogleState::TokenFilePresent, "{contents:?}");
            assert!(!st.label().contains("Connected"), "{}", st.label());
            assert!(!st.is_source());
        }
        std::fs::remove_file(&tok).unwrap();
        assert_eq!(google_state_at(&tok), GoogleState::NotConnected);
        let _ = std::fs::remove_dir(&dir);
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

}
