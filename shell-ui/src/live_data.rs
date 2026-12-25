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

/// Atomic write with 0600 perms (usage history + tokens are private).
pub fn write_private(path: &Path, text: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
        }
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, text)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))?;
    }
    std::fs::rename(&tmp, path)
}

// ------------------------------------------------------------- usage
/// Frecency usage tracking. Privacy: stable app/command ids only
/// (never query text, clipboard, snippet bodies, or calc expressions),
/// stored locally in `$XDG_STATE_HOME/matcha/usage.txt` at 0600,
/// never synced by Matcha, capped + pruned, disable/clear supported.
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
pub const USAGE_HEADER: &str = "# matcha usage v1 (local only, ids + counts, no query text)";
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
            cur.entry(name).or_insert_with(|| value.to_string());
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
    // RRULE expansion, capped: FREQ + INTERVAL + COUNT/UNTIL only.
    let mut days_list = vec![start_days];
    if let Some(rrule) = f.get("RRULE") {
        let mut freq = "";
        let mut interval: i64 = 1;
        let mut count: i64 = 366;
        let mut until = to_days;
        for part in rrule.split(';') {
            if let Some((k, v)) = part.split_once('=') {
                match k {
                    "FREQ" => freq = v,
                    "INTERVAL" => interval = v.parse().unwrap_or(1).max(1),
                    "COUNT" => count = v.parse().unwrap_or(366).min(366),
                    "UNTIL" => {
                        if let Some((d, _)) = parse_ics_datetime(v, utc_offset_min) {
                            until = until.min(d);
                        }
                    }
                    _ => {}
                }
            }
        }
        let step = match freq {
            "DAILY" => interval,
            "WEEKLY" => interval * 7,
            "MONTHLY" => interval * 30, // approximate; documented limit
            "YEARLY" => interval * 365,
            _ => 0,
        };
        if step > 0 {
            days_list.clear();
            let mut d = start_days;
            let mut n = 0;
            while d <= until && n < count && days_list.len() < 366 {
                if d >= from_days {
                    days_list.push(d);
                }
                d += step;
                n += 1;
            }
        }
    }
    Some(
        days_list
            .into_iter()
            .filter(|d| *d >= from_days && *d <= to_days)
            .map(mk)
            .collect(),
    )
}
fn unescape_ics(s: &str) -> String {
    s.replace("\\n", " ").replace("\\,", ",").replace("\\;", ";").replace("\\\\", "\\")
}

/// Load every `*.ics` in the calendar dir. Returns (events, file count).
pub fn load_local_calendar(
    today_days: i64,
    horizon_days: i64,
    utc_offset_min: i32,
) -> (Vec<CalEvent>, usize) {
    let dir = calendar_dir();
    let mut events = Vec::new();
    let mut files = 0usize;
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
    for p in paths {
        // Cap feed size: a hostile/huge ICS must not hang the launcher.
        if std::fs::metadata(&p).map(|m| m.len() > 5_000_000).unwrap_or(true) {
            continue;
        }
        if let Ok(text) = std::fs::read_to_string(&p) {
            files += 1;
            let name = p.file_stem().map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| "Local ICS".into());
            events.extend(parse_ics(
                &text,
                &format!("ICS · {name}"),
                today_days - 31,
                today_days + horizon_days,
                utc_offset_min,
            ));
        }
    }
    events.sort_by_key(|e| (e.start_days, e.start_min.unwrap_or(0)));
    (events, files)
}

