//! `hash()` for the algorithms of `hash_algos()` that are cheap to provide.

use md5::Md5;
use sha1::Sha1;
use sha2::{Digest, Sha224, Sha256, Sha384, Sha512, Sha512_224, Sha512_256};
use sha3::{Sha3_224, Sha3_256, Sha3_384, Sha3_512};

/// `hash_algos()` of PHP 8.2.
pub const ALGORITHMS: [&str; 60] = [
    "md2",
    "md4",
    "md5",
    "sha1",
    "sha224",
    "sha256",
    "sha384",
    "sha512/224",
    "sha512/256",
    "sha512",
    "sha3-224",
    "sha3-256",
    "sha3-384",
    "sha3-512",
    "ripemd128",
    "ripemd160",
    "ripemd256",
    "ripemd320",
    "whirlpool",
    "tiger128,3",
    "tiger160,3",
    "tiger192,3",
    "tiger128,4",
    "tiger160,4",
    "tiger192,4",
    "snefru",
    "snefru256",
    "gost",
    "gost-crypto",
    "adler32",
    "crc32",
    "crc32b",
    "crc32c",
    "fnv132",
    "fnv1a32",
    "fnv164",
    "fnv1a64",
    "joaat",
    "murmur3a",
    "murmur3c",
    "murmur3f",
    "xxh32",
    "xxh64",
    "xxh3",
    "xxh128",
    "haval128,3",
    "haval160,3",
    "haval192,3",
    "haval224,3",
    "haval256,3",
    "haval128,4",
    "haval160,4",
    "haval192,4",
    "haval224,4",
    "haval256,4",
    "haval128,5",
    "haval160,5",
    "haval192,5",
    "haval224,5",
    "haval256,5",
];

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn digest<D: Digest>(data: &[u8]) -> String {
    hex(&D::digest(data))
}

/// The lowercase hex digest, `None` for a known algorithm this port does not implement.
pub fn hash(algorithm: &str, data: &[u8]) -> Option<String> {
    Some(match algorithm {
        "md5" => digest::<Md5>(data),
        "sha1" => digest::<Sha1>(data),
        "sha224" => digest::<Sha224>(data),
        "sha256" => digest::<Sha256>(data),
        "sha384" => digest::<Sha384>(data),
        "sha512/224" => digest::<Sha512_224>(data),
        "sha512/256" => digest::<Sha512_256>(data),
        "sha512" => digest::<Sha512>(data),
        "sha3-224" => digest::<Sha3_224>(data),
        "sha3-256" => digest::<Sha3_256>(data),
        "sha3-384" => digest::<Sha3_384>(data),
        "sha3-512" => digest::<Sha3_512>(data),
        "crc32b" => format!("{:08x}", crc32b(data)),
        "adler32" => {
            let (mut a, mut b) = (1u32, 0u32);
            for &byte in data {
                a = (a + u32::from(byte)) % 65521;
                b = (b + a) % 65521;
            }
            format!("{:08x}", (b << 16) | a)
        }
        "fnv132" | "fnv1a32" => {
            let mut h: u32 = 0x811c_9dc5;
            for &byte in data {
                if algorithm == "fnv132" {
                    h = h.wrapping_mul(0x0100_0193) ^ u32::from(byte);
                } else {
                    h = (h ^ u32::from(byte)).wrapping_mul(0x0100_0193);
                }
            }
            format!("{h:08x}")
        }
        "fnv164" | "fnv1a64" => {
            let mut h: u64 = 0xcbf2_9ce4_8422_2325;
            for &byte in data {
                if algorithm == "fnv164" {
                    h = h.wrapping_mul(0x0000_0100_0000_01b3) ^ u64::from(byte);
                } else {
                    h = (h ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3);
                }
            }
            format!("{h:016x}")
        }
        "joaat" => {
            let mut h: u32 = 0;
            for &byte in data {
                h = h.wrapping_add(u32::from(byte));
                h = h.wrapping_add(h << 10);
                h ^= h >> 6;
            }
            h = h.wrapping_add(h << 3);
            h ^= h >> 11;
            h = h.wrapping_add(h << 15);
            format!("{h:08x}")
        }
        _ => return None,
    })
}

fn crc32b(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &byte in data {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}
