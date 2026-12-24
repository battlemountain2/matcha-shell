//! Calculator + offline translate routing.
//!
//! Contract (from `~/workspace/swarm-calculator`, the behaviour spec):
//! `evaluate` returns `Some` only when the query is calculator- or
//! translate-shaped; `None` means fall through to app/file search with
//! no bogus card. This Rust port covers the routing-critical shapes
//! (natural math incl. `2 x 2`, percent-of, common units, temperature,
//! days-until, ES/EN translate triggers). The full Python shape list
//! (tip/split/compound units/Spanish grammar) ports test-for-test into
//! the daemon; anything unported must return `None`, never a guess.

use crate::{fold, Hit, IconRef, Item, Provider, ProviderId, QueryCtx};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CalcKind {
    Math,
    Unit,
    Date,
    Translate,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CalcResult {
    pub kind: CalcKind,
    pub display: String,
    pub detail: String,
}

pub fn fmt_num(v: f64) -> String {
    let v = if v == 0.0 { 0.0 } else { v }; // never "-0"
    if v == v.trunc() && v.abs() < 1e15 {
        let n = v as i64;
        let s = n.abs().to_string();
        let mut grouped = String::new();
        for (i, c) in s.chars().enumerate() {
            if i > 0 && (s.len() - i) % 3 == 0 {
                grouped.push(',');
            }
            grouped.push(c);
        }
        if n < 0 {
            format!("-{grouped}")
        } else {
            grouped
        }
    } else {
        let s = format!("{v:.10}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

const WORD_NUM: &[(&str, f64)] = &[
    ("zero", 0.0), ("one", 1.0), ("two", 2.0), ("three", 3.0), ("four", 4.0),
    ("five", 5.0), ("six", 6.0), ("seven", 7.0), ("eight", 8.0), ("nine", 9.0),
    ("ten", 10.0), ("eleven", 11.0), ("twelve", 12.0), ("twenty", 20.0),
    ("thirty", 30.0), ("forty", 40.0), ("fifty", 50.0), ("sixty", 60.0),
    ("seventy", 70.0), ("eighty", 80.0), ("ninety", 90.0), ("hundred", 100.0),
    ("half", 0.5), ("dos", 2.0), ("tres", 3.0), ("cuatro", 4.0), ("cinco", 5.0),
    ("seis", 6.0), ("siete", 7.0), ("ocho", 8.0), ("nueve", 9.0), ("diez", 10.0),
];

fn word_num(w: &str) -> Option<f64> {
    WORD_NUM.iter().find(|(n, _)| *n == w).map(|(_, v)| *v)
}

// ------------------------------------------------------------- math eval

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Num(f64),
    Op(char),
    Sqrt,
    Pi,
}

fn tokenize_math(q: &str) -> Option<Vec<Tok>> {
    let mut toks = Vec::new();
    let chars: Vec<char> = q.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() || c == '$' {
            i += 1;
        } else if c.is_ascii_digit() || (c == '.' && chars.get(i + 1).map(|n| n.is_ascii_digit()).unwrap_or(false)) {
            let start = i;
            while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == ',' || chars[i] == '.') {
                i += 1;
            }
            let raw: String = chars[start..i].iter().collect();
            // ES decimal comma: "3,5" -> 3.5; thousands "1,000" stays.
            let cleaned = if raw.matches(',').count() == 1
                && (raw.split(',').nth(1).map(|t| t.len() <= 2).unwrap_or(false)
                    || raw.starts_with("0,"))
                && !raw.contains('.')
            {
                raw.replace(',', ".")
            } else {
                raw.replace(',', "")
            };
            toks.push(Tok::Num(cleaned.parse().ok()?));
        } else if c.is_alphabetic() {
            let start = i;
            while i < chars.len() && chars[i].is_alphabetic() {
                i += 1;
            }
            let word: String = chars[start..i].iter().collect();
            match word.as_str() {
                "x" => toks.push(Tok::Op('*')),
                "sqrt" => toks.push(Tok::Sqrt),
                "pi" => toks.push(Tok::Pi),
                w => toks.push(Tok::Num(word_num(w)?)),
            }
        } else if "+-*/^%()".contains(c) {
            toks.push(Tok::Op(c));
            i += 1;
        } else {
            return None;
        }
    }
    Some(toks)
}

struct Parser {
    toks: Vec<Tok>,
    pos: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.pos)
    }
    fn expr(&mut self) -> Option<f64> {
        let mut v = self.term()?;
        while matches!(self.peek(), Some(Tok::Op('+')) | Some(Tok::Op('-'))) {
            let op = if self.peek() == Some(&Tok::Op('+')) { '+' } else { '-' };
            self.pos += 1;
            let r = self.term()?;
            v = if op == '+' { v + r } else { v - r };
        }
        Some(v)
    }
    fn term(&mut self) -> Option<f64> {
        let mut v = self.factor()?;
        loop {
            match self.peek() {
                Some(Tok::Op('*')) | Some(Tok::Op('/')) => {
                    let div = self.peek() == Some(&Tok::Op('/'));
                    self.pos += 1;
                    let r = self.factor()?;
                    if div {
                        if r == 0.0 {
                            return None;
                        }
                        v /= r;
                    } else {
                        v *= r;
                    }
                }
                // Implicit multiplication: 2(3+1), 2 pi, 3 sqrt(4)
                Some(Tok::Op('(')) | Some(Tok::Sqrt) | Some(Tok::Pi) => {
                    v *= self.factor()?;
                }
                _ => return Some(v),
            }
        }
    }
    fn factor(&mut self) -> Option<f64> {
        match self.peek().cloned() {
            Some(Tok::Op('-')) => {
                self.pos += 1;
                Some(-self.factor()?)
            }
            Some(Tok::Op('+')) => {
                self.pos += 1;
                self.factor()
            }
            _ => {
                let mut v = self.atom()?;
                if self.peek() == Some(&Tok::Op('%')) {
                    self.pos += 1;
                    v /= 100.0;
                }
                if self.peek() == Some(&Tok::Op('^')) {
                    self.pos += 1;
                    let e = self.factor()?; // right-assoc
                    v = v.powf(e);
                }
                Some(v)
            }
        }
    }
    fn atom(&mut self) -> Option<f64> {
        match self.peek().cloned() {
            Some(Tok::Num(n)) => {
                self.pos += 1;
                Some(n)
            }
            Some(Tok::Pi) => {
                self.pos += 1;
                Some(std::f64::consts::PI)
            }
            Some(Tok::Sqrt) => {
                self.pos += 1;
                let v = self.atom()?;
                if v < 0.0 {
                    None
                } else {
                    Some(v.sqrt())
                }
            }
            Some(Tok::Op('(')) => {
                self.pos += 1;
                let v = self.expr()?;
                if self.peek() == Some(&Tok::Op(')')) {
                    self.pos += 1;
                    Some(v)
                } else {
                    None
                }
            }
            _ => None,
        }
    }
}

