//! Calculator + offline ES/EN translate launcher rows.
//!
//! Claim-vs-fall-through routing: a row is produced only when the query is
//! unambiguously math / units / a date stub / a translate trigger. App
//! names, bare numbers, and anything unparsed return `None` so the app
//! list is never shadowed by a guess. Unported shapes fall through.

use crate::fold;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowKind {
    Calculator,
    Unit,
    Date,
    Translate,
    TranslateMiss,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub kind: RowKind,
    /// Big answer text, e.g. `4`, `3.11 miles`, `gracias`.
    pub title: String,
    /// Quiet context, e.g. `2 x 2`, `5 km`, `Spanish`.
    pub subtitle: String,
    /// Ranking score. Calc claims outrank apps; a translate miss is low
    /// on purpose so it never shadows a real app.
    pub score: i32,
    /// Text Enter copies. `None` = no copy action (translate miss).
    pub copy_text: Option<String>,
}

impl Row {
    fn new(kind: RowKind, title: String, subtitle: String, score: i32) -> Self {
        Row { kind, copy_text: Some(title.clone()), title, subtitle, score }
    }
}

/// Injected "today" so date rows are testable and the crate reads no clock.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Today {
    pub year: i32,
    pub month: u32,
    pub day: u32,
}

/// Top extra row for a query, if any provider claims it.
pub fn extra_row(query: &str, today: Today) -> Option<Row> {
    let q = query.trim();
    if q.is_empty() {
        return None;
    }
    translate_row(q)
        .or_else(|| date_row(q, today))
        .or_else(|| unit_row(q))
        .or_else(|| calc_row(q))
}

/// Format a number the launcher way: no trailing zeros, grouped thousands,
/// at most 10 significant decimals.
pub fn fmt_num(v: f64) -> String {
    if !v.is_finite() {
        return "—".to_string();
    }
    if v == v.trunc() && v.abs() < 1e15 {
        return group(&(v as i64).to_string());
    }
    let s = format!("{v:.10}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    match s.split_once('.') {
        Some((int, frac)) => format!("{}.{}", group(int), frac),
        None => group(s),
    }
}

fn group(int: &str) -> String {
    let (sign, digits) = match int.strip_prefix('-') {
        Some(rest) => ("-", rest),
        None => ("", int),
    };
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    format!("{sign}{out}")
}

// ---------------------------------------------------------------- calculator

const WORD_NUMBERS: &[(&str, f64)] = &[
    ("zero", 0.0), ("one", 1.0), ("two", 2.0), ("three", 3.0), ("four", 4.0),
    ("five", 5.0), ("six", 6.0), ("seven", 7.0), ("eight", 8.0), ("nine", 9.0),
    ("ten", 10.0), ("eleven", 11.0), ("twelve", 12.0), ("twenty", 20.0),
    ("hundred", 100.0), ("cero", 0.0), ("uno", 1.0), ("dos", 2.0), ("tres", 3.0),
    ("cuatro", 4.0), ("cinco", 5.0), ("seis", 6.0), ("siete", 7.0), ("ocho", 8.0),
    ("nueve", 9.0), ("diez", 10.0), ("once", 11.0), ("doce", 12.0), ("veinte", 20.0),
    ("cien", 100.0),
];