// ------------------------------------------------------------- Google
/// Google Calendar connection state. Stub interface: real OAuth
/// (authorization code + PKCE, loopback redirect, read-only scope,
/// tokens in keyring or 0600 file) is designed in docs/CALENDAR.md
/// but not yet implemented, so this never reports a fake success.
#[derive(Clone, Debug, PartialEq)]
pub enum GoogleState {
    NotConnected,
    /// Token file present (account label only; token never read out).
    TokenPresent { account: String },
    Unavailable(String),
}
impl GoogleState {
    pub fn label(&self) -> String {
        match self {
            GoogleState::NotConnected => "Not connected".into(),
            GoogleState::TokenPresent { account } => {
                format!("Connected as {account} (sync pending)")
            }
            GoogleState::Unavailable(e) => format!("Unavailable: {e}"),
        }
    }
}
pub fn google_token_path() -> PathBuf {
    xdg("XDG_CONFIG_HOME", ".config").join("matcha/google-calendar-token.json")
}
pub fn google_state() -> GoogleState {
    let path = google_token_path();
    match std::fs::read_to_string(&path) {
        Ok(text) => {
            // Read only the account label; never surface token values.
            let account = extract_json_string(&text, "account")
                .unwrap_or_else(|| "Google account".into());
            GoogleState::TokenPresent { account }
        }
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
fn extract_json_string(json: &str, key: &str) -> Option<String> {
    let pat = format!("\"{key}\"");
    let at = json.find(&pat)? + pat.len();
    let rest = json[at..].trim_start().strip_prefix(':')?.trim_start();
    let rest = rest.strip_prefix('"')?;
    let end = rest.find('"')?;
    Some(rest[..end].to_string())
}
fn extract_json_number(json: &str, key: &str) -> Option<f64> {
    let pat = format!("\"{key}\"");
    let at = json.find(&pat)? + pat.len();
    let rest = json[at..].trim_start().strip_prefix(':')?.trim_start();
    let num: String = rest
        .chars()
        .take_while(|c| c.is_ascii_digit() || matches!(c, '-' | '.' | 'e' | 'E' | '+'))
        .collect();
    num.parse().ok()
}

// ------------------------------------------------------------- weather
#[derive(Clone, Debug, PartialEq)]
pub struct WeatherCache {
    pub temp_f: f64,
    pub city: String,
    pub condition: String,
    pub high_f: f64,
    pub low_f: f64,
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
            high_f: 0.0,
            low_f: 0.0,
            fetched_unix: 0,
        };
        for line in text.lines() {
            if let Some((k, v)) = line.split_once('\t') {
                match k {
                    "temp_f" => w.temp_f = v.parse().ok()?,
                    "city" => w.city = v.into(),
                    "condition" => w.condition = v.into(),
                    "high_f" => w.high_f = v.parse().ok()?,
                    "low_f" => w.low_f = v.parse().ok()?,
                    "fetched" => w.fetched_unix = v.parse().ok()?,
                    _ => {}
                }
            }
        }
        (!w.city.is_empty()).then_some(w)
    }
    pub fn save(&self) {
        let text = format!(
            "temp_f\t{}\ncity\t{}\ncondition\t{}\nhigh_f\t{}\nlow_f\t{}\nfetched\t{}\n",
            self.temp_f, self.city, self.condition, self.high_f, self.low_f, self.fetched_unix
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
    // current.temperature_2m / weather_code; daily max/min arrays first.
    let temp = extract_json_number(json, "temperature_2m")?;
    let code = extract_json_number(json, "weather_code").unwrap_or(-1.0) as i64;
    let arr_first = |key: &str| -> Option<f64> {
        let pat = format!("\"{key}\"");
        let at = json.find(&pat)? + pat.len();
        let rest = &json[at..];
        let start = rest.find('[')? + 1;
        let num: String = rest[start..]
            .chars()
            .skip_while(|c| c.is_whitespace())
            .take_while(|c| c.is_ascii_digit() || matches!(c, '-' | '.'))
            .collect();
        num.parse().ok()
    };
    Some(WeatherCache {
        temp_f: temp,
        city: city.to_string(),
        condition: weather_code_label(code).into(),
        high_f: arr_first("temperature_2m_max").unwrap_or(temp),
        low_f: arr_first("temperature_2m_min").unwrap_or(temp),
        fetched_unix: now,
    })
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
/// MPRIS via playerctl (present on matcha; absent = honest Not Playing).
pub fn probe_media() -> MediaState {
    match std::process::Command::new("playerctl")
        .args([
            "-a",
            "metadata",
            "--format",
            "{{status}}\t{{artist}}\t{{title}}",
        ])
        .output()
    {
        Ok(out) if out.status.success() => {
            parse_playerctl(&String::from_utf8_lossy(&out.stdout))
        }
        _ => MediaState::NotPlaying,
    }
}

// ------------------------------------------------------------- battery
/// (percent, charging) from /sys/class/power_supply; None on desktops.
pub fn battery_status() -> Option<(u8, bool)> {
    battery_status_in(Path::new("/sys/class/power_supply"))
}
pub fn battery_status_in(root: &Path) -> Option<(u8, bool)> {
    for entry in std::fs::read_dir(root).ok()?.flatten() {
        let dir = entry.path();
        let read = |n: &str| {
            std::fs::read_to_string(dir.join(n)).ok().map(|s| s.trim().to_string())
        };
        if read("type").as_deref() == Some("Battery") {
            let pct: u8 = read("capacity")?.parse().ok()?;
            let charging = matches!(
                read("status").as_deref(),
                Some("Charging") | Some("Full")
            );
            return Some((pct.min(100), charging));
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
        assert!((w.high_f - 52.1).abs() < 0.01);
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
}