fn normalise_math(q: &str) -> String {
    let mut s = fold(q.trim().trim_start_matches('¿').trim_end_matches(['?', '=']))
        .replace('×', "x")
        .replace('÷', "/");
    for prefix in ["what's ", "what is ", "calculate ", "compute ", "solve "] {
        if let Some(rest) = s.strip_prefix(prefix) {
            s = rest.to_string();
        }
    }
    for (from, to) in [
        ("multiplied by", "x"), ("times", "x"), ("divided by", "/"),
        ("plus", "+"), ("minus", "-"), ("to the power of", "^"),
        ("square root of", "sqrt"), ("percent", "%"),
        ("mas", "+"), ("menos", "-"), ("por", "x"), ("entre", "/"),
    ] {
        s = replace_word(&s, from, to);
    }
    s
}

/// Replace whole-word occurrences (boundaries = non-alphanumeric).
fn replace_word(s: &str, from: &str, to: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(pos) = rest.find(from) {
        let before_ok = pos == 0
            || !rest[..pos].chars().last().map(|c| c.is_alphanumeric()).unwrap_or(false);
        let after = &rest[pos + from.len()..];
        let after_ok = after.is_empty()
            || !after.chars().next().map(|c| c.is_alphanumeric()).unwrap_or(false);
        out.push_str(&rest[..pos]);
        if before_ok && after_ok {
            out.push_str(to);
        } else {
            out.push_str(from);
        }
        rest = after;
    }
    out.push_str(rest);
    out
}

