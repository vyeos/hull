//! Finds the code to type in a notification ("Your verification code is 123 456"), so the island can offer to copy it. All of it
//! happens on this PC, in memory: neither the text nor the code is written anywhere.

/// Words that say a number is such a code, in some of the languages they come in. In small letters.
const SAYS: [&str; 30] = [
    "code", "otp", "passcode", "pin", "one-time", "one time", "verification", "verify", "2fa", "two-factor", "authenticat", "log in", "login", "sign in", "sign-in", "código", "codigo", "codice", "kód", "kod", "koden", "bestätigung", "vérification",
    "verificación", "verificação", "verifica", "doğrulama", "код", "验证码", "認証",
];

fn is_code(t: &str) -> bool {
    let n = t.chars().count();
    let digits = t.chars().filter(char::is_ascii_digit).count();
    if digits == n {
        // A year on its own is more often a year.
        return (4..=8).contains(&n) && !(n == 4 && (t.starts_with("19") || t.starts_with("20")));
    }
    (6..=8).contains(&n) && digits >= 2 && t.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
}

/// The code in a text, without the spaces or dashes it was written with. None: there is none, or it is not clear that it is one.
pub fn find(text: &str) -> Option<String> {
    let low = text.to_lowercase();
    // Where the first such word is, in characters: of several numbers, the one nearest after it is meant.
    let said = SAYS.iter().filter_map(|w| low.find(w)).min().map(|b| low[..b].chars().count())?;
    let c: Vec<char> = text.chars().collect();
    let word = |x: char| x.is_ascii_alphanumeric();
    let mut parts: Vec<(usize, usize)> = Vec::new();
    let mut i = 0;
    while i < c.len() {
        if !word(c[i]) {
            i += 1;
            continue;
        }
        let from = i;
        while i < c.len() && word(c[i]) {
            i += 1;
        }
        parts.push((from, i));
    }
    let of = |(a, b): (usize, usize)| c[a..b].iter().collect::<String>();
    let mut found: Vec<(usize, String)> = Vec::new();
    let mut k = 0;
    while k < parts.len() {
        let (a, b) = parts[k];
        // Part of a price, a time, a date, an address or a longer number: not a code.
        let before = a.checked_sub(1).map(|i| c[i]);
        let after = (c.get(b).copied(), c.get(b + 1).copied());
        let other = matches!(before, Some('$' | '€' | '£' | '#' | '/' | '@' | '+' | '*')) || matches!(before, Some('.' | ',' | ':')) && a >= 2 && c[a - 2].is_ascii_digit();
        let goes_on = matches!(after.0, Some('/' | '@' | '%' | '€')) || matches!(after, (Some(':' | '.' | ','), Some(d)) if d.is_ascii_digit());
        let t = of((a, b));
        // "123 456" and "123-456" are one; so is what follows "G-".
        let twin = parts.get(k + 1).filter(|n| n.0 == b + 1 && matches!(c[b], ' ' | '-') && n.1 - n.0 == 3).map(|n| of(*n)).filter(|x| t.len() == 3 && (t.clone() + x).bytes().all(|d| d.is_ascii_digit()));
        if !other && !goes_on {
            if let Some(x) = twin {
                found.push((a, t + &x));
                k += 2;
                continue;
            }
            if is_code(&t) {
                found.push((a, t));
            }
        }
        k += 1;
    }
    found.iter().find(|f| f.0 >= said).or(found.first()).map(|f| f.1.clone())
}

#[cfg(test)]
mod tests {
    use super::find;

    #[test]
    fn codes_are_found_and_nothing_else() {
        let is = |t: &str, c: &str| assert_eq!(find(t).as_deref(), Some(c), "{t}");
        is("Your verification code is 482913. Do not share it.", "482913");
        is("G-482913 is your Google verification code.", "482913");
        is("Use code 123 456 to sign in", "123456");
        is("Login code: 123-456", "123456");
        is("Your Steam Guard code: K7P2QX", "K7P2QX");
        is("Order 99812345: your PIN is 4821", "4821");
        is("Tu código es 0042", "0042");
        is("Dein Bestätigungscode lautet 771200", "771200");
        for t in ["Meeting at 15:30 in room 4821", "Your code review is ready", "Use code SAVE at checkout by 2026", "Verify your payment of $1200", "Login from 192.168.1.20", "Sign in to see 25% off", "", "验证码"] {
            assert_eq!(find(t), None, "{t}");
        }
    }
}
