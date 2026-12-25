//! Rich notification records parsed from daemon `list-rich`/`banners`
//! fields (tab-joined, percent-encoded subfields; see daemon state).

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RichNotification {
    pub id: u64,
    pub app: String,
    pub title: String,
    pub body: String,
    pub app_icon: String,
    pub urgency: String,
    pub arrived_at: i64,
    pub expires_after: Option<i64>,
    pub actions: Vec<(String, String)>, // (key, label)
    pub category: String,
}

fn dec(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '%' {
            let a = chars.next();
            let b = chars.next();
            match (a, b) {
                (Some('2'), Some('5')) => out.push('%'),
                (Some('0'), Some('9')) => out.push('\t'),
                (Some('0'), Some('A')) => out.push('\n'),
                (Some('0'), Some('D')) => out.push('\r'),
                (Some('3'), Some('B')) => out.push(';'),
                (Some('3'), Some('D')) => out.push('='),
                (Some(x), Some(y)) => {
                    out.push('%');
                    out.push(x);
                    out.push(y);
                }
                _ => out.push('%'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

pub fn parse_rich(field: &str) -> Option<RichNotification> {
    let parts: Vec<&str> = field.split('\t').collect();
    if parts.len() < 9 {
        return None;
    }
    let actions = if parts[8].is_empty() {
        Vec::new()
    } else {
        parts[8].split(';').filter_map(|pair| {
            let (k, v) = pair.split_once('=')?;
            Some((dec(k), dec(v)))
        }).collect()
    };
    Some(RichNotification {
        id: parts[0].parse().ok()?,
        app: dec(parts[1]),
        title: dec(parts[2]),
        body: dec(parts[3]),
        app_icon: dec(parts[4]),
        urgency: parts[5].to_string(),
        arrived_at: parts[6].parse().unwrap_or(0),
        expires_after: parts[7].parse::<i64>().ok().filter(|v| *v >= 0),
        actions,
        category: parts.get(9).map(|s| dec(s)).unwrap_or_default(),
    })
}

impl RichNotification {
    pub fn is_critical(&self) -> bool {
        self.urgency == "critical"
    }
    /// Banner action buttons: non-default actions (default = click).
    pub fn buttons(&self) -> Vec<&(String, String)> {
        self.actions.iter().filter(|(k, _)| k != "default").take(3).collect()
    }
    pub fn has_default_action(&self) -> bool {
        self.actions.iter().any(|(k, _)| k == "default")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_rich_roundtrip_shape() {
        let field = "7\tChat\tAda%3B hi\tbody%09tab\tchat-icon\tcritical\t100\t-1\tdefault=Open;reply=Reply%3Dnow\tim.received";
        let n = parse_rich(field).unwrap();
        assert_eq!(n.id, 7);
        assert_eq!(n.title, "Ada; hi");
        assert_eq!(n.body, "body\ttab");
        assert!(n.is_critical());
        assert_eq!(n.expires_after, None);
        assert_eq!(n.buttons().len(), 1);
        assert_eq!(n.buttons()[0].1, "Reply=now");
        assert!(n.has_default_action());
        assert!(parse_rich("junk").is_none());
    }
}