fn eval_math(q: &str) -> Option<CalcResult> {
    // An ISO date is a date, not 2026-12-24 arithmetic.
    let t = q.trim();
    let iso = t.len() == 10
        && t.as_bytes().get(4) == Some(&b'-')
        && t.as_bytes().get(7) == Some(&b'-')
        && t.chars().filter(|c| c.is_ascii_digit()).count() == 8;
    if iso {
        return None;
    }
    let norm = normalise_math(q);
    // Percent-of shape: "15% of 80", "15 percent of 80" (normalised).
    let pct_split = norm.split_once("% of ").or_else(|| norm.split_once("% de "));
    if let Some((a, b)) = pct_split {
        let pct: f64 = a.trim().replace(',', ".").parse().ok()?;
        let base: f64 = b.trim().trim_start_matches('$').replace(',', "").parse().ok()?;
        let v = pct / 100.0 * base;
        return Some(CalcResult {
            kind: CalcKind::Math,
            display: fmt_num(v),
            detail: format!("{}% of {}", fmt_num(pct), fmt_num(base)),
        });
    }
    let toks = tokenize_math(&norm)?;
    // Must contain an operator or function: a bare number is not a
    // calculation, it is probably a file/app search.
    let has_op = toks.iter().any(|t| matches!(t, Tok::Op(c) if "+-*/^%".contains(*c)) || *t == Tok::Sqrt);
    if !has_op || toks.len() < 2 {
        return None;
    }
    let mut p = Parser { toks, pos: 0 };
    let v = p.expr()?;
    if p.pos != p.toks.len() || !v.is_finite() {
        return None;
    }
    Some(CalcResult {
        kind: CalcKind::Math,
        display: fmt_num(v),
        detail: q.trim().to_string(),
    })
}

// ----------------------------------------------------------------- units

/// (aliases, canonical, factor to base). Base units: m, kg, l, s, byte.
const UNITS: &[(&[&str], &str, f64)] = &[
    (&["km", "kilometer", "kilometers", "kilometre", "kilometres"], "km", 1000.0),
    (&["m", "meter", "meters", "metre", "metres"], "m", 1.0),
    (&["cm", "centimeter", "centimeters"], "cm", 0.01),
    (&["mm", "millimeter", "millimeters"], "mm", 0.001),
    (&["mi", "mile", "miles", "milla", "millas"], "miles", 1609.344),
    (&["ft", "foot", "feet", "pie", "pies"], "ft", 0.3048),
    (&["in", "inch", "inches", "pulgada", "pulgadas"], "in", 0.0254),
    (&["kg", "kilogram", "kilograms", "kilo", "kilos"], "kg", 1.0),
    (&["g", "gram", "grams", "gramo", "gramos"], "g", 0.001),
    (&["lb", "lbs", "pound", "pounds", "libra", "libras"], "lb", 0.45359237),
    (&["oz", "ounce", "ounces", "onza", "onzas"], "oz", 0.028349523125),
    (&["l", "liter", "liters", "litre", "litres", "litro", "litros"], "l", 1.0),
    (&["ml", "milliliter", "milliliters"], "ml", 0.001),
    (&["gal", "gallon", "gallons", "galon", "galones"], "gal", 3.785411784),
    (&["h", "hr", "hour", "hours", "hora", "horas"], "h", 3600.0),
    (&["min", "minute", "minutes", "minuto", "minutos"], "min", 60.0),
    (&["s", "sec", "second", "seconds", "segundo", "segundos"], "s", 1.0),
    (&["gb", "gigabyte", "gigabytes"], "GB", 1e9),
    (&["mb", "megabyte", "megabytes"], "MB", 1e6),
    (&["kb", "kilobyte", "kilobytes"], "KB", 1e3),
    (&["tb", "terabyte", "terabytes"], "TB", 1e12),
];

