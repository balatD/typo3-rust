//! `base64_encode()` and `base64_decode()`.

const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// `base64_encode($data)`.
pub fn base64_encode(data: &[u8]) -> Vec<u8> {
    let mut output = Vec::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let bytes = [
            chunk[0],
            chunk.get(1).copied().unwrap_or(0),
            chunk.get(2).copied().unwrap_or(0),
        ];
        let triple = (u32::from(bytes[0]) << 16) | (u32::from(bytes[1]) << 8) | u32::from(bytes[2]);
        for index in 0..4 {
            if index <= chunk.len() {
                output.push(ALPHABET[((triple >> (18 - 6 * index)) & 0x3f) as usize]);
            } else {
                output.push(b'=');
            }
        }
    }
    output
}

/// `base64_decode($data)` (not strict): characters outside the alphabet are skipped.
pub fn base64_decode(data: &[u8]) -> Vec<u8> {
    let mut output = Vec::with_capacity(data.len() / 4 * 3);
    let mut buffer = 0u32;
    let mut bits = 0;
    for &byte in data {
        let Some(value) = ALPHABET.iter().position(|&c| c == byte) else {
            if byte == b'=' {
                break;
            }
            continue;
        };
        buffer = (buffer << 6) | value as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            output.push((buffer >> bits) as u8);
            buffer &= (1 << bits) - 1;
        }
    }
    output
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_like_php() {
        assert_eq!(base64_encode(b""), b"");
        assert_eq!(base64_encode(b"f"), b"Zg==");
        assert_eq!(base64_encode(b"fo"), b"Zm8=");
        assert_eq!(base64_encode(b"foo"), b"Zm9v");
        assert_eq!(
            base64_encode(b"{\"width\":\"800m\"}"),
            b"eyJ3aWR0aCI6IjgwMG0ifQ=="
        );
    }

    #[test]
    fn decodes_like_php() {
        assert_eq!(base64_decode(b"Zm9vYg=="), b"foob");
        assert_eq!(base64_decode(b"Zm9v\nYmFy"), b"foobar");
    }
}