/// Normalize natural language to a token stream the parser accepts.
/// Returns `None` if any word is not math vocabulary (fall through).
fn normalize_math(q: &str) -> Option<String> {
    // ISO dates are not subtraction: "2026-12-24" falls through.
    let t = q.trim();
    let b = t.as_bytes();
    if b.len() == 10
        && b[4] == b'-'
        && b[7] == b'-'
        && b.iter().enumerate().all(|(i, c)| i == 4 || i == 7 || c.is_ascii_digit())
    {
        return None;
    }
    let folded = fold(q).replace('×', " x ").replace('÷', " / ").replace(',', "");
    // Tight spacing claims: "15%of 80", "2x2" mean the same as spaced.
    let folded = folded.replace("%of ", "% of ").replace("%de ", "% de ");
    let folded: String = {
        let chars: Vec<char> = folded.chars().collect();
        let mut out = String::with_capacity(folded.len() + 4);
        for (i, c) in chars.iter().enumerate() {
            if *c == 'x'
                && i > 0 && chars[i - 1].is_ascii_digit()
                && chars.get(i + 1).map(|n| n.is_ascii_digit()).unwrap_or(false)
            {
                out.push_str(" x ");
            } else {
                out.push(*c);
            }
        }
        out
    };
    let mut out = String::new();
    let mut saw_operator = false;
    for raw in folded.split_whitespace() {
        let tok = raw.trim_matches(|c| c == '?' || c == '=');
        if tok.is_empty() {
            continue;
        }
        match tok {
            "plus" | "mas" | "y" if !out.is_empty() => { out.push('+'); saw_operator = true; }
            "minus" | "menos" => { out.push('-'); saw_operator = true; }
            "times" | "por" | "x" | "*" => { out.push('*'); saw_operator = true; }
            "divided" | "entre" => { out.push('/'); saw_operator = true; }
            "by" => {} // "divided by"
            "sqrt" | "raiz" => { out.push_str("sqrt"); saw_operator = true; }
            "of" | "de" => { out.push_str(" of "); saw_operator = true; }
            "%" => { out.push('%'); saw_operator = true; }
            word => {
                if let Some((_, n)) = WORD_NUMBERS.iter().find(|(w, _)| *w == word) {
                    out.push_str(&fmt_num(*n).replace(',', ""));
                } else if word.chars().all(|c| c.is_ascii_digit() || "+-*/().%^".contains(c)) {
                    if word.chars().any(|c| "+-*/^%".contains(c)) {
                        saw_operator = true;
                    }
                    out.push_str(word);
                } else if let Some(pct) = word.strip_suffix('%') {
                    if pct.chars().all(|c| c.is_ascii_digit() || c == '.') && !pct.is_empty() {
                        out.push_str(word);
                        saw_operator = true;
                    } else {
                        return None;
                    }
                } else {
                    return None;
                }
            }
        }
        out.push(' ');
    }
    // A bare number ("42", "route 66" already rejected above) is not math.
    if !saw_operator {
        return None;
    }
    Some(out)
}

struct Parser<'a> {
    chars: Vec<char>,
    pos: usize,
    _src: &'a str,
}

impl Parser<'_> {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }
    fn skip_ws(&mut self) {
        while self.peek() == Some(' ') {
            self.pos += 1;
        }
    }
    fn eat(&mut self, c: char) -> bool {
        self.skip_ws();
        if self.peek() == Some(c) {
            self.pos += 1;
            true
        } else {
            false
        }
    }
    fn expr(&mut self) -> Option<f64> {
        let mut v = self.term()?;
        loop {
            if self.eat('+') {
                v += self.term()?;
            } else if self.eat('-') {
                v -= self.term()?;
            } else {
                return Some(v);
            }
        }
    }
    fn term(&mut self) -> Option<f64> {
        let mut v = self.factor()?;
        loop {
            self.skip_ws();
            if self.eat('*') {
                v *= self.factor()?;
            } else if self.eat('/') {
                let d = self.factor()?;
                if d == 0.0 {
                    return None;
                }
                v /= d;
            } else if self.chars[self.pos..].starts_with(&['o', 'f']) {
                // "15% of 80" — percent-of binds like multiplication.
                self.pos += 2;
                v = v / 100.0 * self.factor()?;
            } else {
                return Some(v);
            }
        }
    }
    fn factor(&mut self) -> Option<f64> {
        let mut v = self.unary()?;
        if self.eat('^') {
            v = v.powf(self.factor()?);
        }
        if self.eat('%') {
            // Standalone percent: "50%" = 0.5 (percent-of handled in term,
            // where the % is consumed before `of` is seen... see below).
            v /= 100.0;
        }
        Some(v)
    }
    fn unary(&mut self) -> Option<f64> {
        self.skip_ws();
        if self.eat('-') {
            return Some(-self.unary()?);
        }
        if self.chars[self.pos..].starts_with(&['s', 'q', 'r', 't']) {
            self.pos += 4;
            let v = self.unary()?;
            return if v < 0.0 { None } else { Some(v.sqrt()) };
        }
        self.atom()
    }
    fn atom(&mut self) -> Option<f64> {
        self.skip_ws();
        if self.eat('(') {
            let v = self.expr()?;
            if !self.eat(')') {
                return None;
            }
            return Some(v);
        }
        let start = self.pos;
        while matches!(self.peek(), Some(c) if c.is_ascii_digit() || c == '.') {
            self.pos += 1;
        }
        if start == self.pos {
            return None;
        }
        self.chars[start..self.pos].iter().collect::<String>().parse().ok()
    }
}

