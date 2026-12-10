//! PHP's `crypt()` for the two formats TYPO3's hash classes reach (`$1$` MD5-crypt and
//! `$2?$` Blowfish, both from PHP's bundled implementations), and `password_verify()`'s
//! comparison of its result.

use blowfish::Blowfish;
use md5::{Digest, Md5};

const ITOA64: &[u8; 64] = b"./0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
const BF_ITOA64: &[u8; 64] = b"./ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";

/// `php_crypt()` with `quiet`: `None` where PHP returns `NULL`.
pub(crate) fn php_crypt(password: &[u8], salt: &[u8]) -> Option<Vec<u8>> {
    let at = |i: usize| salt.get(i).copied().unwrap_or(0);
    if at(0) == b'*' && (at(1) == b'0' || at(1) == b'1') {
        return None;
    }
    // The C implementations read the password as a C string.
    let password = c_string(password);
    if at(0) == b'$' && at(1) == b'1' && at(2) == b'$' {
        return Some(md5_crypt(password, salt));
    }
    if at(0) == b'$' && at(1) == b'2' && at(3) == b'$' {
        return blowfish_crypt(password, salt);
    }
    // SHA-crypt and DES are not reachable through TYPO3's hash classes.
    None
}

/// `php_password_bcrypt_verify()`: `crypt()` and a comparison of the whole string.
pub(crate) fn crypt_verify(password: &[u8], hash: &[u8]) -> bool {
    let Some(result) = php_crypt(password, hash) else {
        return false;
    };
    if hash.len() < 13 {
        return false;
    }
    constant_time_eq(&result, hash)
}

pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    let mut status = a.len() ^ b.len();
    for (i, byte) in b.iter().enumerate() {
        status |= usize::from(a.get(i).copied().unwrap_or(0) ^ byte);
    }
    status == 0
}

fn c_string(bytes: &[u8]) -> &[u8] {
    match bytes.iter().position(|&b| b == 0) {
        Some(end) => &bytes[..end],
        None => bytes,
    }
}

fn md5(parts: &[&[u8]]) -> [u8; 16] {
    let mut hasher = Md5::new();
    for part in parts {
        hasher.update(part);
    }
    hasher.finalize().into()
}

/// `php_md5_crypt_r()`.
pub(crate) fn md5_crypt(password: &[u8], salt: &[u8]) -> Vec<u8> {
    const MAGIC: &[u8] = b"$1$";
    let salt = salt.strip_prefix(MAGIC).unwrap_or(salt);
    let salt_length = salt
        .iter()
        .take(8)
        .position(|&c| c == 0 || c == b'$')
        .unwrap_or(salt.len().min(8));
    let salt = &salt[..salt_length];
    let mut context = Md5::new();
    context.update(password);
    context.update(MAGIC);
    context.update(salt);
    let mut alternate = md5(&[password, salt, password]);
    let mut remaining = password.len() as isize;
    while remaining > 0 {
        context.update(&alternate[..remaining.min(16) as usize]);
        remaining -= 16;
    }
    alternate = [0; 16];
    let mut i = password.len();
    while i != 0 {
        if i & 1 != 0 {
            context.update(&alternate[..1]);
        } else {
            context.update(&password[..1]);
        }
        i >>= 1;
    }
    let mut result: [u8; 16] = context.finalize().into();
    for i in 0..1000 {
        let mut round = Md5::new();
        if i & 1 != 0 {
            round.update(password);
        } else {
            round.update(result);
        }
        if i % 3 != 0 {
            round.update(salt);
        }
        if i % 7 != 0 {
            round.update(password);
        }
        if i & 1 != 0 {
            round.update(result);
        } else {
            round.update(password);
        }
        result = round.finalize().into();
    }
    let mut output = MAGIC.to_vec();
    output.extend_from_slice(salt);
    output.push(b'$');
    let groups = [(0, 6, 12), (1, 7, 13), (2, 8, 14), (3, 9, 15), (4, 10, 5)];
    for (a, b, c) in groups {
        let value =
            (u32::from(result[a]) << 16) | (u32::from(result[b]) << 8) | u32::from(result[c]);
        to64(&mut output, value, 4);
    }
    to64(&mut output, u32::from(result[11]), 2);
    output
}

