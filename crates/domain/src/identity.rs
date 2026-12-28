//! Format checks shared by the server and offline data entry.

pub fn is_state_code(v: &str) -> bool {
    v.len() == 2 && v.parse::<u8>().is_ok_and(|n| (1..=38).contains(&n) || n == 97 || n == 96 || n == 99)
}

pub fn is_email(v: &str) -> bool {
    let Some((local, domain)) = v.rsplit_once('@') else { return false };
    !local.is_empty()
        && v.len() <= 254
        && domain.contains('.')
        && !domain.starts_with('.')
        && !domain.ends_with('.')
        && !v.chars().any(|c| c.is_whitespace() || c.is_control() || "<>,;\"".contains(c))
        && !local.contains('@')
}

/// 15 characters, `NN AAAAA NNNN A X Z C`, with the base-36 mod checksum in the last one.
pub fn is_gstin(v: &str) -> bool {
    const ALPHABET: &[u8] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ";
    let b = v.as_bytes();
    if b.len() != 15 || !is_state_code(&v.chars().take(2).collect::<String>()) {
        return false;
    }
    let Some(values) = b.iter().map(|c| ALPHABET.iter().position(|a| a == c)).collect::<Option<Vec<_>>>()
    else {
        return false;
    };
    let sum: usize = values[..14]
        .iter()
        .enumerate()
        .map(|(i, v)| {
            let p = v * (1 + i % 2);
            p / 36 + p % 36
        })
        .sum();
    values[14] == (36 - sum % 36) % 36
}

pub fn is_phone(v: &str) -> bool {
    let digits = v.chars().filter(char::is_ascii_digit).count();
    (7..=15).contains(&digits) && v.chars().all(|c| c.is_ascii_digit() || " +-()".contains(c))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gstin_checksum() {
        assert!(is_gstin("27AAPFU0939F1ZV"));
        assert!(!is_gstin("27AAPFU0939F1ZW"));
        assert!(!is_gstin("27aapfu0939f1zv"));
        assert!(!is_gstin("00AAPFU0939F1ZV"));
        assert!(!is_gstin("é7AAPFU0939F1Z"));
    }

    #[test]
    fn emails() {
        assert!(is_email("a.b@example.co.in"));
        for bad in ["a@b", "@x.com", "a b@x.com", "a@x.com\nBcc: y@z.com", "a@b@c.com"] {
            assert!(!is_email(bad), "{bad}");
        }
    }
}
