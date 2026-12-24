pub fn query(input: &str) -> Option<String> {
    let lower = input.trim().to_ascii_lowercase();
    let words: Vec<&str> = lower.split_whitespace().collect();
    let joined = if words.len() > 2 && words[0] == "what" && words[1] == "is" { words[2..].join(" ") } else { lower.clone() };
    let expr = joined.trim_end();
    let expr = expr.strip_suffix('?').unwrap_or(expr);
    let normalized = expr.split_whitespace().map(|w| match w {
        "plus" => "+",
        "minus" => "-",
        "times" => "*",
        _ => w
    }).collect::<Vec<_>>().join(" ");
    let mut parser = Parser(normalized.trim());
    let value = parser.expression(0, 0)?;
    (parser.0.trim().is_empty() && value.is_finite()).then(|| if value == 0.0 {
        "0".into()
    } else {
        value.to_string()
    })
}

struct Parser<'a>(&'a str);

impl Parser<'_> {
    fn take(&mut self, c: char) -> bool {
        self.0 = self.0.trim_start();
        if let Some(rest) = self.0.strip_prefix(c) {
            self.0 = rest;
            true
        } else {
            false
        }
    }

    fn expression(&mut self, min: u8, depth: u8) -> Option<f64> {
        if depth > 64 {
            return None;
        }
        let mut lhs = if self.take('+') {
            self.expression(3, depth + 1)?
        } else if self.take('-') {
            -self.expression(3, depth + 1)?
        } else if self.take('(') {
            let val = self.expression(0, depth + 1)?;
            if !self.take(')') {
                return None;
            }
            val
        } else {
            let n = self.0.bytes().take_while(|b| b.is_ascii_digit() || *b == b'.').count();
            let val = self.0[..n].parse().ok()?;
            self.0 = &self.0[n..];
            val
        };
        loop {
            self.0 = self.0.trim_start();
            let Some(op) = self.0.as_bytes().first().copied() else {
                break;
            };
            let precedence = match op {
                b'+' | b'-' => 1,
                b'*' | b'x' | b'/' => 2,
                _ => break
            };
            if precedence < min {
                break;
            }
            self.0 = &self.0[1..];
            let rhs = self.expression(precedence + 1, depth + 1)?;
            lhs = match op {
                b'+' => lhs+rhs,
                b'-' => lhs-rhs,
                b'/' => lhs/rhs,
                _ => lhs*rhs
            };
            if !lhs.is_finite() {
                return None;
            }
        }
        Some(lhs)
    }
}