fn to64(output: &mut Vec<u8>, mut value: u32, count: usize) {
    for _ in 0..count {
        output.push(ITOA64[(value & 0x3f) as usize]);
        value >>= 6;
    }
}

fn bf_atoi64(c: u8) -> Option<u8> {
    BF_ITOA64.iter().position(|&x| x == c).map(|p| p as u8)
}

/// `BF_decode()` of the 22 salt characters.
fn bf_decode(source: &[u8]) -> Option<[u8; 16]> {
    let mut out = [0u8; 16];
    let mut chars = source.iter().copied();
    let mut next = || chars.next().and_then(bf_atoi64);
    let mut position = 0;
    loop {
        let c1 = next()?;
        let c2 = next()?;
        out[position] = (c1 << 2) | ((c2 & 0x30) >> 4);
        position += 1;
        if position >= 16 {
            break;
        }
        let c3 = next()?;
        out[position] = ((c2 & 0x0f) << 4) | ((c3 & 0x3c) >> 2);
        position += 1;
        if position >= 16 {
            break;
        }
        let c4 = next()?;
        out[position] = ((c3 & 0x03) << 6) | c4;
        position += 1;
        if position >= 16 {
            break;
        }
    }
    Some(out)
}

/// `BF_encode()`.
pub(crate) fn bf_encode(source: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < source.len() {
        let c1 = source[i];
        i += 1;
        out.push(BF_ITOA64[(c1 >> 2) as usize]);
        let mut c = (c1 & 0x03) << 4;
        if i >= source.len() {
            out.push(BF_ITOA64[c as usize]);
            break;
        }
        let c2 = source[i];
        i += 1;
        c |= c2 >> 4;
        out.push(BF_ITOA64[c as usize]);
        c = (c2 & 0x0f) << 2;
        if i >= source.len() {
            out.push(BF_ITOA64[c as usize]);
            break;
        }
        let c3 = source[i];
        i += 1;
        c |= c3 >> 6;
        out.push(BF_ITOA64[c as usize]);
        out.push(BF_ITOA64[(c3 & 0x3f) as usize]);
    }
    out
}

/// The key words of `BF_set_key()`: the expanded key and the words XORed into the initial
/// P-array, which differ for the `$2a$` countermeasure.
fn bf_set_key(key: &[u8], flags: u8) -> ([u32; 18], [u32; 18]) {
    let bug = flags & 1 != 0;
    let safety: u32 = (u32::from(flags) & 2) << 15;
    let mut sign: u32 = 0;
    let mut diff: u32 = 0;
    let mut expanded = [0u32; 18];
    let mut initial = [0u32; 18];
    let mut position = 0;
    let byte = |position: usize| key.get(position).copied().unwrap_or(0);
    for i in 0..18 {
        let mut correct: u32 = 0;
        let mut buggy: u32 = 0;
        for j in 0..4 {
            let c = byte(position);
            correct = (correct << 8) | u32::from(c);
            buggy = (buggy << 8) | (c as i8 as i32 as u32);
            if j != 0 {
                sign |= buggy & 0x80;
            }
            if c == 0 {
                position = 0;
            } else {
                position += 1;
            }
        }
        diff |= correct ^ buggy;
        expanded[i] = if bug { buggy } else { correct };
        initial[i] = expanded[i];
    }
    diff |= diff >> 16;
    diff &= 0xffff;
    diff = diff.wrapping_add(0xffff);
    sign <<= 9;
    sign &= !diff & safety;
    initial[0] ^= sign;
    (expanded, initial)
}

fn words_to_bytes(words: &[u32]) -> Vec<u8> {
    words.iter().flat_map(|word| word.to_be_bytes()).collect()
}

