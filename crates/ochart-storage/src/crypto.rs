//! Pure-Rust cryptographic helpers owned by OChart storage.
//!
//! The crate deliberately does not pull in a hashing dependency: SHA-256 (FIPS 180-4) and
//! HMAC-SHA-256 (RFC 2104 / RFC 4231) are implemented here with the standard library only and are
//! verified against the published FIPS and RFC test vectors. The same primitives cover storage
//! checksums, journal integrity and (for `ochart-alerts`) webhook signing.
//!
//! Constant-time comparison is provided for checking MACs and checksums without data-dependent
//! early exits. Nothing in this module can panic on attacker-controlled input.

/// SHA-256 round constants: the first 32 bits of the fractional parts of the cube roots of the
/// first 64 primes.
const ROUND_CONSTANTS: [u32; 64] = [
    0x428a_2f98,
    0x7137_4491,
    0xb5c0_fbcf,
    0xe9b5_dba5,
    0x3956_c25b,
    0x59f1_11f1,
    0x923f_82a4,
    0xab1c_5ed5,
    0xd807_aa98,
    0x1283_5b01,
    0x2431_85be,
    0x550c_7dc3,
    0x72be_5d74,
    0x80de_b1fe,
    0x9bdc_06a7,
    0xc19b_f174,
    0xe49b_69c1,
    0xefbe_4786,
    0x0fc1_9dc6,
    0x240c_a1cc,
    0x2de9_2c6f,
    0x4a74_84aa,
    0x5cb0_a9dc,
    0x76f9_88da,
    0x983e_5152,
    0xa831_c66d,
    0xb003_27c8,
    0xbf59_7fc7,
    0xc6e0_0bf3,
    0xd5a7_9147,
    0x06ca_6351,
    0x1429_2967,
    0x27b7_0a85,
    0x2e1b_2138,
    0x4d2c_6dfc,
    0x5338_0d13,
    0x650a_7354,
    0x766a_0abb,
    0x81c2_c92e,
    0x9272_2c85,
    0xa2bf_e8a1,
    0xa81a_664b,
    0xc24b_8b70,
    0xc76c_51a3,
    0xd192_e819,
    0xd699_0624,
    0xf40e_3585,
    0x106a_a070,
    0x19a4_c116,
    0x1e37_6c08,
    0x2748_774c,
    0x34b0_bcb5,
    0x391c_0cb3,
    0x4ed8_aa4a,
    0x5b9c_ca4f,
    0x682e_6ff3,
    0x748f_82ee,
    0x78a5_636f,
    0x84c8_7814,
    0x8cc7_0208,
    0x90be_fffa,
    0xa450_6ceb,
    0xbef9_a3f7,
    0xc671_78f2,
];

/// Initial SHA-256 hash state: the first 32 bits of the fractional parts of the square roots of
/// the first eight primes.
const INITIAL_STATE: [u32; 8] = [
    0x6a09_e667,
    0xbb67_ae85,
    0x3c6e_f372,
    0xa54f_f53a,
    0x510e_527f,
    0x9b05_688c,
    0x1f83_d9ab,
    0x5be0_cd19,
];

const SHA256_BLOCK_BYTES: usize = 64;
const SHA256_DIGEST_BYTES: usize = 32;
const HMAC_BLOCK_BYTES: usize = 64;

/// Computes the SHA-256 digest of `data`.
///
/// # Examples
///
/// ```
/// use ochart_storage::crypto::{hex_encode, sha256};
///
/// let digest = sha256(b"abc");
/// assert_eq!(
///     hex_encode(&digest),
///     "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
/// );
/// ```
#[must_use]
pub fn sha256(data: &[u8]) -> [u8; 32] {
    let mut state = INITIAL_STATE;
    let (chunks, remainder) = data.as_chunks::<SHA256_BLOCK_BYTES>();
    for chunk in chunks {
        compress(&mut state, chunk);
    }

    let bit_length = (data.len() as u64).wrapping_mul(8);
    // Padding needs at most two blocks: the remainder, the 0x80 marker and the 64-bit length.
    let mut tail = [0u8; SHA256_BLOCK_BYTES * 2];
    for (slot, byte) in tail.iter_mut().zip(remainder.iter()) {
        *slot = *byte;
    }
    if let Some(marker) = tail.get_mut(remainder.len()) {
        *marker = 0x80;
    }
    let total_bytes = if remainder.len() + 1 + 8 <= SHA256_BLOCK_BYTES {
        SHA256_BLOCK_BYTES
    } else {
        SHA256_BLOCK_BYTES * 2
    };
    let length_offset = total_bytes - 8;
    if let Some(length_bytes) = tail.get_mut(length_offset..total_bytes) {
        length_bytes.copy_from_slice(&bit_length.to_be_bytes());
    }
    for block in tail[..total_bytes].as_chunks::<SHA256_BLOCK_BYTES>().0 {
        compress(&mut state, block);
    }

    let mut digest = [0u8; 32];
    for (slot, word) in digest.as_chunks_mut::<4>().0.iter_mut().zip(state.iter()) {
        *slot = word.to_be_bytes();
    }
    digest
}

