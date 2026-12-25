//! Blocking TLS stream over Windows SChannel (`secur32.dll`).
//!
//! # Security model
//!
//! SChannel credentials are acquired with `SCH_CRED_AUTO_CRED_VALIDATION`
//! (certificate chain, expiry and trust anchor validation against the Windows
//! certificate stores), `SCH_CRED_NO_DEFAULT_CREDS` (no implicit client
//! certificate lookup) and `SCH_USE_STRONG_CRYPTO` (modern ciphers/protocols).
//! `SCH_CRED_NO_SERVERNAME_CHECK` and `SCH_CRED_MANUAL_CRED_VALIDATION` are
//! never set: the server name is passed to `InitializeSecurityContextW` as the
//! target name, so Schannel validates it against the certificate subject/SAN.
//!
//! All `unsafe` FFI is confined to this module with `// SAFETY:` comments; the
//! public API is safe. Buffers handed to Schannel are contiguous owned `Vec`s
//! that stay alive (and un-moved) across each call.

use std::ffi::c_void;
use std::net::TcpStream;
use std::ptr;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{
    SEC_E_INCOMPLETE_MESSAGE, SEC_E_OK, SEC_I_CONTEXT_EXPIRED, SEC_I_CONTINUE_NEEDED,
    SEC_I_INCOMPLETE_CREDENTIALS, SEC_I_RENEGOTIATE,
};
use windows::Win32::Security::Authentication::Identity::{
    AcquireCredentialsHandleW, ApplyControlToken, DecryptMessage, DeleteSecurityContext,
    EncryptMessage, FreeContextBuffer, FreeCredentialsHandle, ISC_REQ_ALLOCATE_MEMORY,
    ISC_REQ_CONFIDENTIALITY, ISC_REQ_EXTENDED_ERROR, ISC_REQ_FLAGS, ISC_REQ_REPLAY_DETECT,
    ISC_REQ_SEQUENCE_DETECT, ISC_REQ_STREAM, InitializeSecurityContextW, QueryContextAttributesW,
    SCH_CRED_AUTO_CRED_VALIDATION, SCH_CRED_NO_DEFAULT_CREDS, SCH_USE_STRONG_CRYPTO, SCHANNEL_CRED,
    SCHANNEL_CRED_VERSION, SECBUFFER_DATA, SECBUFFER_EMPTY, SECBUFFER_EXTRA,
    SECBUFFER_STREAM_HEADER, SECBUFFER_STREAM_TRAILER, SECBUFFER_TOKEN, SECBUFFER_VERSION,
    SECPKG_ATTR_STREAM_SIZES, SECPKG_CRED_OUTBOUND, SecBuffer, SecBufferDesc,
    SecPkgContext_StreamSizes,
};
use windows::Win32::Security::Credentials::SecHandle;
use windows::core::{HRESULT, PCWSTR};

use crate::cancel::CancelToken;
use crate::error::{NetError, NetErrorKind};
use crate::transport::{check_interrupt, connect_tcp, deadline_from, read_tcp, write_all_tcp};

/// Provider name for TLS through SChannel with `SCHANNEL_CRED`.
const UNIFIED_PROVIDER: &str = "Microsoft Unified Security Protocol Provider";
const MAX_HANDSHAKE_BYTES: usize = 256 * 1024;
const MAX_CIPHERTEXT_BYTES: usize = 128 * 1024;
const SHUTDOWN_TIMEOUT: Duration = Duration::from_millis(250);

const REQUEST_FLAGS: ISC_REQ_FLAGS = ISC_REQ_FLAGS(
    ISC_REQ_ALLOCATE_MEMORY.0
        | ISC_REQ_CONFIDENTIALITY.0
        | ISC_REQ_EXTENDED_ERROR.0
        | ISC_REQ_REPLAY_DETECT.0
        | ISC_REQ_SEQUENCE_DETECT.0
        | ISC_REQ_STREAM.0,
);