fn unit_lookup(name: &str) -> Option<(&'static str, f64, usize)> {
    // Dimension = index group: length 0..7, mass 7..11, volume 11..14,
    // time 14..17, data 17..21. Cross-dimension conversion is refused.
    for (i, (aliases, canon, factor)) in UNITS.iter().enumerate() {
        if aliases.contains(&name) {
            let dim = match i {
                0..=6 => 0,
                7..=10 => 1,
                11..=13 => 2,
                14..=16 => 3,
                _ => 4,
            };
            return Some((canon, *factor, dim));
        }
    }
    None
}

fn eval_unit(q: &str) -> Option<CalcResult> {
    let norm = fold(q.trim().trim_end_matches('?'));
    // "<num> <unit> in|to|en <unit>" — note "in" is both inch and the
    // connector; split on the LAST connector so "5 ft in in" style and
    // "10 in in cm" keep the first "in" as the unit.
    for conn in [" in ", " to ", " en ", " a "] {
        if let Some(pos) = norm.rfind(conn) {
            let (left, right) = (&norm[..pos], norm[pos + conn.len()..].trim());
            let left = left.trim();
            let split_at = match left.rfind(|c: char| c.is_ascii_digit() || c == '.') {
                Some(i) => i + 1,
                None => {
                    // Word number: "five km" — split at last space.
                    left.rfind(' ')?
                }
            };
            let (num_str, from_name) = (left[..split_at].trim(), left[split_at..].trim());
            if from_name.is_empty() {
                // "5 km": unit is the last word, number before it.
                let mut parts = left.rsplitn(2, ' ');
                let _ = parts.next();
            }
            let (num_str, from_name) = if from_name.is_empty() {
                let mut parts = left.rsplitn(2, ' ');
                let unit = parts.next()?.trim();
                let num = parts.next()?.trim();
                (num, unit)
            } else {
                (num_str, from_name)
            };
            let value: f64 = num_str.parse().or_else(|_| word_num(num_str).ok_or(())) .ok()?;
            // Temperature is affine, handled before the factor table.
            let temp = |n: &str| match n {
                "c" | "celsius" | "centigrade" => Some('c'),
                "f" | "fahrenheit" => Some('f'),
                _ => None,
            };
            if let (Some(f), Some(t)) = (temp(from_name), temp(right)) {
                if f == t {
                    return None;
                }
                let v = if f == 'f' { (value - 32.0) * 5.0 / 9.0 } else { value * 9.0 / 5.0 + 32.0 };
                return Some(CalcResult {
                    kind: CalcKind::Unit,
                    display: format!("{} °{}", fmt_num(v), t.to_ascii_uppercase()),
                    detail: format!("{} °{} in °{}", fmt_num(value), f.to_ascii_uppercase(), t.to_ascii_uppercase()),
                });
            }
            let (from_canon, from_factor, from_dim) = unit_lookup(from_name)?;
            let (to_canon, to_factor, to_dim) = unit_lookup(right)?;
            if from_dim != to_dim || from_canon == to_canon {
                return None;
            }
            let v = value * from_factor / to_factor;
            return Some(CalcResult {
                kind: CalcKind::Unit,
                display: format!("{} {}", fmt_num(v), to_canon),
                detail: format!("{} {} in {}", fmt_num(value), from_canon, to_canon),
            });
        }
    }
    None
}

// ----------------------------------------------------------------- dates

/// Days since civil epoch (Howard Hinnant's algorithm), proleptic.
pub fn days_from_civil(y: i32, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y } as i64;
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = ((m + 9) % 12) as i64;
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

