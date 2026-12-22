//! Folder fingerprints compatible with CurseForge (murmur2) and Wago/WowUp
//! Hub (MD5) — ported from `lib/core/fingerprint/`.
//!
//! Only files the game client actually loads are hashed (TOCs, `Bindings.xml`
//! and everything reachable through TOC entries and XML `Include`/`Script`
//! tags). This module holds the hash primitives; the folder-traversal scanner
//! is added with the fingerprint task (2.4).

/// 32-bit MurmurHash2 as used by CurseForge fingerprints (seed 1).
pub fn murmur2(data: &[u8], seed: u32) -> u32 {
    const M: u32 = 0x5bd1e995;
    let mut length = data.len();
    let mut h = seed ^ (length as u32);
    let mut i = 0usize;
    while length >= 4 {
        let mut k = (data[i] as u32)
            | ((data[i + 1] as u32) << 8)
            | ((data[i + 2] as u32) << 16)
            | ((data[i + 3] as u32) << 24);
        k = k.wrapping_mul(M);
        k ^= k >> 24;
        k = k.wrapping_mul(M);
        h = h.wrapping_mul(M);
        h ^= k;
        i += 4;
        length -= 4;
    }
    match length {
        3 => {
            h ^= (data[i + 2] as u32) << 16;
            h ^= (data[i + 1] as u32) << 8;
            h ^= data[i] as u32;
            h = h.wrapping_mul(M);
        }
        2 => {
            h ^= (data[i + 1] as u32) << 8;
            h ^= data[i] as u32;
            h = h.wrapping_mul(M);
        }
        1 => {
            h ^= data[i] as u32;
            h = h.wrapping_mul(M);
        }
        _ => {}
    }
    h ^= h >> 13;
    h = h.wrapping_mul(M);
    h ^= h >> 15;
    h
}

/// CurseForge file fingerprint: murmur2 over the file with whitespace bytes
/// (tab, LF, CR, space) removed.
pub fn curse_file_fingerprint(data: &[u8]) -> u32 {
    let filtered: Vec<u8> = data
        .iter()
        .copied()
        .filter(|b| !matches!(b, 9 | 10 | 13 | 32))
        .collect();
    murmur2(&filtered, 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn murmur2_reference_vectors() {
        // Cross-validated against an independent MurmurHash2 implementation.
        assert_eq!(murmur2(b"", 1), 0x5bd1_5e36);
        assert_eq!(murmur2(b"hello", 1), 0xa631_918e);
        assert_eq!(murmur2(b"abcde", 1), 0xcec8_5d7e);
        assert_eq!(
            murmur2(b"The quick brown fox jumps over the lazy dog", 1),
            0x1e10_49e7
        );
    }

    #[test]
    fn curse_file_fingerprint_ignores_whitespace() {
        assert_eq!(
            curse_file_fingerprint(b"a b\nc\td\re"),
            curse_file_fingerprint(b"abcde")
        );
        assert_eq!(curse_file_fingerprint(b"abcde"), 0xcec8_5d7e);
        assert_ne!(
            curse_file_fingerprint(b"abcde"),
            curse_file_fingerprint(b"abcdf")
        );
    }
}