fn wide_null(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

fn tls_error(status: HRESULT, context: &str) -> NetError {
    let raw = status.0 as u32;
    let name = match raw {
        0x8009_0302 => "SEC_E_UNSUPPORTED_FUNCTION",
        0x8009_0304 => "SEC_E_INTERNAL_ERROR",
        0x8009_0308 => "SEC_E_INVALID_TOKEN",
        0x8009_030F => "SEC_E_MESSAGE_ALTERED",
        0x8009_0318 => "SEC_E_INCOMPLETE_MESSAGE",
        0x8009_0322 => "SEC_E_WRONG_PRINCIPAL",
        0x8009_0325 => "SEC_E_UNTRUSTED_ROOT",
        0x8009_0326 => "SEC_E_ILLEGAL_MESSAGE",
        0x8009_0327 => "SEC_E_CERT_UNKNOWN",
        0x8009_0328 => "SEC_E_CERT_EXPIRED",
        0x8009_0329 => "SEC_E_ENCRYPT_FAILURE",
        0x8009_0330 => "SEC_E_DECRYPT_FAILURE",
        0x8009_0331 => "SEC_E_ALGORITHM_MISMATCH",
        0x8009_0349 => "SEC_E_CERT_WRONG_USAGE",
        _ => "TLS error",
    };
    NetError::new(
        NetErrorKind::Tls,
        format!("{context}: {name} (0x{raw:08X})"),
    )
}

/// Owned SChannel credentials handle.
struct Credentials(SecHandle);

impl Drop for Credentials {
    fn drop(&mut self) {
        // SAFETY: self.0 is a live credentials handle returned by
        // AcquireCredentialsHandleW; it is freed exactly once here.
        let _ = unsafe { FreeCredentialsHandle(&self.0) };
    }
}

/// Owned SChannel security context handle.
struct Context(SecHandle);

impl Drop for Context {
    fn drop(&mut self) {
        // SAFETY: self.0 is a live security context created by
        // InitializeSecurityContextW; it is deleted exactly once here.
        let _ = unsafe { DeleteSecurityContext(&self.0) };
    }
}

fn acquire_credentials() -> Result<Credentials, NetError> {
    let package = wide_null(UNIFIED_PROVIDER);
    let mut handle = SecHandle::default();
    let mut auth_data = SCHANNEL_CRED {
        dwVersion: SCHANNEL_CRED_VERSION,
        dwFlags: SCH_CRED_AUTO_CRED_VALIDATION | SCH_CRED_NO_DEFAULT_CREDS | SCH_USE_STRONG_CRYPTO,
        ..Default::default()
    };
    let mut expiry: i64 = 0;
    // SAFETY: `package` is a NUL-terminated UTF-16 string that outlives the call;
    // `auth_data` is an initialized SCHANNEL_CRED that outlives the call; `handle`
    // and `expiry` are valid writable out-parameters. pvLogonID, pGetKeyFn and
    // pvGetKeyArgument are NULL, which SChannel permits for outbound credentials.
    let result = unsafe {
        AcquireCredentialsHandleW(
            PCWSTR::null(),
            PCWSTR::from_raw(package.as_ptr()),
            SECPKG_CRED_OUTBOUND,
            None,
            Some(ptr::addr_of_mut!(auth_data).cast::<c_void>()),
            None,
            None,
            &mut handle,
            Some(&mut expiry),
        )
    };
    result.map_err(|error| {
        let status = error.code();
        tls_error(status, "AcquireCredentialsHandleW failed")
    })?;
    Ok(Credentials(handle))
}

fn query_stream_sizes(context: &Context) -> Result<SecPkgContext_StreamSizes, NetError> {
    let mut sizes = SecPkgContext_StreamSizes::default();
    // SAFETY: `context.0` is a live security context; SECPKG_ATTR_STREAM_SIZES
    // writes a SecPkgContext_StreamSizes into the pointer we provide, which is
    // valid for writes for the duration of the call.
    let result = unsafe {
        QueryContextAttributesW(
            &context.0,
            SECPKG_ATTR_STREAM_SIZES,
            ptr::addr_of_mut!(sizes).cast::<c_void>(),
        )
    };
    result
        .map_err(|error| tls_error(error.code(), "QueryContextAttributesW(stream sizes) failed"))?;
    let total = (sizes.cbHeader as usize)
        .saturating_add(sizes.cbTrailer as usize)
        .saturating_add(sizes.cbMaximumMessage as usize);
    if sizes.cbMaximumMessage == 0 || total > MAX_CIPHERTEXT_BYTES {
        return Err(NetError::new(
            NetErrorKind::Tls,
            "SChannel reported invalid stream sizes",
        ));
    }
    Ok(sizes)
}

fn read_handshake_bytes(
    tcp: &mut TcpStream,
    pending: &mut Vec<u8>,
    deadline: Option<Instant>,
    cancel: &CancelToken,
) -> Result<(), NetError> {
    let mut chunk = [0u8; 4096];
    let count = read_tcp(tcp, &mut chunk, deadline, cancel)?;
    if count == 0 {
        return Err(NetError::new(
            NetErrorKind::Tls,
            "server closed the connection during the TLS handshake",
        ));
    }
    if pending.len() + count > MAX_HANDSHAKE_BYTES {
        return Err(NetError::new(
            NetErrorKind::Tls,
            "TLS handshake data exceeded 256 KiB",
        ));
    }
    pending.extend_from_slice(&chunk[..count]);
    Ok(())
}

/// Extracts a `SECBUFFER_EXTRA` range relative to `base` from SChannel-modified buffers.
fn find_buffer(buffer: &SecBuffer, base: usize, limit: usize, kind: u32) -> Option<(usize, usize)> {
    if buffer.BufferType != kind || buffer.cbBuffer == 0 {
        return None;
    }
    let offset = (buffer.pvBuffer as usize).checked_sub(base)?;
    let length = buffer.cbBuffer as usize;
    if offset.checked_add(length).is_none_or(|end| end > limit) {
        return None;
    }
    Some((offset, length))
}

/// Drives one `InitializeSecurityContextW` exchange until the handshake completes.
///
/// Used both for the initial handshake (`context` starts as `None`) and for
/// server-initiated renegotiation (`context` already holds the active context).
/// Returns any bytes that follow the final handshake token in the input buffer.
fn perform_handshake(
    tcp: &mut TcpStream,
    credentials: &Credentials,
    context: &mut Option<Context>,
    target: &[u16],
    mut pending: Vec<u8>,
    deadline: Option<Instant>,
    cancel: &CancelToken,
) -> Result<Vec<u8>, NetError> {
    loop {
        check_interrupt(deadline, cancel)?;

        let has_input = !pending.is_empty();
        let input_len = u32::try_from(pending.len())
            .map_err(|_| NetError::new(NetErrorKind::Tls, "TLS handshake input too large"))?;
        let mut input_buffers = [
            SecBuffer {
                cbBuffer: if has_input { input_len } else { 0 },
                BufferType: SECBUFFER_TOKEN,
                pvBuffer: if has_input {
                    pending.as_mut_ptr().cast::<c_void>()
                } else {
                    ptr::null_mut()
                },
            },
            SecBuffer {
                cbBuffer: 0,
                BufferType: SECBUFFER_EMPTY,
                pvBuffer: ptr::null_mut(),
            },
        ];
        let input_descriptor = SecBufferDesc {
            ulVersion: SECBUFFER_VERSION,
            cBuffers: input_buffers.len() as u32,
            pBuffers: input_buffers.as_mut_ptr(),
        };
        let mut output_buffer = SecBuffer {
            cbBuffer: 0,
            BufferType: SECBUFFER_TOKEN,
            pvBuffer: ptr::null_mut(),
        };
        let mut output_descriptor = SecBufferDesc {
            ulVersion: SECBUFFER_VERSION,
            cBuffers: 1,
            pBuffers: &mut output_buffer,
        };
        let mut attributes: u32 = 0;
        let mut expiry: i64 = 0;
        let mut fresh_context = SecHandle::default();

        let existing_ptr: Option<*const SecHandle> =
            context.as_ref().map(|held| ptr::addr_of!(held.0));
        let new_context_ptr: Option<*mut SecHandle> = if existing_ptr.is_none() {
            Some(&mut fresh_context)
        } else {
            None
        };
        let input_ptr: Option<*const SecBufferDesc> = if has_input {
            Some(&input_descriptor)
        } else {
            None
        };

        // SAFETY: the credentials handle is live; `target` is a NUL-terminated
        // UTF-16 string that outlives the call; input/output descriptors point to
        // stack-local SecBuffer/SecBufferDesc values that stay alive across the
        // call; `pending` is not reallocated while the call runs. The input
        // descriptor has the two buffers Schannel requires after the initial call
        // (SECBUFFER_TOKEN plus an empty SECBUFFER_EMPTY slot for extra data). When no context
        // exists yet, phNewContext points to `fresh_context` and phContext is NULL,
        // as SChannel requires; on later calls phContext points to the existing
        // handle and phNewContext is NULL. Output memory is allocated by SChannel
        // because ISC_REQ_ALLOCATE_MEMORY is set.
        let status = unsafe {
            InitializeSecurityContextW(
                Some(&credentials.0),
                existing_ptr,
                Some(target.as_ptr()),
                REQUEST_FLAGS,
                0,
                0,
                input_ptr,
                0,
                new_context_ptr,
                Some(&mut output_descriptor),
                &mut attributes,
                Some(&mut expiry),
            )
        };
        if existing_ptr.is_none() && (fresh_context.dwLower != 0 || fresh_context.dwUpper != 0) {
            *context = Some(Context(fresh_context));
        }

        let mut output_token: Vec<u8> = Vec::new();
        if !output_buffer.pvBuffer.is_null() {
            if output_buffer.cbBuffer > 0 {
                // SAFETY: SChannel allocated this output buffer with at least
                // output_buffer.cbBuffer initialized bytes (ISC_REQ_ALLOCATE_MEMORY).
                let bytes = unsafe {
                    std::slice::from_raw_parts(
                        output_buffer.pvBuffer.cast::<u8>(),
                        output_buffer.cbBuffer as usize,
                    )
                };
                output_token.extend_from_slice(bytes);
            }
            // SAFETY: the buffer was allocated by SChannel for this call and is
            // freed exactly once with FreeContextBuffer.
            let _ = unsafe { FreeContextBuffer(output_buffer.pvBuffer) };
        }

        // Schannel reports unprocessed input by turning one input buffer into
        // SECBUFFER_EXTRA with cbBuffer = number of excess bytes. The excess bytes
        // are the tail of the original input buffer (pvBuffer is not a copy and
        // must not be dereferenced).
        let extra = if has_input {
            match input_buffers
                .iter()
                .find(|buffer| buffer.BufferType == SECBUFFER_EXTRA && buffer.cbBuffer > 0)
            {
                Some(buffer) => {
                    let length = buffer.cbBuffer as usize;
                    if length > pending.len() {
                        return Err(NetError::new(
                            NetErrorKind::Tls,
                            "SChannel reported more extra bytes than were supplied",
                        ));
                    }
                    Some(pending[pending.len() - length..].to_vec())
                }
                None => None,
            }
        } else {
            None
        };

        let wrote_output = !output_token.is_empty();
        if wrote_output {
            write_all_tcp(tcp, &output_token, deadline, cancel)?;
        }

        if status == SEC_E_OK {
            return Ok(extra.unwrap_or_default());
        }
        if status == SEC_I_CONTINUE_NEEDED || status == SEC_I_INCOMPLETE_CREDENTIALS {
            match extra {
                Some(leftover) => {
                    // SChannel consumed part of the input and returned the rest.
                    pending = leftover;
                }
                None => {
                    if wrote_output || !has_input {
                        // Previous token fully consumed; next input starts a new flight.
                        pending.clear();
                    }
                    // When input was supplied, no output was produced and no extra
                    // was returned, SChannel needs more bytes to finish this token,
                    // so keep `pending` and append.
                    read_handshake_bytes(tcp, &mut pending, deadline, cancel)?;
                }
            }
            continue;
        }
        if status == SEC_E_INCOMPLETE_MESSAGE {
            // SChannel consumed nothing; append more bytes to the same buffer.
            read_handshake_bytes(tcp, &mut pending, deadline, cancel)?;
            continue;
        }
        return Err(tls_error(status, "TLS handshake failed"));
    }
}

/// A blocking TLS stream backed by Windows SChannel.
///
/// Reads and writes are bounded by the supplied deadline and cancellation token.
/// The stream is not internally synchronized; use it from one thread at a time.
pub struct TlsStream {
    tcp: TcpStream,
    context: Option<Context>,
    credentials: Credentials,
    target: Vec<u16>,
    sizes: SecPkgContext_StreamSizes,
    ciphertext: Vec<u8>,
    plaintext: Vec<u8>,
    plaintext_offset: usize,
    eof: bool,
    close_notify_sent: bool,
}

impl TlsStream {
    /// Connects to `host:port` with TCP and completes a TLS handshake.
    ///
    /// `timeout_ms == 0` means no deadline. The server certificate and host name
    /// are always validated by SChannel against the Windows trust store.
    ///
    /// # Errors
    ///
    /// Returns [`NetErrorKind::Tls`] when the handshake or certificate
    /// validation fails, plus DNS/connect/timeout/cancel errors from the socket layer.
    pub fn connect(
        host: &str,
        port: u16,
        timeout_ms: u64,
        cancel: &CancelToken,
    ) -> Result<Self, NetError> {
        let deadline = deadline_from(timeout_ms);
        let tcp = connect_tcp(host, port, deadline, cancel)?;
        Self::handshake(tcp, host, deadline, cancel)
    }

    /// Performs the TLS handshake over an already connected TCP stream.
    pub(crate) fn handshake(
        mut tcp: TcpStream,
        host: &str,
        deadline: Option<Instant>,
        cancel: &CancelToken,
    ) -> Result<Self, NetError> {
        if host.is_empty() {
            return Err(NetError::new(NetErrorKind::Tls, "TLS target host is empty"));
        }
        check_interrupt(deadline, cancel)?;
        let credentials = acquire_credentials()?;
        let target = wide_null(host);
        let mut context: Option<Context> = None;
        let leftover = perform_handshake(
            &mut tcp,
            &credentials,
            &mut context,
            &target,
            Vec::new(),
            deadline,
            cancel,
        )?;
        let Some(context) = context else {
            return Err(NetError::new(
                NetErrorKind::Tls,
                "SChannel did not create a security context",
            ));
        };
        let sizes = query_stream_sizes(&context)?;
        Ok(Self {
            tcp,
            context: Some(context),
            credentials,
            target,
            sizes,
            ciphertext: leftover,
            plaintext: Vec::new(),
            plaintext_offset: 0,
            eof: false,
            close_notify_sent: false,
        })
    }

    /// Reads decrypted plaintext, returning `Ok(0)` at end of stream.
    ///
    /// `deadline` is an absolute instant; `None` waits until data, close or cancellation.
    ///
    /// # Errors
    ///
    /// Returns timeout, cancellation, I/O or TLS errors.
    pub fn read(
        &mut self,
        buffer: &mut [u8],
        deadline: Option<Instant>,
        cancel: &CancelToken,
    ) -> Result<usize, NetError> {
        if buffer.is_empty() {
            return Ok(0);
        }
        loop {
            if self.plaintext_offset < self.plaintext.len() {
                let available = &self.plaintext[self.plaintext_offset..];
                let count = available.len().min(buffer.len());
                buffer[..count].copy_from_slice(&available[..count]);
                self.plaintext_offset += count;
                if self.plaintext_offset >= self.plaintext.len() {
                    self.plaintext.clear();
                    self.plaintext_offset = 0;
                }
                return Ok(count);
            }
            self.plaintext.clear();
            self.plaintext_offset = 0;
            if self.eof {
                return Ok(0);
            }
            if self.ciphertext.is_empty() && !self.fill_ciphertext(deadline, cancel)? {
                self.eof = true;
                continue;
            }
            self.decrypt_available(deadline, cancel)?;
            if !self.plaintext.is_empty() || self.eof || self.ciphertext.is_empty() {
                continue;
            }
            // Incomplete TLS record: read more ciphertext and retry decryption.
            if !self.fill_ciphertext(deadline, cancel)? {
                self.eof = true;
            }
        }
    }

    /// Encrypts and writes all of `data`, splitting it into SChannel-bounded TLS records.
    ///
    /// # Errors
    ///
    /// Returns timeout, cancellation, closed, I/O or TLS errors.
    pub fn write_all(
        &mut self,
        mut data: &[u8],
        deadline: Option<Instant>,
        cancel: &CancelToken,
    ) -> Result<(), NetError> {
        if self.close_notify_sent {
            return Err(NetError::new(NetErrorKind::Closed, "TLS stream is closed"));
        }
        let header = self.sizes.cbHeader as usize;
        let trailer = self.sizes.cbTrailer as usize;
        let max_message = self.sizes.cbMaximumMessage as usize;
        while !data.is_empty() {
            check_interrupt(deadline, cancel)?;
            let Some(context) = self.context.as_ref() else {
                return Err(NetError::new(NetErrorKind::Closed, "TLS stream is closed"));
            };
            let chunk_len = data.len().min(max_message);
            let mut record = vec![0u8; header + chunk_len + trailer];
            record[header..header + chunk_len].copy_from_slice(&data[..chunk_len]);
            let base = record.as_mut_ptr();
            // SAFETY: header + chunk_len + trailer == record.len(), so each
            // pointer offset stays inside the single owned allocation while
            // EncryptMessage runs.
            let data_ptr = unsafe { base.add(header) }.cast::<c_void>();
            // SAFETY: same allocation, offset header + chunk_len is within bounds
            // (trailer bytes follow it).
            let trailer_ptr = unsafe { base.add(header + chunk_len) }.cast::<c_void>();
            let mut buffers = [
                SecBuffer {
                    cbBuffer: header as u32,
                    BufferType: SECBUFFER_STREAM_HEADER,
                    pvBuffer: base.cast::<c_void>(),
                },
                SecBuffer {
                    cbBuffer: chunk_len as u32,
                    BufferType: SECBUFFER_DATA,
                    pvBuffer: data_ptr,
                },
                SecBuffer {
                    cbBuffer: trailer as u32,
                    BufferType: SECBUFFER_STREAM_TRAILER,
                    pvBuffer: trailer_ptr,
                },
            ];
            let descriptor = SecBufferDesc {
                ulVersion: SECBUFFER_VERSION,
                cBuffers: buffers.len() as u32,
                pBuffers: buffers.as_mut_ptr(),
            };
            // SAFETY: the context handle is live; the descriptor references three
            // contiguous in-bounds regions of `record` (header, payload, trailer)
            // and SChannel encrypts them in place and updates the cbBuffer lengths.
            let status = unsafe { EncryptMessage(&context.0, 0, &descriptor, 0) };
            if status.is_err() {
                return Err(tls_error(status, "EncryptMessage failed"));
            }
            let total = (buffers[0].cbBuffer as usize)
                .saturating_add(buffers[1].cbBuffer as usize)
                .saturating_add(buffers[2].cbBuffer as usize);
            if total > record.len() {
                return Err(NetError::new(
                    NetErrorKind::Tls,
                    "SChannel reported an oversized encrypted record",
                ));
            }
            write_all_tcp(&mut self.tcp, &record[..total], deadline, cancel)?;
            data = &data[chunk_len..];
        }
        Ok(())
    }

    /// Sends a best-effort TLS `close_notify` alert and marks the stream closed.
    ///
    /// Never blocks for more than [`SHUTDOWN_TIMEOUT`]; errors are ignored.
    pub fn shutdown(&mut self) {
        if self.close_notify_sent || self.context.is_none() {
            return;
        }
        self.close_notify_sent = true;
        let deadline = Instant::now().checked_add(SHUTDOWN_TIMEOUT);
        let cancel = CancelToken::new();
        let Some(context) = self.context.as_ref() else {
            return;
        };
        let mut shutdown_buffer = SecBuffer {
            cbBuffer: 0,
            BufferType: SECBUFFER_TOKEN,
            pvBuffer: ptr::null_mut(),
        };
        let shutdown_descriptor = SecBufferDesc {
            ulVersion: SECBUFFER_VERSION,
            cBuffers: 1,
            pBuffers: &mut shutdown_buffer,
        };
        // SAFETY: the context handle is live and the descriptor references one
        // local SECBUFFER_TOKEN buffer with a NULL pointer and zero length, which
        // is the documented ApplyControlToken input for SCHANNEL_SHUTDOWN.
        let applied = unsafe { ApplyControlToken(&context.0, &shutdown_descriptor) };
        if applied.is_err() {
            return;
        }
        let mut token_buffer = SecBuffer {
            cbBuffer: 0,
            BufferType: SECBUFFER_TOKEN,
            pvBuffer: ptr::null_mut(),
        };
        let mut token_descriptor = SecBufferDesc {
            ulVersion: SECBUFFER_VERSION,
            cBuffers: 1,
            pBuffers: &mut token_buffer,
        };
        let mut attributes: u32 = 0;
        let mut expiry: i64 = 0;
        // SAFETY: credentials and context handles are live; phContext holds the
        // existing context, phNewContext is NULL, pInput is NULL and the output
        // descriptor points to a stack-local SecBuffer. SChannel allocates the
        // close_notify token because ISC_REQ_ALLOCATE_MEMORY is among the flags.
        let status = unsafe {
            InitializeSecurityContextW(
                Some(&self.credentials.0),
                Some(&context.0),
                None,
                ISC_REQ_STREAM,
                0,
                0,
                None,
                0,
                None,
                Some(&mut token_descriptor),
                &mut attributes,
                Some(&mut expiry),
            )
        };
        if !token_buffer.pvBuffer.is_null() {
            if (status == SEC_E_OK || status == SEC_I_CONTINUE_NEEDED) && token_buffer.cbBuffer > 0
            {
                // SAFETY: SChannel allocated token_buffer.pvBuffer with at least
                // cbBuffer initialized bytes for this call.
                let bytes = unsafe {
                    std::slice::from_raw_parts(
                        token_buffer.pvBuffer.cast::<u8>(),
                        token_buffer.cbBuffer as usize,
                    )
                };
                let _ = write_all_tcp(&mut self.tcp, bytes, deadline, &cancel);
            }
            // SAFETY: buffer allocated by SChannel for this call; freed once.
            let _ = unsafe { FreeContextBuffer(token_buffer.pvBuffer) };
        }
    }

    fn fill_ciphertext(
        &mut self,
        deadline: Option<Instant>,
        cancel: &CancelToken,
    ) -> Result<bool, NetError> {
        let mut chunk = [0u8; 16 * 1024 + 2048];
        let count = read_tcp(&mut self.tcp, &mut chunk, deadline, cancel)?;
        if count == 0 {
            return Ok(false);
        }
        if self.ciphertext.len() + count > MAX_CIPHERTEXT_BYTES {
            return Err(NetError::new(
                NetErrorKind::Tls,
                "TLS record buffer exceeded 128 KiB",
            ));
        }
        self.ciphertext.extend_from_slice(&chunk[..count]);
        Ok(true)
    }

    fn decrypt_available(
        &mut self,
        deadline: Option<Instant>,
        cancel: &CancelToken,
    ) -> Result<(), NetError> {
        if self.ciphertext.is_empty() || self.eof {
            return Ok(());
        }
        let Some(context) = self.context.as_ref() else {
            return Err(NetError::new(NetErrorKind::Closed, "TLS stream is closed"));
        };
        let ciphertext_len = self.ciphertext.len();
        let Ok(buffer_len) = u32::try_from(ciphertext_len) else {
            return Err(NetError::new(
                NetErrorKind::Tls,
                "TLS record buffer is too large",
            ));
        };
        let mut buffers = [
            SecBuffer {
                cbBuffer: buffer_len,
                BufferType: SECBUFFER_DATA,
                pvBuffer: self.ciphertext.as_mut_ptr().cast::<c_void>(),
            },
            SecBuffer {
                cbBuffer: 0,
                BufferType: SECBUFFER_EMPTY,
                pvBuffer: ptr::null_mut(),
            },
            SecBuffer {
                cbBuffer: 0,
                BufferType: SECBUFFER_EMPTY,
                pvBuffer: ptr::null_mut(),
            },
            SecBuffer {
                cbBuffer: 0,
                BufferType: SECBUFFER_EMPTY,
                pvBuffer: ptr::null_mut(),
            },
        ];
        let descriptor = SecBufferDesc {
            ulVersion: SECBUFFER_VERSION,
            cBuffers: buffers.len() as u32,
            pBuffers: buffers.as_mut_ptr(),
        };
        // SAFETY: the context handle is live; the descriptor references the
        // single owned `ciphertext` allocation for its full length plus an empty
        // SECBUFFER_EMPTY slot, and SChannel decrypts in place without retaining
        // the pointer after returning.
        let status = unsafe { DecryptMessage(&context.0, &descriptor, 0, None) };

        let base = self.ciphertext.as_ptr() as usize;
        let mut data_range = None;
        let mut extra_range = None;
        for buffer in &buffers {
            if data_range.is_none() {
                data_range = find_buffer(buffer, base, ciphertext_len, SECBUFFER_DATA);
            }
            if extra_range.is_none() {
                extra_range = find_buffer(buffer, base, ciphertext_len, SECBUFFER_EXTRA);
            }
        }

        if status == SEC_E_OK {
            if let Some((offset, length)) = data_range {
                self.plaintext
                    .extend_from_slice(&self.ciphertext[offset..offset + length]);
            }
            match extra_range {
                Some((offset, length)) => {
                    let extra = self.ciphertext[offset..offset + length].to_vec();
                    self.ciphertext = extra;
                }
                None => self.ciphertext.clear(),
            }
            return Ok(());
        }
        if status == SEC_E_INCOMPLETE_MESSAGE {
            // Ciphertext stays intact; the caller reads more bytes and retries.
            return Ok(());
        }
        if status == SEC_I_CONTEXT_EXPIRED {
            self.eof = true;
            self.ciphertext.clear();
            return Ok(());
        }
        if status == SEC_I_RENEGOTIATE {
            let handshake_data = match extra_range {
                Some((offset, length)) => self.ciphertext[offset..offset + length].to_vec(),
                None => Vec::new(),
            };
            self.ciphertext.clear();
            let leftover = perform_handshake(
                &mut self.tcp,
                &self.credentials,
                &mut self.context,
                &self.target,
                handshake_data,
                deadline,
                cancel,
            )?;
            let Some(context) = self.context.as_ref() else {
                return Err(NetError::new(
                    NetErrorKind::Tls,
                    "SChannel lost the security context during renegotiation",
                ));
            };
            self.sizes = query_stream_sizes(context)?;
            self.ciphertext = leftover;
            return Ok(());
        }
        Err(tls_error(status, "DecryptMessage failed"))
    }
}

impl std::fmt::Debug for TlsStream {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("TlsStream")
            .field("eof", &self.eof)
            .field("close_notify_sent", &self.close_notify_sent)
            .field("ciphertext_buffered", &self.ciphertext.len())
            .field(
                "plaintext_buffered",
                &(self.plaintext.len() - self.plaintext_offset),
            )
            .finish_non_exhaustive()
    }
}