pub fn eval_math(query: &str) -> Option<f64> {
    let normalized = normalize_math(query)?;
    // Percent-of: rewrite "15 % of 80" so factor() does not eat the % first.
    // normalize emits "15% of 80"; parser term sees factor=15 with % eaten
    // (0.15) then `of` multiplies by 80/… — guard by rewriting to "*".
    let normalized = normalized.split_whitespace().collect::<Vec<_>>().join(" ");
    let normalized = normalized.replace("% of", " of");
    let mut p = Parser { chars: normalized.chars().collect(), pos: 0, _src: query };
    let v = p.expr()?;
    p.skip_ws();
    if p.pos != p.chars.len() || !v.is_finite() {
        return None;
    }
    Some(v)
}

pub fn calc_row(query: &str) -> Option<Row> {
    let v = eval_math(query)?;
    Some(Row::new(RowKind::Calculator, fmt_num(v), query.trim().to_string(), 1200))
}

// --------------------------------------------------------------------- units

/// (aliases, canonical label, factor to base). Length base = meter,
/// mass base = kilogram. Temperature is affine and handled separately.
const UNITS: &[(&[&str], &str, f64)] = &[
    (&["km", "kilometer", "kilometers", "kilometro", "kilometros"], "km", 1000.0),
    (&["m", "meter", "meters", "metro", "metros"], "m", 1.0),
    (&["cm", "centimeter", "centimeters", "centimetro", "centimetros"], "cm", 0.01),
    (&["mm", "millimeter", "millimeters"], "mm", 0.001),
    (&["mile", "miles", "mi", "milla", "millas"], "miles", 1609.344),
    (&["ft", "foot", "feet", "pie", "pies"], "ft", 0.3048),
    (&["in", "inch", "inches", "pulgada", "pulgadas"], "in", 0.0254),
    (&["kg", "kilogram", "kilograms", "kilo", "kilos"], "kg", 1.0),
    (&["g", "gram", "grams", "gramo", "gramos"], "g", 0.001),
    (&["lb", "lbs", "pound", "pounds", "libra", "libras"], "lb", 0.45359237),
    (&["oz", "ounce", "ounces", "onza", "onzas"], "oz", 0.028349523125),
];

fn unit_lookup(name: &str) -> Option<(&'static str, f64, &'static str)> {
    // Dimension tag prevents cross-dimension claims ("5 km in kg").
    for (aliases, label, factor) in UNITS {
        if aliases.contains(&name) {
            let dim = if ["km", "m", "cm", "mm", "miles", "ft", "in"].contains(label) {
                "length"
            } else {
                "mass"
            };
            return Some((label, *factor, dim));
        }
    }
    None
}

pub fn unit_row(query: &str) -> Option<Row> {
    let folded = fold(query.trim()).replace(',', "");
    // Shapes: "5 km in miles", "5km in m", "100 f to c", "5 kilometros en millas"
    let parts: Vec<&str> = folded.split_whitespace().collect();
    let (value, from, to) = match parts.as_slice() {
        [num, from, sep, to] if ["in", "to", "en", "a"].contains(sep) => {
            (num.parse::<f64>().ok()?, *from, *to)
        }
        [joined, sep, to] if ["in", "to", "en", "a"].contains(sep) => {
            let split = joined.find(|c: char| c.is_alphabetic())?;
            (joined[..split].parse::<f64>().ok()?, &joined[split..], *to)
        }
        _ => return None,
    };
    // Affine temperature.
    let temp = |u: &str| match u {
        "c" | "celsius" | "centigrade" => Some('c'),
        "f" | "fahrenheit" => Some('f'),
        _ => None,
    };
    if let (Some(f), Some(t)) = (temp(from), temp(to)) {
        if f == t {
            return None;
        }
        let v = if f == 'f' { (value - 32.0) * 5.0 / 9.0 } else { value * 9.0 / 5.0 + 32.0 };
        let label = if t == 'c' { "°C" } else { "°F" };
        return Some(Row::new(
            RowKind::Unit,
            format!("{} {label}", fmt_num(v)),
            query.trim().to_string(),
            1200,
        ));
    }
    let (from_label, from_factor, from_dim) = unit_lookup(from)?;
    let (to_label, to_factor, to_dim) = unit_lookup(to)?;
    if from_dim != to_dim || from_label == to_label {
        return None;
    }
    let v = value * from_factor / to_factor;
    Some(Row::new(
        RowKind::Unit,
        format!("{} {to_label}", fmt_num(v)),
        format!("{} {from_label}", fmt_num(value)),
        1200,
    ))
}

