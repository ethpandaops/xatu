const DIGITS: &[u8; 16] = b"0123456789abcdef";

pub(crate) fn prefixed(b: &[u8]) -> String {
    let mut s = String::with_capacity(2 + b.len() * 2);
    s.push_str("0x");
    for byte in b {
        s.push(char::from(DIGITS[usize::from(byte >> 4)]));
        s.push(char::from(DIGITS[usize::from(byte & 0x0f)]));
    }
    s
}

// Go's `%#x` prints an empty byte slice as "".
pub(crate) fn go_sharp(b: &[u8]) -> String {
    if b.is_empty() { String::new() } else { prefixed(b) }
}

pub(crate) fn trimmed(s: String) -> String {
    if s.len() <= 12 {
        return s;
    }
    format!("{}...{}", &s[..5], &s[s.len() - 5..])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_like_go() {
        assert_eq!(prefixed(&[]), "0x");
        assert_eq!(go_sharp(&[]), "");
        assert_eq!(go_sharp(&[0xab, 0x01]), "0xab01");
        assert_eq!(trimmed("0x0123456789abcdef".into()), "0x012...bcdef");
        assert_eq!(trimmed("0x0123".into()), "0x0123");
    }
}
