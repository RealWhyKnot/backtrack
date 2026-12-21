use bt_num::saturate;
use windows::Win32::Security::Cryptography::{
    BCRYPT_HASH_HANDLE, BCRYPT_SHA256_ALG_HANDLE, BCryptCreateHash, BCryptDestroyHash,
    BCryptFinishHash, BCryptHashData,
};

use crate::check::Digest;

pub struct Sha256 {
    handle: BCRYPT_HASH_HANDLE,
    failed: bool,
}

impl Sha256 {
    #[must_use]
    pub fn new() -> Sha256 {
        let mut handle = BCRYPT_HASH_HANDLE::default();
        let status =
            // SAFETY: the SHA-256 pseudo-handle needs no opening, and `handle` is a writable local.
            unsafe { BCryptCreateHash(BCRYPT_SHA256_ALG_HANDLE, &raw mut handle, None, None, 0) };
        Sha256 {
            handle,
            failed: status.is_err(),
        }
    }

    #[must_use]
    pub fn boxed() -> Box<dyn Digest> {
        Box::new(Sha256::new())
    }
}

impl Default for Sha256 {
    fn default() -> Self {
        Sha256::new()
    }
}

impl Digest for Sha256 {
    fn update(&mut self, data: &[u8]) {
        if self.failed {
            return;
        }
        for chunk in data.chunks(saturate::<usize, _>(u32::MAX)) {
            // SAFETY: `self.handle` is a live hash, and `chunk` outlives the call.
            if unsafe { BCryptHashData(self.handle, chunk, 0) }.is_err() {
                self.failed = true;
                return;
            }
        }
    }

    fn finish_hex(&mut self) -> String {
        use std::fmt::Write as _;
        let mut out = [0u8; 32];
        // SAFETY: `self.handle` is a live hash, and `out` is 32 bytes, the SHA-256 size.
        if self.failed || unsafe { BCryptFinishHash(self.handle, &mut out, 0) }.is_err() {
            self.failed = true;
            return String::new();
        }
        self.failed = true;
        out.iter()
            .fold(String::with_capacity(out.len() * 2), |mut out, byte| {
                let _ = write!(out, "{byte:02x}");
                out
            })
    }
}

impl Drop for Sha256 {
    fn drop(&mut self) {
        if !self.handle.is_invalid() {
            // SAFETY: the hash is owned by this struct and destroyed only here.
            unsafe {
                let _ = BCryptDestroyHash(self.handle);
            }
        }
    }
}