/// Computes the lowercase hexadecimal SHA-256 digest of `data`.
///
/// # Examples
///
/// ```
/// use ochart_storage::crypto::sha256_hex;
///
/// assert_eq!(
///     sha256_hex(b""),
///     "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
/// );
/// ```
#[must_use]
pub fn sha256_hex(data: &[u8]) -> String {
    hex_encode(&sha256(data))
}

/// Computes the HMAC-SHA-256 authenticator of `message` under `key` (RFC 2104).
///
/// Keys longer than the 64-byte SHA-256 block size are hashed first, as the RFC requires.
///
/// # Examples
///
/// ```
/// use ochart_storage::crypto::{hex_encode, hmac_sha256};
///
/// let mac = hmac_sha256(b"key", b"The quick brown fox jumps over the lazy dog");
/// assert_eq!(
///     hex_encode(&mac),
///     "f7bc83f430538424b13298e6aa6fb143ef4d59a14946175997479dbc2d1a3cd8"
/// );
/// ```
#[must_use]
pub fn hmac_sha256(key: &[u8], message: &[u8]) -> [u8; 32] {
    let mut block_key = [0u8; HMAC_BLOCK_BYTES];
    if key.len() > HMAC_BLOCK_BYTES {
        let hashed = sha256(key);
        for (slot, byte) in block_key.iter_mut().zip(hashed.iter()) {
            *slot = *byte;
        }
    } else {
        for (slot, byte) in block_key.iter_mut().zip(key.iter()) {
            *slot = *byte;
        }
    }

    let mut inner_pad = [0x36u8; HMAC_BLOCK_BYTES];
    let mut outer_pad = [0x5cu8; HMAC_BLOCK_BYTES];
    for ((inner, outer), key_byte) in inner_pad
        .iter_mut()
        .zip(outer_pad.iter_mut())
        .zip(block_key.iter())
    {
        *inner ^= key_byte;
        *outer ^= key_byte;
    }

    let mut inner_input = Vec::with_capacity(HMAC_BLOCK_BYTES + message.len());
    inner_input.extend_from_slice(&inner_pad);
    inner_input.extend_from_slice(message);
    let inner_digest = sha256(&inner_input);

    let mut outer_input = [0u8; HMAC_BLOCK_BYTES + SHA256_DIGEST_BYTES];
    outer_input[..HMAC_BLOCK_BYTES].copy_from_slice(&outer_pad);
    outer_input[HMAC_BLOCK_BYTES..].copy_from_slice(&inner_digest);
    sha256(&outer_input)
}

/// Computes the lowercase hexadecimal HMAC-SHA-256 of `message` under `key`.
#[must_use]
pub fn hmac_sha256_hex(key: &[u8], message: &[u8]) -> String {
    hex_encode(&hmac_sha256(key, message))
}

/// Encodes `bytes` as lowercase hexadecimal (two characters per byte).
#[must_use]
pub fn hex_encode(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut encoded = String::with_capacity(bytes.len().saturating_mul(2));
    for byte in bytes {
        let high = usize::from(byte >> 4);
        let low = usize::from(byte & 0x0f);
        if let (Some(high_digit), Some(low_digit)) = (DIGITS.get(high), DIGITS.get(low)) {
            encoded.push(char::from(*high_digit));
            encoded.push(char::from(*low_digit));
        }
    }
    encoded
}