/// `php_crypt_blowfish_rn()` (`BF_crypt()` with a minimum cost of 4).
fn blowfish_crypt(key: &[u8], setting: &[u8]) -> Option<Vec<u8>> {
    let at = |i: usize| setting.get(i).copied().unwrap_or(0);
    let flags = match at(2) {
        b'a' => 2,
        b'b' | b'y' => 4,
        b'x' => 1,
        _ => return None,
    };
    if at(0) != b'$'
        || at(1) != b'2'
        || at(3) != b'$'
        || !(b'0'..=b'3').contains(&at(4))
        || !at(5).is_ascii_digit()
        || (at(4) == b'3' && at(5) > b'1')
        || at(6) != b'$'
    {
        return None;
    }
    let cost = u32::from(at(4) - b'0') * 10 + u32::from(at(5) - b'0');
    if cost < 4 {
        return None;
    }
    let salt = bf_decode(setting.get(7..29)?)?;
    let mut key_bytes = key.to_vec();
    key_bytes.push(0);
    let (expanded, initial) = bf_set_key(&key_bytes, flags);
    let expanded_bytes = words_to_bytes(&expanded);
    let mut state = Blowfish::bc_init_state();
    state.salted_expand_key(&salt, &words_to_bytes(&initial));
    for _ in 0..(1u64 << cost) {
        state.bc_expand_key(&expanded_bytes);
        state.bc_expand_key(&salt);
    }
    let magic = b"OrpheanBeholderScryDoubt";
    let mut output = [0u32; 6];
    for i in (0..6).step_by(2) {
        let mut lr = [
            u32::from_be_bytes(magic[i * 4..i * 4 + 4].try_into().ok()?),
            u32::from_be_bytes(magic[i * 4 + 4..i * 4 + 8].try_into().ok()?),
        ];
        for _ in 0..64 {
            lr = state.bc_encrypt(lr);
        }
        output[i] = lr[0];
        output[i + 1] = lr[1];
    }
    let mut result = setting[..28].to_vec();
    let last = bf_atoi64(setting[28])?;
    result.push(BF_ITOA64[(last & 0x30) as usize]);
    result.extend(bf_encode(&words_to_bytes(&output)[..23]));
    Some(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Vectors computed with PHP 8.3's `crypt()`.
    #[test]
    fn matches_php_crypt() {
        let cases: [(&[u8], &[u8], &[u8]); 8] = [
            (
                b"password",
                b"$1$saltsalt$",
                b"$1$saltsalt$qjXMvbEw8oaL.CzflDtaK/",
            ),
            (
                b"with\0null",
                b"$1$abcdefgh$",
                b"$1$abcdefgh$M9LfArncqvs87L3e.85E1.",
            ),
            (
                b"U*U",
                b"$2a$05$CCCCCCCCCCCCCCCCCCCCC.",
                b"$2a$05$CCCCCCCCCCCCCCCCCCCCC.E5YPO9kmyuRGyh0XouQYb4YMJKvyOeW",
            ),
            (
                b"\xff\xa334\xff\xff\xff\xa3345",
                b"$2a$05$/OK.fbVrR/bpIqNJ5ianF.",
                b"$2a$05$/OK.fbVrR/bpIqNJ5ianF.ZC1JEJ8Z4gPfpe1JOr/oyPXTWl9EFd.",
            ),
            (
                b"\xa3",
                b"$2x$05$/OK.fbVrR/bpIqNJ5ianF.",
                b"$2x$05$/OK.fbVrR/bpIqNJ5ianF.CE5elHaaO4EbggVDjb8P19RukzXSM3e",
            ),
            (
                b"\xa3",
                b"$2y$05$/OK.fbVrR/bpIqNJ5ianF.",
                b"$2y$05$/OK.fbVrR/bpIqNJ5ianF.Sa7shbm4.OzKpvFnX1pQLmQW96oUlCq",
            ),
            (
                b"\xff\xff\xa3",
                b"$2a$05$/OK.fbVrR/bpIqNJ5ianF.",
                b"$2a$05$/OK.fbVrR/bpIqNJ5ianF.nqd1wy.pTMdcvrRWxyiGL2eMz.2a85.",
            ),
            (
                b"\xff\xff\xa3",
                b"$2b$05$/OK.fbVrR/bpIqNJ5ianF.",
                b"$2b$05$/OK.fbVrR/bpIqNJ5ianF.CE5elHaaO4EbggVDjb8P19RukzXSM3e",
            ),
        ];
        for (password, salt, expected) in cases {
            assert_eq!(
                String::from_utf8_lossy(&php_crypt(password, salt).unwrap()),
                String::from_utf8_lossy(expected),
                "crypt({password:?}, {:?})",
                String::from_utf8_lossy(salt)
            );
        }
    }
}