fn eval_date(q: &str, today: (i32, u32, u32)) -> Option<CalcResult> {
    let norm = fold(q.trim().trim_start_matches('¿').trim_end_matches('?'));
    let target_name = ["days until ", "dias hasta ", "days till ", "how many days until "]
        .iter()
        .find_map(|p| norm.strip_prefix(p))?;
    let (ty, tm, td, label) = match target_name.trim() {
        "christmas" | "navidad" => {
            let y = if (today.1, today.2) > (12, 25) { today.0 + 1 } else { today.0 };
            (y, 12, 25, "Christmas")
        }
        "new year" | "new years" | "ano nuevo" => {
                let y = if (today.1, today.2) == (1, 1) { today.0 } else { today.0 + 1 };
                (y, 1, 1, "New Year")
            }
        "halloween" => {
            let y = if (today.1, today.2) > (10, 31) { today.0 + 1 } else { today.0 };
            (y, 10, 31, "Halloween")
        }
        other => {
            // M/D or M/D/Y
            let parts: Vec<&str> = other.split('/').collect();
            if parts.len() < 2 || parts.len() > 3 {
                return None;
            }
            let m: u32 = parts[0].parse().ok()?;
            let d: u32 = parts[1].parse().ok()?;
            let leap = |y: i32| (y % 4 == 0 && y % 100 != 0) || y % 400 == 0;
            let dim = match m {
                1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
                4 | 6 | 9 | 11 => 30,
                2 => if leap(today.0) { 29 } else { 28 },
                _ => return None,
            };
            if d == 0 || d > dim {
                return None;
            }
            let y = if parts.len() == 3 {
                parts[2].parse().ok()?
            } else if (m, d) < (today.1, today.2) {
                today.0 + 1
            } else {
                today.0
            };
            (y, m, d, "")
        }
    };
    let days = days_from_civil(ty, tm, td) - days_from_civil(today.0, today.1, today.2);
    let display = if days == 0 {
        "Today".to_string()
    } else if days == 1 {
        "1 day".to_string()
    } else {
        format!("{} days", fmt_num(days as f64))
    };
    Some(CalcResult {
        kind: CalcKind::Date,
        display,
        detail: if label.is_empty() {
            format!("until {tm}/{td}/{ty}")
        } else {
            format!("until {label} ({tm}/{td}/{ty})")
        },
    })
}

// ------------------------------------------------------------- translate

/// Offline ES/EN stub dictionary. The real bundle is a TSV shipped with
/// the shell (see swarm-calculator/TRANSLATE_STUB_SPEC.md); this stub
/// keeps the trigger/routing contract honest. A miss still claims the
/// query with an honest "no offline entry" card, never a guess.
const EN_ES: &[(&str, &str)] = &[
    ("hello", "hola"), ("good morning", "buenos días"), ("good night", "buenas noches"),
    ("thank you", "gracias"), ("thanks", "gracias"), ("please", "por favor"),
    ("goodbye", "adiós"), ("yes", "sí"), ("no", "no"), ("sorry", "lo siento"),
    ("excuse me", "perdón"), ("how are you", "cómo estás"), ("friend", "amigo"),
    ("house", "casa"), ("water", "agua"), ("food", "comida"), ("dog", "perro"),
    ("cat", "gato"), ("book", "libro"), ("school", "escuela"), ("work", "trabajo"),
    ("love", "amor"), ("time", "tiempo"), ("day", "día"), ("night", "noche"),
    ("today", "hoy"), ("tomorrow", "mañana"), ("yesterday", "ayer"),
    ("where", "dónde"), ("when", "cuándo"), ("why", "por qué"), ("how", "cómo"),
    ("what", "qué"), ("who", "quién"), ("beautiful", "hermoso"), ("big", "grande"),
    ("small", "pequeño"), ("fast", "rápido"), ("slow", "lento"), ("hot", "caliente"),
    ("cold", "frío"), ("happy", "feliz"), ("sad", "triste"), ("new", "nuevo"),
    ("old", "viejo"), ("good", "bueno"), ("bad", "malo"), ("open", "abrir"),
    ("close", "cerrar"), ("help", "ayuda"), ("welcome", "bienvenido"),
    ("congratulations", "felicidades"), ("good luck", "buena suerte"),
    ("see you later", "hasta luego"), ("of course", "por supuesto"),
    ("i don't know", "no sé"), ("let's go", "vamos"), ("cheers", "salud"),
    ("breakfast", "desayuno"), ("lunch", "almuerzo"), ("dinner", "cena"),
    ("music", "música"), ("computer", "computadora"), ("phone", "teléfono"),
];

