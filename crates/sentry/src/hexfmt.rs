pub(crate) fn prefixed(b: &[u8]) -> String {
    alloy_primitives::hex::encode_prefixed(b)
}

pub(crate) fn prefixed_or_empty(b: &[u8]) -> String {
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
    fn hex_formats() {
        assert_eq!(prefixed(&[]), "0x");
        assert_eq!(prefixed_or_empty(&[]), "");
        assert_eq!(prefixed_or_empty(&[0xab, 0x01]), "0xab01");
        assert_eq!(trimmed("0x0123456789abcdef".into()), "0x012...bcdef");
        assert_eq!(trimmed("0x0123".into()), "0x0123");
    }
}
