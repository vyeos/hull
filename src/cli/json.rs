//! Just enough JSON to write `--json` output, and to read back what the running Hull says about itself.

/// Nothing Hull reads goes deeper; something that does could use up a thread's stack.
const DEEPEST: usize = 128;

#[derive(Clone, Debug, PartialEq)]
pub enum J {
    Null,
    B(bool),
    N(f64),
    S(String),
    A(Vec<J>),
    O(Vec<(String, J)>),
}

impl J {
    pub fn s(v: impl Into<String>) -> J {
        J::S(v.into())
    }
    pub fn obj<const N: usize>(v: [(&str, J); N]) -> J {
        J::O(v.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
    }
    pub fn opt<T>(v: Option<T>, f: impl Fn(T) -> J) -> J {
        v.map(f).unwrap_or(J::Null)
    }

    /// The value under a name (None: not an object, or it has none; null counts as none).
    pub fn get(&self, key: &str) -> Option<&J> {
        let J::O(v) = self else { return None };
        v.iter().find(|(k, _)| k == key).map(|(_, v)| v).filter(|v| **v != J::Null)
    }
    pub fn num(&self) -> Option<f64> {
        if let J::N(n) = self { Some(*n) } else { None }
    }
    pub fn str(&self) -> Option<&str> {
        if let J::S(s) = self { Some(s) } else { None }
    }
    pub fn list(&self) -> &[J] {
        if let J::A(v) = self { v } else { &[] }
    }

    /// Reads JSON (what `J` writes; enough of the rest). None when it is not JSON.
    pub fn parse(s: &str) -> Option<J> {
        let c: Vec<char> = s.chars().collect();
        let mut i = 0;
        let v = value(&c, &mut i, 0)?;
        skip(&c, &mut i);
        (i == c.len()).then_some(v)
    }
}

fn skip(c: &[char], i: &mut usize) {
    while c.get(*i).is_some_and(|x| x.is_whitespace()) {
        *i += 1;
    }
}

fn text(c: &[char], i: &mut usize) -> Option<String> {
    *i += 1;
    let mut out = String::new();
    loop {
        match c.get(*i)? {
            '"' => {
                *i += 1;
                return Some(out);
            }
            '\\' => {
                *i += 1;
                match c.get(*i)? {
                    'n' => out.push('\n'),
                    't' => out.push('\t'),
                    'r' => out.push('\r'),
                    'u' => {
                        let four = |at: usize| u32::from_str_radix(&c.get(at..at + 4)?.iter().collect::<String>(), 16).ok();
                        let mut n = four(*i + 1)?;
                        *i += 4;
                        // One past the first 65,536 comes as two.
                        if (0xD800..0xDC00).contains(&n) && c.get(*i + 1) == Some(&'\\') && c.get(*i + 2) == Some(&'u') {
                            if let Some(low) = four(*i + 3).filter(|l| (0xDC00..0xE000).contains(l)) {
                                n = 0x10000 + ((n - 0xD800) << 10) + (low - 0xDC00);
                                *i += 6;
                            }
                        }
                        out.push(char::from_u32(n).unwrap_or('\u{fffd}'));
                    }
                    x => out.push(*x),
                }
            }
            x => out.push(*x),
        }
        *i += 1;
    }
}

/// `deep`: how many lists and objects it is in.
fn value(c: &[char], i: &mut usize, deep: usize) -> Option<J> {
    if deep > DEEPEST {
        return None;
    }
    skip(c, i);
    match c.get(*i)? {
        '"' => text(c, i).map(J::S),
        '[' | '{' => {
            let obj = c[*i] == '{';
            let close = if obj { '}' } else { ']' };
            let (mut a, mut o) = (Vec::new(), Vec::new());
            *i += 1;
            loop {
                skip(c, i);
                match c.get(*i)? {
                    x if *x == close => {
                        *i += 1;
                        return Some(if obj { J::O(o) } else { J::A(a) });
                    }
                    ',' => *i += 1,
                    '"' if obj => {
                        let k = text(c, i)?;
                        skip(c, i);
                        if *c.get(*i)? != ':' {
                            return None;
                        }
                        *i += 1;
                        o.push((k, value(c, i, deep + 1)?));
                    }
                    _ if obj => return None,
                    _ => a.push(value(c, i, deep + 1)?),
                }
            }
        }
        _ => {
            let from = *i;
            while c.get(*i).is_some_and(|x| x.is_alphanumeric() || "+-.".contains(*x)) {
                *i += 1;
            }
            match c[from..*i].iter().collect::<String>().as_str() {
                "true" => Some(J::B(true)),
                "false" => Some(J::B(false)),
                "null" => Some(J::Null),
                n => n.parse().ok().map(J::N),
            }
        }
    }
}

fn quote(f: &mut std::fmt::Formatter<'_>, s: &str) -> std::fmt::Result {
    f.write_str("\"")?;
    for ch in s.chars() {
        match ch {
            '"' => f.write_str("\\\"")?,
            '\\' => f.write_str("\\\\")?,
            '\n' => f.write_str("\\n")?,
            '\r' => f.write_str("\\r")?,
            '\t' => f.write_str("\\t")?,
            c if (c as u32) < 0x20 => write!(f, "\\u{:04x}", c as u32)?,
            c => write!(f, "{c}")?,
        }
    }
    f.write_str("\"")
}

impl std::fmt::Display for J {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            J::Null => f.write_str("null"),
            J::B(b) => write!(f, "{b}"),
            J::N(n) => write!(f, "{n}"),
            J::S(s) => quote(f, s),
            J::A(v) => {
                f.write_str("[")?;
                for (i, x) in v.iter().enumerate() {
                    write!(f, "{}{x}", if i > 0 { ", " } else { "" })?;
                }
                f.write_str("]")
            }
            J::O(v) => {
                f.write_str("{")?;
                for (i, (k, x)) in v.iter().enumerate() {
                    f.write_str(if i > 0 { ", " } else { "" })?;
                    quote(f, k)?;
                    write!(f, ": {x}")?;
                }
                f.write_str("}")
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_and_reads_back() {
        let j = J::obj([("a", J::s("x \"y\"\\\n\u{1}é")), ("b", J::A(vec![J::N(1.0), J::N(0.5), J::Null])), ("c", J::obj([("d", J::B(true))]))]);
        assert_eq!(J::parse(&j.to_string()), Some(j.clone()));
        assert_eq!(J::obj([("n", J::N(3.0))]).to_string(), r#"{"n": 3}"#);
        for bad in ["{", "[1", "{1:2}", "nope", "\"a", "1 2"] {
            assert_eq!(J::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn too_deep_is_not_read() {
        let deep = |n: usize| "[".repeat(n) + &"]".repeat(n);
        assert!(J::parse(&deep(100)).is_some());
        // Read all the way down it would take the whole program with it.
        assert_eq!(J::parse(&deep(10_000)), None);
        assert_eq!(J::parse(&"{\"a\":".repeat(10_000)), None);
        // Many beside each other are not deep.
        assert!(J::parse(&format!("[{}[]]", "[],".repeat(1000))).is_some());
    }
}
