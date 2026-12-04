/// `bytes` as lowercase hex with a `0x` prefix.
pub fn hex0x(bytes: &[u8]) -> String {
    format!("0x{}", hex::encode(bytes))
}

/// The number of zero bytes in runs longer than `threshold`.
pub fn count_consecutive_empty_bytes(bytes: &[u8], threshold: usize) -> usize {
    let mut count = 0;
    let mut zeros = 0;
    for &b in bytes {
        if b == 0 {
            zeros += 1;
        } else {
            if zeros > threshold {
                count += zeros;
            }
            zeros = 0;
        }
    }
    if zeros > threshold {
        count += zeros;
    }
    count
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_and_empty_byte_counts() {
        assert_eq!(hex0x(&[]), "0x");
        assert_eq!(hex0x(&[0xab, 0x01]), "0xab01");
        assert_eq!(count_consecutive_empty_bytes(&[1, 0, 0, 0, 0, 0, 1, 0, 0], 4), 5);
        assert_eq!(count_consecutive_empty_bytes(&[0, 0, 0, 0, 0, 1, 0, 0, 1], 4), 5);
        assert_eq!(count_consecutive_empty_bytes(&[1, 0, 0, 0, 0, 0, 0], 4), 6);
        assert_eq!(count_consecutive_empty_bytes(&[0, 0, 0, 0], 4), 0);
    }
}