fn eval_translate(q: &str) -> Option<CalcResult> {
    let raw = q.trim().trim_end_matches('?');
    let norm = fold(raw);
    // Trigger shapes; direction is explicit, never guessed.
    let (phrase, to_spanish) = if let Some(rest) = norm.strip_prefix("how do you say ") {
        if let Some(p) = rest.strip_suffix(" in spanish") {
            (p, true)
        } else if let Some(p) = rest.strip_suffix(" in english") {
            (p, false)
        } else {
            return None;
        }
    } else if let Some(rest) = norm.strip_prefix("translate ").or_else(|| norm.strip_prefix("traduce ")) {
        let mut found = None;
        for (suffix, es) in [
            (" to spanish", true), (" in spanish", true), (" into spanish", true),
            (" al espanol", true), (" to english", false), (" in english", false),
            (" into english", false), (" al ingles", false),
        ] {
            if let Some(p) = rest.strip_suffix(suffix) {
                found = Some((p, es));
                break;
            }
        }
        found?
    } else if let Some(p) = norm.strip_suffix(" in spanish") {
        (p, true)
    } else if let Some(p) = norm.strip_suffix(" in english") {
        (p, false)
    } else {
        return None;
    };
    let phrase = phrase.trim().trim_matches('"');
    if phrase.is_empty() {
        return None;
    }
    let hit = if to_spanish {
        EN_ES.iter().find(|(en, _)| fold(en) == phrase).map(|(_, es)| *es)
    } else {
        EN_ES.iter().find(|(_, es)| fold(es) == phrase).map(|(en, _)| *en)
    };
    let lang = if to_spanish { "Spanish" } else { "English" };
    Some(match hit {
        Some(t) => CalcResult {
            kind: CalcKind::Translate,
            display: t.to_string(),
            detail: format!("{phrase} in {lang} (offline)"),
        },
        None => CalcResult {
            kind: CalcKind::Translate,
            display: format!("No offline {lang} entry for \"{phrase}\""),
            detail: "Offline dictionary only".into(),
        },
    })
}

/// Claim-or-fall-through entry point. Order: translate triggers first
/// (explicit), then dates, units, math. A query that merely contains
/// numbers ("vim 2", "route 66") falls through.
pub fn evaluate(query: &str, today: (i32, u32, u32)) -> Option<CalcResult> {
    let q = query.trim();
    if q.is_empty() {
        return None;
    }
    eval_translate(q)
        .or_else(|| eval_date(q, today))
        .or_else(|| eval_unit(q))
        .or_else(|| eval_math(q))
}

pub struct CalculatorProvider;

impl Provider for CalculatorProvider {
    fn id(&self) -> ProviderId {
        ProviderId::Calculator
    }
    fn query(&self, ctx: &QueryCtx) -> Vec<Hit> {
        match evaluate(ctx.trimmed(), ctx.today) {
            Some(r) => {
                let (provider, primary) = if r.kind == CalcKind::Translate {
                    (ProviderId::Translate, "Copy Translation")
                } else {
                    (ProviderId::Calculator, "Copy Result")
                };
                let is_miss = r.display.starts_with("No offline");
                vec![Hit::new(
                    Item {
                        id: if is_miss { "translate-miss".into() } else if r.kind == CalcKind::Translate { "translate".into() } else { "calc".into() },
                        title: r.display,
                        subtitle: r.detail,
                        provider,
                        icon: IconRef::Matcha(
                            if r.kind == CalcKind::Translate { "translate" } else { "calculator" }.into(),
                        ),
                        keywords: vec![],
                        primary_action: primary,
                        pinned: false,
                    },
                    // Claimed answers sit on top; a translate miss is
                    // honest but must not shadow a real app match.
                    if is_miss { 50 } else { 900 },
                )]
            }
            None => Vec::new(),
        }
    }
}
