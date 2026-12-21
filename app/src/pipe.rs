use std::sync::Arc;
use std::time::{Duration, Instant};

use bt_num::saturate;
use windows::Win32::Foundation::{
    ERROR_FILE_NOT_FOUND, ERROR_IO_PENDING, ERROR_NO_DATA, ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED,
    GENERIC_READ, GENERIC_WRITE, HANDLE, HLOCAL, LocalFree, WIN32_ERROR,
};
use windows::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows::Win32::Security::{
    GetTokenInformation, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, TOKEN_INFORMATION_CLASS,
    TOKEN_QUERY, TOKEN_USER, TokenSessionId, TokenUser,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED, FILE_SHARE_NONE,
    OPEN_EXISTING, PIPE_ACCESS_DUPLEX, ReadFile, SECURITY_IDENTIFICATION, SECURITY_SQOS_PRESENT,
    WriteFile,
};
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS,
    PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT, WaitNamedPipeW,
};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows::core::{HSTRING, PWSTR};

const BUFFER: u32 = 64 * 1024;
const READ_CHUNK: usize = 16 * 1024;

fn is(error: &windows::core::Error, code: WIN32_ERROR) -> bool {
    error.code() == code.to_hresult()
}

pub use bt_core::win::{Event as Signal, OwnedHandle as Handle};

pub fn signal() -> Result<Signal, String> {
    Signal::manual().map_err(|err| err.message())
}

struct Overlapped {
    ov: Box<OVERLAPPED>,
    done: Signal,
}

// SAFETY: the OVERLAPPED is boxed, so it never moves, and only the thread that owns the pipe touches it.
unsafe impl Send for Overlapped {}

impl Overlapped {
    fn new() -> Result<Overlapped, String> {
        Ok(Overlapped {
            ov: Box::default(),
            done: signal()?,
        })
    }

    fn arm(&mut self) -> *mut OVERLAPPED {
        self.done.reset();
        *self.ov = OVERLAPPED {
            hEvent: self.done.raw(),
            ..Default::default()
        };
        &raw mut *self.ov
    }

    fn result(&self, pipe: &Handle, wait: bool) -> Result<u32, windows::core::Error> {
        let mut moved = 0u32;
        // SAFETY: `self.ov` is the boxed OVERLAPPED the pending operation was started with.
        unsafe { GetOverlappedResult(pipe.raw(), &raw const *self.ov, &raw mut moved, wait) }
            .map(|()| moved)
    }

    fn cancel(&self, pipe: &Handle) {
        // SAFETY: `self.ov` is the boxed OVERLAPPED the pending operation was started with.
        unsafe {
            let _ = CancelIoEx(pipe.raw(), Some(&raw const *self.ov));
        }
        let _ = self.result(pipe, true);
    }
}

pub struct SecurityDescriptor {
    descriptor: PSECURITY_DESCRIPTOR,
}

// SAFETY: the descriptor is immutable after creation and freed only on drop.
unsafe impl Send for SecurityDescriptor {}
// SAFETY: the descriptor is immutable after creation and freed only on drop.
unsafe impl Sync for SecurityDescriptor {}

impl Drop for SecurityDescriptor {
    fn drop(&mut self) {
        // SAFETY: the descriptor was allocated by ConvertStringSecurityDescriptorToSecurityDescriptorW and is freed once.
        unsafe {
            LocalFree(Some(HLOCAL(self.descriptor.0)));
        }
    }
}

impl SecurityDescriptor {
    pub fn current_user_only() -> Result<SecurityDescriptor, String> {
        let sid = current_user_sid()?;
        let sddl = HSTRING::from(format!("D:P(A;;GA;;;{sid})"));
        let mut descriptor = PSECURITY_DESCRIPTOR::default();
        // SAFETY: `sddl` and the `descriptor` out-pointer both live across the call.
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                &sddl,
                SDDL_REVISION_1,
                &raw mut descriptor,
                None,
            )
        }
        .map_err(|err| err.message())?;
        Ok(SecurityDescriptor { descriptor })
    }

    fn attributes(&self) -> SECURITY_ATTRIBUTES {
        SECURITY_ATTRIBUTES {
            nLength: saturate::<u32, _>(size_of::<SECURITY_ATTRIBUTES>()),
            lpSecurityDescriptor: self.descriptor.0,
            bInheritHandle: false.into(),
        }
    }
}