// ---------------------------------------------------------------------- date

fn days_from_civil(y: i32, m: u32, d: u32) -> i64 {
    // Howard Hinnant's algorithm; proleptic Gregorian.
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as i64;
    let mp = ((m + 9) % 12) as i64;
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era as i64 * 146097 + doe - 719468
}

/// Date stub rows: named-day countdowns only. Full date grammar
/// (timezones, "next friday", arithmetic) is deliberately not claimed.
pub fn date_row(query: &str, today: Today) -> Option<Row> {
    let q = fold(query.trim());
    let (month, day, label) = match q.as_str() {
        "days until christmas" | "dias hasta navidad" | "days till christmas" => {
            (12, 25, "Christmas")
        }
        "days until new year" | "dias hasta ano nuevo" | "days until new years" => {
            (1, 1, "New Year")
        }
        "days until halloween" | "dias hasta halloween" => (10, 31, "Halloween"),
        _ => return None,
    };
    let mut year = today.year;
    let mut diff =
        days_from_civil(year, month, day) - days_from_civil(today.year, today.month, today.day);
    if diff < 0 {
        year += 1;
        diff = days_from_civil(year, month, day)
            - days_from_civil(today.year, today.month, today.day);
    }
    let title = if diff == 0 {
        format!("{label} is today")
    } else if diff == 1 {
        format!("1 day until {label}")
    } else {
        format!("{diff} days until {label}")
    };
    Some(Row::new(RowKind::Date, title, query.trim().to_string(), 1150))
}

// ----------------------------------------------------------------- translate

/// Offline ES/EN stub dictionary. Real bundle (TSV, lazy, ≤2 MB) replaces
/// this table; the row contract stays. Keys are folded.
const DICT_ES_EN: &[(&str, &str)] = &[
    ("gracias", "thank you"), ("hola", "hello"), ("adios", "goodbye"),
    ("por favor", "please"), ("buenos dias", "good morning"),
    ("buenas noches", "good night"), ("buenas tardes", "good afternoon"),
    ("feliz cumpleanos", "happy birthday"), ("feliz navidad", "merry christmas"),
    ("te quiero", "I love you"), ("como estas", "how are you"),
    ("muy bien", "very well"), ("perdon", "sorry"), ("perdona", "excuse me"),
    ("si", "yes"), ("no", "no"), ("agua", "water"), ("comida", "food"),
    ("casa", "house"), ("perro", "dog"), ("gato", "cat"), ("libro", "book"),
    ("escuela", "school"), ("trabajo", "work"), ("dinero", "money"),
    ("tiempo", "time"), ("dia", "day"), ("noche", "night"), ("hoy", "today"),
    ("manana", "tomorrow"), ("ayer", "yesterday"), ("amigo", "friend"),
    ("familia", "family"), ("amor", "love"), ("feliz", "happy"),
    ("triste", "sad"), ("grande", "big"), ("pequeno", "small"),
    ("nuevo", "new"), ("viejo", "old"), ("bueno", "good"), ("malo", "bad"),
    ("donde", "where"), ("cuando", "when"), ("porque", "why"),
    ("cuanto cuesta", "how much does it cost"), ("la cuenta", "the check"),
    ("bano", "bathroom"), ("ayuda", "help"), ("bienvenido", "welcome"),
    ("salud", "cheers"), ("vamos", "let's go"), ("claro", "of course"),
];

