//! Windows DPAPI secret protection (`CryptProtectData` / `CryptUnprotectData`).

use std::ffi::c_void;

use ochart_platform::PlatformError;
use windows::Win32::Foundation::{HLOCAL, LocalFree};
use windows::Win32::Security::Cryptography::{
    CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
};
use windows::core::PCWSTR;

/// Builds a DPAPI blob view over borrowed bytes.
fn input_blob(bytes: &[u8]) -> Result<CRYPT_INTEGER_BLOB, PlatformError> {
    let length = u32::try_from(bytes.len())
        .map_err(|_| PlatformError::invalid_argument("secret payload is too large"))?;
    Ok(CRYPT_INTEGER_BLOB {
        cbData: length,
        pbData: if bytes.is_empty() {
            std::ptr::null_mut()
        } else {
            bytes.as_ptr().cast_mut()
        },
    })
}

/// Copies a DPAPI output blob into a `Vec<u8>` and frees the system allocation.
fn copy_and_free(output: &CRYPT_INTEGER_BLOB) -> Vec<u8> {
    let mut bytes = Vec::new();
    if !output.pbData.is_null() {
        if output.cbData > 0 {
            // SAFETY: DPAPI returned a readable buffer of `cbData` bytes owned by the caller's
            // process; it stays valid until LocalFree below.
            bytes.extend_from_slice(unsafe {
                std::slice::from_raw_parts(output.pbData.cast_const(), output.cbData as usize)
            });
        }
        // SAFETY: LocalFree releases memory allocated by CryptProtectData/CryptUnprotectData.
        let _ = unsafe { LocalFree(Some(HLOCAL(output.pbData.cast::<c_void>()))) };
    }
    bytes
}

/// Encrypts `plaintext` with the current Windows user's DPAPI key.
///
/// The ciphertext is bound to the current user account and machine; no prompt is shown because
/// [`CRYPTPROTECT_UI_FORBIDDEN`] is always set.
///
/// # Errors
///
/// Returns an error when `plaintext` is empty, exceeds 4 GiB or DPAPI fails.
pub fn protect_secret(plaintext: &[u8]) -> Result<Vec<u8>, PlatformError> {
    if plaintext.is_empty() {
        return Err(PlatformError::invalid_argument(
            "secret plaintext must not be empty",
        ));
    }
    let input = input_blob(plaintext)?;
    let mut output = CRYPT_INTEGER_BLOB::default();
    // SAFETY: input points to plaintext for the duration of the call; optional entropy and prompt
    // are intentionally omitted; DPAPI fills `output` with a LocalAlloc-owned buffer that is
    // copied and freed in copy_and_free.
    unsafe {
        CryptProtectData(
            &input,
            PCWSTR::null(),
            None,
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut output,
        )
    }
    .map_err(|error| PlatformError::windows(&error))?;
    Ok(copy_and_free(&output))
}

/// Decrypts ciphertext produced by [`protect_secret`] for the current Windows user.
///
/// # Errors
///
/// Returns an error when the ciphertext is corrupt, from another user or machine, or exceeds
/// 4 GiB.
pub fn unprotect_secret(ciphertext: &[u8]) -> Result<Vec<u8>, PlatformError> {
    if ciphertext.is_empty() {
        return Err(PlatformError::invalid_argument(
            "ciphertext must not be empty",
        ));
    }
    let input = input_blob(ciphertext)?;
    let mut output = CRYPT_INTEGER_BLOB::default();
    // SAFETY: input points to ciphertext for the duration of the call; the optional description
    // and prompt pointers are omitted; DPAPI fills `output` with a LocalAlloc-owned buffer that
    // is copied and freed in copy_and_free.
    unsafe {
        CryptUnprotectData(
            &input,
            None,
            None,
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut output,
        )
    }
    .map_err(|error| PlatformError::windows(&error))?;
    Ok(copy_and_free(&output))
}