fn token_info(class: TOKEN_INFORMATION_CLASS) -> Result<Vec<u64>, String> {
    // SAFETY: the token handle is owned by `Handle`, and `buffer` is sized to what the first query asked for.
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &raw mut token)
            .map_err(|err| err.message())?;
        let token = Handle::new(token);
        let mut needed = 0u32;
        let _ = GetTokenInformation(token.raw(), class, None, 0, &raw mut needed);
        let mut buffer = vec![0u64; saturate::<usize, _>(needed).div_ceil(8).max(1)];
        GetTokenInformation(
            token.raw(),
            class,
            Some(buffer.as_mut_ptr().cast()),
            saturate::<u32, _>(buffer.len() * 8),
            &raw mut needed,
        )
        .map_err(|err| err.message())?;
        Ok(buffer)
    }
}

pub fn current_user_sid() -> Result<String, String> {
    let buffer = token_info(TokenUser)?;
    // SAFETY: `buffer` holds a TOKEN_USER written by GetTokenInformation, and `text` is freed once with LocalFree.
    unsafe {
        let user = &*buffer.as_ptr().cast::<TOKEN_USER>();
        let mut text = PWSTR::null();
        ConvertSidToStringSidW(user.User.Sid, &raw mut text).map_err(|err| err.message())?;
        let sid = text
            .to_string()
            .map_err(|err| format!("The account ID isn't valid text: {err}"));
        LocalFree(Some(HLOCAL(text.0.cast())));
        sid
    }
}

pub fn current_session_id() -> Result<u32, String> {
    let buffer = token_info(TokenSessionId)?;
    Ok(saturate::<u32, _>(buffer[0]))
}

pub struct Reader {
    pipe: Arc<Handle>,
    io: Overlapped,
    buffer: Vec<u8>,
    pending: bool,
}

pub enum Read<'buf> {
    Data(&'buf [u8]),
    Closed,
}

impl Reader {
    fn new(pipe: Arc<Handle>) -> Result<Reader, String> {
        Ok(Reader {
            pipe,
            io: Overlapped::new()?,
            buffer: vec![0; READ_CHUNK],
            pending: false,
        })
    }

    #[must_use]
    pub fn signal(&self) -> HANDLE {
        self.io.done.raw()
    }

    pub fn start(&mut self) -> bool {
        let ov = self.io.arm();
        // SAFETY: `self.buffer` and the boxed OVERLAPPED stay alive and unmoved until the read completes.
        match unsafe { ReadFile(self.pipe.raw(), Some(&mut self.buffer), None, Some(ov)) } {
            Ok(()) => {
                self.pending = true;
                true
            }
            Err(err) if is(&err, ERROR_IO_PENDING) => {
                self.pending = true;
                true
            }
            Err(_) => false,
        }
    }

    pub fn finish(&mut self) -> Read<'_> {
        self.pending = false;
        match self.io.result(&self.pipe, false) {
            Ok(0) => Read::Data(&[]),
            Ok(read_bytes) => Read::Data(&self.buffer[..saturate::<usize, _>(read_bytes)]),
            Err(_) => Read::Closed,
        }
    }

    pub fn wait(&mut self, timeout: Duration) -> Option<Read<'_>> {
        if !self.pending && !self.start() {
            return Some(Read::Closed);
        }
        if !self.io.done.wait(timeout) {
            return None;
        }
        Some(self.finish())
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        if self.pending {
            self.io.cancel(&self.pipe);
        }
    }
}

pub struct Writer {
    pipe: Arc<Handle>,
    io: Overlapped,
}

impl Writer {
    fn new(pipe: Arc<Handle>) -> Result<Writer, String> {
        Ok(Writer {
            pipe,
            io: Overlapped::new()?,
        })
    }