fn lookup_es(phrase_folded: &str) -> Option<&'static str> {
    DICT_ES_EN.iter().find(|(es, _)| *es == phrase_folded).map(|(_, en)| *en)
}
fn lookup_en(phrase_folded: &str) -> Option<&'static str> {
    DICT_ES_EN.iter().find(|(_, en)| fold(en) == phrase_folded).map(|(es, _)| *es)
}

/// Display form for Spanish results (dictionary keys are folded).
fn es_display(folded: &str) -> String {
    match folded {
        "adios" => "adiós".into(),
        "feliz cumpleanos" => "feliz cumpleaños".into(),
        "buenos dias" => "buenos días".into(),
        "como estas" => "¿cómo estás?".into(),
        "perdon" => "perdón".into(),
        "si" => "sí".into(),
        "manana" => "mañana".into(),
        "bano" => "baño".into(),
        "pequeno" => "pequeño".into(),
        "donde" => "dónde".into(),
        "cuando" => "cuándo".into(),
        "porque" => "por qué".into(),
        "cuanto cuesta" => "¿cuánto cuesta?".into(),
        other => other.to_string(),
    }
}

/// Translate triggers: `X in spanish`, `X en ingles`, `translate X`,
/// `traduce X`. Default direction ES<->EN by dictionary hit. A claimed
/// trigger with no dictionary hit yields an honest low-score miss row
/// with no copy action; no trigger = fall through.
pub fn translate_row(query: &str) -> Option<Row> {
    let q = query.trim();
    let folded = fold(q);
    let (phrase, target): (String, Option<&str>) =
        if let Some(p) = folded.strip_suffix(" in spanish") {
            (p.trim().to_string(), Some("es"))
        } else if let Some(p) = folded.strip_suffix(" in english") {
            (p.trim().to_string(), Some("en"))
        } else if let Some(p) = folded.strip_suffix(" en espanol") {
            (p.trim().to_string(), Some("es"))
        } else if let Some(p) = folded.strip_suffix(" en ingles") {
            (p.trim().to_string(), Some("en"))
        } else if let Some(p) = folded.strip_prefix("translate ") {
            (p.trim().to_string(), None)
        } else if let Some(p) = folded.strip_prefix("traduce ") {
            (p.trim().to_string(), None)
        } else {
            return None;
        };
    if phrase.is_empty() {
        return None;
    }
    let to_es = match target {
        Some("es") => true,
        Some(_) => false,
        None => lookup_en(&phrase).is_some() || lookup_es(&phrase).is_none(),
    };
    let hit = if to_es {
        lookup_en(&phrase).map(es_display)
    } else {
        lookup_es(&phrase).map(str::to_string)
    };
    match hit {
        Some(text) => Some(Row::new(
            RowKind::Translate,
            text,
            if to_es { "Spanish · offline".into() } else { "English · offline".into() },
            1100,
        )),
        None => Some(Row {
            kind: RowKind::TranslateMiss,
            title: "Not in the offline dictionary".into(),
            subtitle: "Spanish / English · offline".into(),
            score: 150, // never shadows a real app
            copy_text: None,
        }),
    }
}

/// One ranked launcher list: extra row (if claimed) merged with app hits.
/// Deterministic: score desc, then title, then id. Calc claims sit above
/// an exact app match; a translate miss sits below any real app hit.
pub fn merged_rank(
    query: &str,
    apps: &[crate::grid::AppEntry],
    today: Today,
) -> Vec<(i32, String)> {
    let q = fold(query.trim());
    let mut out: Vec<(i32, String, String)> = Vec::new();
    if let Some(row) = extra_row(query, today) {
        out.push((row.score, row.title, "extra".to_string()));
    }
    if !q.is_empty() {
        for app in apps {
            if let Some(s) = crate::fuzzy_score(&q, &fold(&app.name)) {
                out.push((s, app.name.clone(), app.id.clone()));
            }
        }
    }
    out.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)).then_with(|| a.2.cmp(&b.2)));
    out.into_iter().map(|(s, t, _)| (s, t)).collect()
}