impl Drop for TlsStream {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[cfg(test)]
mod tests {
    use super::{tls_error, wide_null};
    use windows::Win32::Foundation::SEC_E_UNTRUSTED_ROOT;

    #[test]
    fn maps_known_schannel_errors() {
        let error = tls_error(SEC_E_UNTRUSTED_ROOT, "TLS handshake failed");
        assert_eq!(error.kind(), crate::NetErrorKind::Tls);
        assert!(
            error.message().contains("SEC_E_UNTRUSTED_ROOT"),
            "{}",
            error.message()
        );
        assert!(
            error.message().contains("0x80090325"),
            "{}",
            error.message()
        );
        let unknown = tls_error(windows::core::HRESULT(0x8009_9999u32 as i32), "boom");
        assert!(unknown.message().contains("0x80099999"));
        assert_eq!(wide_null("ab"), vec![0x61, 0x62, 0]);
    }

    #[test]
    #[ignore = "opt-in live network smoke: set OCHART_LIVE_SMOKE=1 and pass --ignored"]
    fn live_tls_rejects_certificate_hostname_mismatch() {
        if std::env::var("OCHART_LIVE_SMOKE").as_deref() != Ok("1") {
            eprintln!("skipped: set OCHART_LIVE_SMOKE=1");
            return;
        }
        let deadline = Some(std::time::Instant::now() + std::time::Duration::from_secs(15));
        let cancel = crate::CancelToken::new();
        let tcp =
            crate::transport::connect_tcp("data-stream.binance.vision", 443, deadline, &cancel)
                .expect("TCP connect to live host succeeds");
        let error = super::TlsStream::handshake(tcp, "wrong-host.invalid", deadline, &cancel)
            .expect_err("certificate hostname mismatch must be rejected");
        assert_eq!(error.kind(), crate::NetErrorKind::Tls, "{error}");
        assert!(
            error.message().contains("SEC_E_WRONG_PRINCIPAL"),
            "expected hostname validation failure, got: {error}"
        );
        println!("live smoke OK tls-hostname-mismatch rejected: {error}");
    }
}