    pub fn write_all(&mut self, mut bytes: &[u8], timeout: Duration) -> Result<(), String> {
        let deadline = Instant::now() + timeout;
        while !bytes.is_empty() {
            let ov = self.io.arm();
            // SAFETY: `bytes` and the boxed OVERLAPPED stay alive and unmoved until the write completes.
            match unsafe { WriteFile(self.pipe.raw(), Some(bytes), None, Some(ov)) } {
                Ok(()) => {}
                Err(err) if is(&err, ERROR_IO_PENDING) => {}
                Err(err) => return Err(err.message()),
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if !self.io.done.wait(left) {
                self.io.cancel(&self.pipe);
                return Err("the other side stopped reading".into());
            }
            let written = self
                .io
                .result(&self.pipe, false)
                .map_err(|err| err.message())?;
            bytes = &bytes[saturate::<usize, _>(written).min(bytes.len())..];
        }
        Ok(())
    }
}

pub fn split(pipe: Handle) -> Result<(Reader, Writer), String> {
    let pipe = Arc::new(pipe);
    Ok((Reader::new(Arc::clone(&pipe))?, Writer::new(pipe)?))
}

pub struct Listener {
    pipe: Option<Handle>,
    io: Overlapped,
    listening: bool,
    connected: bool,
}

impl Listener {
    pub fn open(
        name: &str,
        first: bool,
        security: &SecurityDescriptor,
    ) -> Result<Listener, String> {
        let wide = HSTRING::from(name);
        let attributes = security.attributes();
        let mut mode = PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED;
        if first {
            mode |= FILE_FLAG_FIRST_PIPE_INSTANCE;
        }
        // SAFETY: `wide` is NUL-terminated and `attributes` points at a live descriptor.
        let handle = unsafe {
            CreateNamedPipeW(
                &wide,
                mode,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                PIPE_UNLIMITED_INSTANCES,
                BUFFER,
                BUFFER,
                0,
                Some(&raw const attributes),
            )
        };
        if handle.is_invalid() {
            return Err(windows::core::Error::from_thread().message());
        }
        Ok(Listener {
            pipe: Some(Handle::new(handle)),
            io: Overlapped::new()?,
            listening: false,
            connected: false,
        })
    }

    pub fn listen(&mut self) -> Result<(), String> {
        if self.listening {
            return Ok(());
        }
        let Some(pipe) = &self.pipe else {
            return Err("the pipe was already handed over".into());
        };
        let handle = pipe.raw();
        let ov = self.io.arm();
        // SAFETY: `handle` is a pipe we created, and the boxed OVERLAPPED outlives the connect.
        match unsafe { ConnectNamedPipe(handle, Some(ov)) } {
            Ok(()) => self.io.done.set(),
            Err(err) if is(&err, ERROR_IO_PENDING) => {}
            Err(err) if is(&err, ERROR_PIPE_CONNECTED) || is(&err, ERROR_NO_DATA) => {
                self.connected = true;
                self.io.done.set();
            }
            Err(err) => return Err(err.message()),
        }
        self.listening = true;
        Ok(())
    }

    #[must_use]
    pub fn signal(&self) -> HANDLE {
        self.io.done.raw()
    }

    #[must_use]
    pub fn accept(mut self) -> Option<Handle> {
        let pipe = self.pipe.take()?;
        if self.connected {
            return Some(pipe);
        }
        match self.io.result(&pipe, false) {
            Ok(_) => Some(pipe),
            Err(err) if is(&err, ERROR_PIPE_CONNECTED) => Some(pipe),
            Err(_) => None,
        }
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        if let Some(pipe) = &self.pipe
            && self.listening
            && !self.connected
        {
            self.io.cancel(pipe);
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum ConnectError {
    NotRunning,
    Failed(String),
}

impl std::fmt::Display for ConnectError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ConnectError::NotRunning => f.write_str(crate::text::NOT_ANSWERING),
            ConnectError::Failed(reason) => f.write_str(reason),
        }
    }
}

pub fn connect(name: &str, timeout: Duration) -> Result<Handle, ConnectError> {
    let wide = HSTRING::from(name);
    let deadline = Instant::now() + timeout;
    loop {
        // SAFETY: `wide` is a NUL-terminated pipe name that outlives the call.
        let opened = unsafe {
            CreateFileW(
                &wide,
                (GENERIC_READ | GENERIC_WRITE).0,
                FILE_SHARE_NONE,
                None,
                OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED | SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION,
                None,
            )
        };
        match opened {
            Ok(handle) => return Ok(Handle::new(handle)),
            Err(err) if is(&err, ERROR_FILE_NOT_FOUND) => return Err(ConnectError::NotRunning),
            Err(err) if is(&err, ERROR_PIPE_BUSY) => {
                let left = deadline.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    return Err(ConnectError::Failed(err.message()));
                }
                let ms = saturate::<u32, _>(left.as_millis().clamp(1, 5_000));
                // SAFETY: `wide` is a NUL-terminated pipe name that outlives the call.
                unsafe {
                    let _ = WaitNamedPipeW(&wide, ms);
                }
            }
            Err(err) => return Err(ConnectError::Failed(err.message())),
        }
    }
}
