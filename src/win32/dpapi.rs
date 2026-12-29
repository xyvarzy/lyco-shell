//! Windows DPAPI (`CryptProtectData` / `CryptUnprotectData`) helper for protecting
//! locally stored secrets (such as `gemini_api_key`) with a `"dpapi:<base64>"` prefix.
//!
//! Uses `CRYPTPROTECT_UI_FORBIDDEN` with null optional entropy so `lyco-settings`
//! (standard user) and `lyco-shell.exe` (`uiAccess="true"`) running under the same
//! Windows user SID interoperate seamlessly. `CryptUnprotectData` also transparently
//! decrypts blobs protected with `CRYPTPROTECT_LOCAL_MACHINE`.

use std::ffi::c_void;
use std::ptr;

pub const DPAPI_PREFIX: &str = "dpapi:";

const CRYPTPROTECT_UI_FORBIDDEN: u32 = 0x1;
const CRYPTPROTECT_LOCAL_MACHINE: u32 = 0x4;

#[repr(C)]
struct CryptIntegerBlob {
    cb_data: u32,
    pb_data: *mut u8,
}

#[link(name = "crypt32")]
unsafe extern "system" {
    fn CryptProtectData(
        p_data_in: *const CryptIntegerBlob,
        sz_data_descr: *const u16,
        p_optional_entropy: *const CryptIntegerBlob,
        pv_reserved: *mut c_void,
        p_prompt_struct: *const c_void,
        dw_flags: u32,
        p_data_out: *mut CryptIntegerBlob,
    ) -> i32;

    fn CryptUnprotectData(
        p_data_in: *const CryptIntegerBlob,
        ppsz_data_descr: *mut *mut u16,
        p_optional_entropy: *const CryptIntegerBlob,
        pv_reserved: *mut c_void,
        p_prompt_struct: *const c_void,
        dw_flags: u32,
        p_data_out: *mut CryptIntegerBlob,
    ) -> i32;
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn LocalFree(hmem: *mut c_void) -> *mut c_void;
    fn GetLastError() -> u32;
}

/// Returns `true` when `value` (after trimming) starts with `"dpapi:"` (case-insensitive).
pub fn has_dpapi_prefix(value: &str) -> bool {
    strip_dpapi_prefix(value.trim()).is_some()
}

fn strip_dpapi_prefix(trimmed: &str) -> Option<&str> {
    if trimmed.len() >= DPAPI_PREFIX.len()
        && trimmed[..DPAPI_PREFIX.len()].eq_ignore_ascii_case(DPAPI_PREFIX)
    {
        Some(&trimmed[DPAPI_PREFIX.len()..])
    } else {
        None
    }
}

#[allow(dead_code)]
pub fn protect_string(plaintext: &str) -> Result<String, String> {
    let trimmed = plaintext.trim();
    if trimmed.is_empty() {
        return Ok(String::new());
    }
    let bytes = trimmed.as_bytes();
    let encrypted = crypt_protect_bytes(bytes, CRYPTPROTECT_UI_FORBIDDEN).or_else(|first_err| {
        crypt_protect_bytes(bytes, CRYPTPROTECT_UI_FORBIDDEN | CRYPTPROTECT_LOCAL_MACHINE)
            .map_err(|_| first_err)
    })?;
    Ok(format!("{DPAPI_PREFIX}{}", base64_encode(&encrypted)))
}

/// Resolves a stored secret string:
/// - If prefixed with `"dpapi:"`, decrypts via `CryptUnprotectData` and returns trimmed plaintext.
/// - Otherwise returns trimmed plaintext as-is.
/// - Never returns a value still prefixed with `"dpapi:"`.
pub fn unprotect_string(stored: &str) -> Result<String, String> {
    let trimmed = stored.trim();
    let Some(b64_payload) = strip_dpapi_prefix(trimmed) else {
        return Ok(trimmed.to_owned());
    };

    let decrypted = unprotect_b64_payload(b64_payload)?;
    let clean = decrypted.trim();
    if let Some(inner_b64) = strip_dpapi_prefix(clean) {
        let inner = unprotect_b64_payload(inner_b64)?;
        let inner_clean = inner.trim();
        if has_dpapi_prefix(inner_clean) {
            return Err("Failed to decrypt saved API key (DPAPI error: nested prefix)".to_owned());
        }
        return Ok(inner_clean.to_owned());
    }
    Ok(clean.to_owned())
}

fn unprotect_b64_payload(b64_payload: &str) -> Result<String, String> {
    let cipher_bytes = base64_decode(b64_payload)
        .map_err(|e| format!("Failed to decrypt saved API key (DPAPI base64 error: {e})"))?;
    if cipher_bytes.is_empty() {
        return Err("Failed to decrypt saved API key (DPAPI error: empty ciphertext)".to_owned());
    }
    let plain_bytes = crypt_unprotect_bytes(&cipher_bytes)?;
    String::from_utf8(plain_bytes)
        .map_err(|_| "Failed to decrypt saved API key (DPAPI error: invalid UTF-8)".to_owned())
}