/// Compares two byte strings in constant time with respect to their contents.
///
/// The length check returns early because lengths of checksums, digests and hex strings are not
/// secret. Every byte is inspected when the lengths match.
///
/// # Examples
///
/// ```
/// use ochart_storage::crypto::constant_time_eq;
///
/// assert!(constant_time_eq(b"same", b"same"));
/// assert!(!constant_time_eq(b"same", b"diff"));
/// assert!(!constant_time_eq(b"short", b"longer"));
/// ```
#[must_use]
pub fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let mut difference = 0u8;
    for (left_byte, right_byte) in left.iter().zip(right.iter()) {
        difference |= left_byte ^ right_byte;
    }
    difference == 0
}

/// Applies the SHA-256 compression function to one 64-byte `block`.
fn compress(state: &mut [u32; 8], block: &[u8]) {
    let mut schedule = [0u32; 64];
    for (slot, bytes) in schedule.iter_mut().zip(block.as_chunks::<4>().0) {
        *slot = u32::from_be_bytes(*bytes);
    }
    for index in 16..64 {
        let w15 = schedule[index - 15];
        let w2 = schedule[index - 2];
        let sigma0 = w15.rotate_right(7) ^ w15.rotate_right(18) ^ (w15 >> 3);
        let sigma1 = w2.rotate_right(17) ^ w2.rotate_right(19) ^ (w2 >> 10);
        let value = schedule[index - 16]
            .wrapping_add(sigma0)
            .wrapping_add(schedule[index - 7])
            .wrapping_add(sigma1);
        schedule[index] = value;
    }

    let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = *state;
    for (constant, word) in ROUND_CONSTANTS.iter().zip(schedule.iter()) {
        let sigma1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
        let choose = (e & f) ^ ((!e) & g);
        let temp1 = h
            .wrapping_add(sigma1)
            .wrapping_add(choose)
            .wrapping_add(*constant)
            .wrapping_add(*word);
        let sigma0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
        let majority = (a & b) ^ (a & c) ^ (b & c);
        let temp2 = sigma0.wrapping_add(majority);

        h = g;
        g = f;
        f = e;
        e = d.wrapping_add(temp1);
        d = c;
        c = b;
        b = a;
        a = temp1.wrapping_add(temp2);
    }

    let working = [a, b, c, d, e, f, g, h];
    for (slot, value) in state.iter_mut().zip(working.iter()) {
        *slot = slot.wrapping_add(*value);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sha256_hex_of(data: &[u8]) -> String {
        hex_encode(&sha256(data))
    }

    #[test]
    fn sha256_matches_fips_180_4_vectors() {
        assert_eq!(
            sha256_hex_of(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex_of(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            sha256_hex_of(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
        assert_eq!(
            sha256_hex_of(&vec![b'a'; 1_000_000]),
            "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0"
        );
    }

    #[test]
    fn sha256_handles_padding_boundaries() {
        // Expected digests were produced independently with .NET SHA256 over the same inputs.
        let cases: [(usize, &str); 9] = [
            (
                55,
                "9f4390f8d30c2dd92ec9f095b65e2b9ae9b0a925a5258e241c9f1e910f734318",
            ),
            (
                56,
                "b35439a4ac6f0948b6d6f9e3c6af0f5f590ce20f1bde7090ef7970686ec6738a",
            ),
            (
                57,
                "f13b2d724659eb3bf47f2dd6af1accc87b81f09f59f2b75e5c0bed6589dfe8c6",
            ),
            (
                63,
                "7d3e74a05d7db15bce4ad9ec0658ea98e3f06eeecf16b4c6fff2da457ddc2f34",
            ),
            (
                64,
                "ffe054fe7ae0cb6dc65c3af9b61d5209f439851db43d0ba5997337df154668eb",
            ),
            (
                65,
                "635361c48bb9eab14198e76ea8ab7f1a41685d6ad62aa9146d301d4f17eb0ae0",
            ),
            (
                119,
                "31eba51c313a5c08226adf18d4a359cfdfd8d2e816b13f4af952f7ea6584dcfb",
            ),
            (
                120,
                "2f3d335432c70b580af0e8e1b3674a7c020d683aa5f73aaaedfdc55af904c21c",
            ),
            (
                128,
                "6836cf13bac400e9105071cd6af47084dfacad4e5e302c94bfed24e013afb73e",
            ),
        ];
        for (length, expected) in cases {
            assert_eq!(
                sha256_hex_of(&vec![b'a'; length]),
                expected,
                "length {length}"
            );
        }

        let sequence: Vec<u8> = (0..200u16).map(|value| (value % 251) as u8).collect();
        assert_eq!(
            sha256_hex_of(&sequence),
            "1901da1c9f699b48f6b2636e65cbf73abf99d0441ef67f5c540a42f7051dec6f"
        );
        assert_eq!(
            sha256_hex_of(&sequence[..3]),
            "ae4b3280e56e2faf83f414a6e3dabe9d5fbe18976544c05fed121accb85b53fc"
        );
    }

    #[test]
    fn hmac_sha256_matches_rfc_4231_vectors() {
        let dd = vec![0xdd; 50];
        let cd = vec![0xcd; 50];
        let cases: Vec<(Vec<u8>, &[u8], &str)> = vec![
            (
                vec![0x0b; 20],
                b"Hi There".as_slice(),
                "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7",
            ),
            (
                b"Jefe".to_vec(),
                b"what do ya want for nothing?".as_slice(),
                "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843",
            ),
            (
                vec![0xaa; 20],
                dd.as_slice(),
                "773ea91e36800e46854db8ebd09181a72959098b3ef8c122d9635514ced565fe",
            ),
            (
                (1u8..=25).collect(),
                cd.as_slice(),
                "82558a389a443c0ea4cc819899f2083a85f0faa3e578f8077a2e3ff46729665b",
            ),
            (
                vec![0x0c; 20],
                b"Test With Truncation".as_slice(),
                "a3b6167473100ee06e0c796c2955552bfa6f7c0a6a8aef8b93f860aab0cd20c5",
            ),
            (
                vec![0xaa; 131],
                b"Test Using Larger Than Block-Size Key - Hash Key First".as_slice(),
                "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54",
            ),
            (
                vec![0xaa; 131],
                b"This is a test using a larger than block-size key and a larger than block-size data. The key needs to be hashed before being used by the HMAC algorithm.".as_slice(),
                "9b09ffa71b942fcb27635fbcd5b0e944bfdc63644f0713938a7f51535c3a35e2",
            ),
        ];
        for (index, (key, message, expected)) in cases.iter().enumerate() {
            assert_eq!(
                hmac_sha256_hex(key, message),
                *expected,
                "RFC 4231 test case {}",
                index + 1
            );
        }
    }

    #[test]
    fn hmac_sha256_matches_additional_vectors() {
        // Expected values were produced independently with .NET HMACSHA256.
        assert_eq!(
            hmac_sha256_hex(b"", b""),
            "b613679a0814d9ec772f95d778c35fc5ff1697c493715653c6c712144292c5ad"
        );
        assert_eq!(
            hmac_sha256_hex(b"key", b"The quick brown fox jumps over the lazy dog"),
            "f7bc83f430538424b13298e6aa6fb143ef4d59a14946175997479dbc2d1a3cd8"
        );
        assert_eq!(
            hmac_sha256_hex(&[0u8; 64], b"block key"),
            "c07e079cf0c9c293464af62d35ea1d41d918ec7024a95646074a86bc79a8ed56"
        );
    }

    #[test]
    fn hex_encode_uses_lowercase_pairs() {
        assert_eq!(hex_encode(&[]), "");
        assert_eq!(hex_encode(&[0x00, 0x0f, 0x10, 0xa5, 0xff]), "000f10a5ff");
        assert_eq!(
            hex_encode(&[0, 1, 2, 3, 4, 5, 6, 7, 8, 9]),
            "00010203040506070809"
        );
        assert_eq!(sha256_hex(b"abc").len(), 64);
        assert_eq!(hmac_sha256_hex(b"k", b"m").len(), 64);
    }

    #[test]
    fn constant_time_eq_compares_contents_and_lengths() {
        assert!(constant_time_eq(b"", b""));
        assert!(constant_time_eq(b"identical", b"identical"));
        assert!(!constant_time_eq(b"identical", b"identicaL"));
        assert!(!constant_time_eq(b"identical", b"identica"));
        assert!(!constant_time_eq(b"short", b"longer"));
        let digest = sha256(b"payload");
        assert!(constant_time_eq(&digest, &sha256(b"payload")));
        assert!(!constant_time_eq(&digest, &sha256(b"payloae")));
    }
}
