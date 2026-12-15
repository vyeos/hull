//! The search palette's calculator: `12.5 * (4 + 1)`, `20% of 80`, `2^10`, `sqrt(2)`, `sin(pi/2)`, `1,200 / 3`. Pure.

struct P<'a> {
    s: &'a [char],
    i: usize,
    /// Operators and functions met: a lone number is not a sum.
    ops: usize,
}

/// The value of an expression; None when it is not one (or is not finite).
pub fn eval(s: &str) -> Option<f64> {
    parse(s).map(|r| r.0)
}

/// Whether something typed without `=` is meant as a sum: it has an operator or a function.
pub fn is_sum(s: &str) -> bool {
    parse(s).is_some_and(|r| r.1 > 0)
}

fn parse(s: &str) -> Option<(f64, usize)> {
    let chars: Vec<char> = s.to_lowercase().replace('×', "*").replace('÷', "/").replace('−', "-").replace(" of ", "*").chars().filter(|c| !c.is_whitespace()).collect();
    if chars.is_empty() {
        return None;
    }
    let mut p = P { s: &chars, i: 0, ops: 0 };
    let v = p.sum()?;
    (p.i == chars.len() && v.is_finite()).then_some((v, p.ops))
}

impl P<'_> {
    fn peek(&self) -> Option<char> {
        self.s.get(self.i).copied()
    }
    fn eat(&mut self, c: char) -> bool {
        let y = self.peek() == Some(c);
        self.i += y as usize;
        y
    }

    fn sum(&mut self) -> Option<f64> {
        let mut v = self.product()?;
        loop {
            if self.eat('+') {
                self.ops += 1;
                v += self.product()?;
            } else if self.eat('-') {
                self.ops += 1;
                v -= self.product()?;
            } else {
                return Some(v);
            }
        }
    }

    fn product(&mut self) -> Option<f64> {
        let mut v = self.sign()?;
        loop {
            if self.eat('*') {
                self.ops += 1;
                v *= self.sign()?;
            } else if self.eat('/') {
                self.ops += 1;
                v /= self.sign()?;
            } else {
                return Some(v);
            }
        }
    }

    fn sign(&mut self) -> Option<f64> {
        if self.eat('-') {
            return Some(-self.sign()?);
        }
        if self.eat('+') {
            return self.sign();
        }
        self.power()
    }

    fn power(&mut self) -> Option<f64> {
        let v = self.percent()?;
        if self.eat('^') {
            self.ops += 1;
            return Some(v.powf(self.sign()?));
        }
        Some(v)
    }

    /// A value, and "%" after it: a hundredth, or (with a value next) the remainder.
    fn percent(&mut self) -> Option<f64> {
        let mut v = self.value()?;
        while self.eat('%') {
            self.ops += 1;
            if self.peek().is_some_and(|c| c.is_ascii_digit() || c == '(') { v %= self.value()? } else { v /= 100.0 }
        }
        while self.eat('!') {
            self.ops += 1;
            if v < 0.0 || v.fract() != 0.0 || v > 170.0 {
                return None;
            }
            v = (1..=v as u64).map(|n| n as f64).product();
        }
        Some(v)
    }

    fn value(&mut self) -> Option<f64> {
        if self.eat('(') {
            let v = self.sum()?;
            return self.eat(')').then_some(v);
        }
        let c = self.peek()?;
        if c.is_ascii_digit() || c == '.' {
            let from = self.i;
            // A comma between digits groups them: 1,200.
            while self.peek().is_some_and(|c| c.is_ascii_digit() || c == '.' || c == ',') {
                self.i += 1;
            }
            let mut t: String = self.s[from..self.i].iter().filter(|c| **c != ',').collect();
            // 1.2e6
            if self.peek() == Some('e') && self.s.get(self.i + 1).is_some_and(|c| c.is_ascii_digit() || *c == '-') {
                let from = self.i;
                self.i += 2;
                while self.peek().is_some_and(|c| c.is_ascii_digit()) {
                    self.i += 1;
                }
                t.extend(&self.s[from..self.i]);
            }
            return t.parse().ok();
        }
        if c.is_alphabetic() || c == '√' {
            let from = self.i;
            while self.peek().is_some_and(|c| c.is_alphabetic() || c == '√') {
                self.i += 1;
            }
            let name: String = self.s[from..self.i].iter().collect();
            match name.as_str() {
                "pi" => return Some(std::f64::consts::PI),
                "e" => return Some(std::f64::consts::E),
                _ => {}
            }
            self.ops += 1;
            let f: fn(f64) -> f64 = match name.as_str() {
                "sqrt" | "√" => f64::sqrt,
                "cbrt" => f64::cbrt,
                "sin" => f64::sin,
                "cos" => f64::cos,
                "tan" => f64::tan,
                "asin" => f64::asin,
                "acos" => f64::acos,
                "atan" => f64::atan,
                "ln" => f64::ln,
                "log" => f64::log10,
                "exp" => f64::exp,
                "abs" => f64::abs,
                "round" => f64::round,
                "floor" => f64::floor,
                "ceil" => f64::ceil,
                _ => return None,
            };
            return Some(f(self.value()?));
        }
        None
    }
}

/// A result as it is shown and copied: no more digits than it has, up to ten after the point.
pub fn show(v: f64) -> String {
    if v != 0.0 && (v.abs() >= 1e15 || v.abs() < 1e-9) {
        return format!("{v:e}");
    }
    let s = format!("{v:.10}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".into() } else { s.to_string() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sums() {
        for (s, v) in [
            ("2+3*4", "14"),
            ("(2+3)*4", "20"),
            ("2^3^2", "512"),
            ("-2^2", "-4"),
            ("20% of 80", "16"),
            ("10 % 3", "1"),
            ("50%", "0.5"),
            ("1,200/3", "400"),
            ("sqrt(16) + abs(-2)", "6"),
            ("0.1+0.2", "0.3"),
            ("5!", "120"),
            ("sin(pi/2)", "1"),
            ("2e3 × 2", "4000"),
        ] {
            assert_eq!(eval(s).map(show).as_deref(), Some(v), "{s}");
        }
        for s in ["", "2+", "abc", "1/0", "(2", "notepad", "2 3 x", "1.2.3"] {
            assert!(eval(s).is_none(), "{s}");
        }
        assert!(is_sum("2+2") && !is_sum("2026") && !is_sum("word"));
    }
}