fn crypt_protect_bytes(input: &[u8], flags: u32) -> Result<Vec<u8>, String> {
    let cb_data = u32::try_from(input.len())
        .map_err(|_| "DPAPI input exceeds u32::MAX bytes".to_owned())?;
    let blob_in = CryptIntegerBlob {
        cb_data,
        pb_data: input.as_ptr() as *mut u8,
    };
    let mut blob_out = CryptIntegerBlob {
        cb_data: 0,
        pb_data: ptr::null_mut(),
    };

    let ok = unsafe {
        CryptProtectData(
            &blob_in,
            ptr::null(),
            ptr::null(),
            ptr::null_mut(),
            ptr::null(),
            flags,
            &mut blob_out,
        )
    };
    if ok == 0 {
        let err = unsafe { GetLastError() };
        return Err(format!(
            "Failed to encrypt API key (DPAPI error 0x{err:08X})"
        ));
    }

    let result = if !blob_out.pb_data.is_null() && blob_out.cb_data > 0 {
        unsafe { std::slice::from_raw_parts(blob_out.pb_data, blob_out.cb_data as usize).to_vec() }
    } else {
        Vec::new()
    };
    if !blob_out.pb_data.is_null() {
        unsafe {
            LocalFree(blob_out.pb_data as *mut c_void);
        }
    }
    Ok(result)
}

fn crypt_unprotect_bytes(cipher: &[u8]) -> Result<Vec<u8>, String> {
    let cb_data = u32::try_from(cipher.len())
        .map_err(|_| "Failed to decrypt saved API key (DPAPI error: payload too large)".to_owned())?;
    let blob_in = CryptIntegerBlob {
        cb_data,
        pb_data: cipher.as_ptr() as *mut u8,
    };
    let mut blob_out = CryptIntegerBlob {
        cb_data: 0,
        pb_data: ptr::null_mut(),
    };

    let ok = unsafe {
        CryptUnprotectData(
            &blob_in,
            ptr::null_mut(),
            ptr::null(),
            ptr::null_mut(),
            ptr::null(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut blob_out,
        )
    };
    if ok == 0 {
        let err = unsafe { GetLastError() };
        return Err(format!(
            "Failed to decrypt saved API key (DPAPI error 0x{err:08X})"
        ));
    }

    let result = if !blob_out.pb_data.is_null() && blob_out.cb_data > 0 {
        unsafe { std::slice::from_raw_parts(blob_out.pb_data, blob_out.cb_data as usize).to_vec() }
    } else {
        Vec::new()
    };
    if !blob_out.pb_data.is_null() {
        unsafe {
            LocalFree(blob_out.pb_data as *mut c_void);
        }
    }
    Ok(result)
}

const B64_TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

fn base64_encode(input: &[u8]) -> String {
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(B64_TABLE[((triple >> 18) & 0x3F) as usize] as char);
        out.push(B64_TABLE[((triple >> 12) & 0x3F) as usize] as char);
        if chunk.len() > 1 {
            out.push(B64_TABLE[((triple >> 6) & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(B64_TABLE[(triple & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

fn base64_decode(input: &str) -> Result<Vec<u8>, &'static str> {
    let mut out = Vec::with_capacity((input.len() / 4) * 3);
    let mut buf: u32 = 0;
    let mut bits: u32 = 0;

    for b in input.bytes() {
        if b.is_ascii_whitespace() || b == b'=' {
            continue;
        }
        let val: u32 = match b {
            b'A'..=b'Z' => (b - b'A') as u32,
            b'a'..=b'z' => (b - b'a' + 26) as u32,
            b'0'..=b'9' => (b - b'0' + 52) as u32,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => return Err("invalid character"),
        };
        buf = (buf << 6) | val;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xFF) as u8);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dpapi_roundtrip_protects_and_unprotects_gemini_key() {
        let original = "AIzaSyTestKey1234567890_abcdef";
        let protected = protect_string(original).expect("CryptProtectData should succeed");
        assert!(protected.starts_with(DPAPI_PREFIX));
        assert_ne!(protected, original);

        let restored = unprotect_string(&protected).expect("CryptUnprotectData should succeed");
        assert_eq!(restored, original);
    }

    #[test]
    fn unprotect_passes_plaintext_through_trimmed() {
        assert_eq!(
            unprotect_string("  AIzaSyPlaintextKey  ").unwrap(),
            "AIzaSyPlaintextKey"
        );
    }

    #[test]
    fn unprotect_rejects_corrupted_dpapi_blob_without_returning_prefix() {
        let err = unprotect_string("dpapi:not-valid-dpapi-ciphertext").unwrap_err();
        assert!(err.contains("DPAPI"));
        assert!(!err.starts_with("dpapi:"));
    }
}
