//! Cryptographically secure random bytes through Windows CNG (`BCryptGenRandom`).

use windows::Win32::Security::Cryptography::{BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom};

use crate::error::{NetError, NetErrorKind};

/// Fills `buffer` with cryptographically secure random bytes.
pub(crate) fn fill_random(buffer: &mut [u8]) -> Result<(), NetError> {
    if buffer.is_empty() {
        return Ok(());
    }
    // SAFETY: `buffer` is a valid writable slice for its full length, the algorithm
    // handle is NULL as required for BCRYPT_USE_SYSTEM_PREFERRED_RNG, and the call
    // does not retain the pointer after returning.
    let status = unsafe { BCryptGenRandom(None, buffer, BCRYPT_USE_SYSTEM_PREFERRED_RNG) };
    if status.0 >= 0 {
        Ok(())
    } else {
        Err(NetError::new(
            NetErrorKind::Internal,
            format!(
                "BCryptGenRandom failed with NTSTATUS 0x{:08X}",
                status.0 as u32
            ),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::fill_random;

    #[test]
    fn fills_with_non_repeating_bytes() {
        let mut first = [0u8; 32];
        let mut second = [0u8; 32];
        fill_random(&mut first).expect("rng works");
        fill_random(&mut second).expect("rng works");
        assert_ne!(first, second);
        assert_ne!(first, [0u8; 32]);
    }
}
