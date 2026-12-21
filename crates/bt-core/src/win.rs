use std::any::Any;
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::Duration;

use bt_num::saturate;
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows::Win32::Media::MediaFoundation::{MF_VERSION, MFSTARTUP_LITE, MFShutdown, MFStartup};
use windows::Win32::System::Com::{
    COINIT_MULTITHREADED, CoIncrementMTAUsage, CoInitializeEx, CoTaskMemFree, CoUninitialize,
};
use windows::Win32::System::Threading::{
    AvRevertMmThreadCharacteristics, AvSetMmThreadCharacteristicsW, CreateEventW, GetCurrentThread,
    INFINITE, MEMORY_PRIORITY_INFORMATION, MEMORY_PRIORITY_LOW, OpenProcess, PROCESS_ACCESS_RIGHTS,
    PROCESS_SYNCHRONIZE, ResetEvent, SetEvent, SetThreadInformation, THREAD_INFORMATION_CLASS,
    THREAD_POWER_THROTTLING_CURRENT_VERSION, THREAD_POWER_THROTTLING_EXECUTION_SPEED,
    THREAD_POWER_THROTTLING_STATE, ThreadMemoryPriority, ThreadPowerThrottling,
    WaitForMultipleObjects, WaitForSingleObject,
};
use windows::Win32::UI::Shell::{KF_FLAG_DEFAULT, SHGetKnownFolderPath};
use windows::core::{GUID, HSTRING};

pub const FOREVER: u32 = INFINITE;

pub struct OwnedHandle(HANDLE);

// SAFETY: the handle is owned outright, and Windows handles can be used from any thread.
unsafe impl Send for OwnedHandle {}
// SAFETY: the only shared operations are waits and reads, which Windows allows from any thread.
unsafe impl Sync for OwnedHandle {}

impl OwnedHandle {
    #[must_use]
    pub fn new(handle: HANDLE) -> OwnedHandle {
        OwnedHandle(handle)
    }

    #[must_use]
    pub fn raw(&self) -> HANDLE {
        self.0
    }

    #[must_use]
    pub fn signaled(&self) -> bool {
        // SAFETY: `self.0` is an open handle owned by this struct.
        unsafe { WaitForSingleObject(self.0, 0) == WAIT_OBJECT_0 }
    }
}

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            // SAFETY: the handle is owned by this struct and closed only here.
            let _ = unsafe { CloseHandle(self.0) };
        }
    }
}

pub fn known_folder(id: &GUID) -> Option<PathBuf> {
    // SAFETY: SHGetKnownFolderPath takes the folder id by reference and returns a buffer we free below.
    let path = unsafe { SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None) }.ok()?;
    // SAFETY: `path` is the NUL-terminated buffer SHGetKnownFolderPath just returned.
    let text = unsafe { path.to_string() }.ok();
    // SAFETY: `path` came from SHGetKnownFolderPath and is freed exactly once.
    unsafe { CoTaskMemFree(Some(path.0.cast_const().cast())) };
    text.filter(|text| !text.is_empty()).map(PathBuf::from)
}

pub fn open_process(pid: u32) -> windows::core::Result<OwnedHandle> {
    open_process_with(pid, PROCESS_SYNCHRONIZE)
}

pub fn open_process_with(
    pid: u32,
    access: PROCESS_ACCESS_RIGHTS,
) -> windows::core::Result<OwnedHandle> {
    // SAFETY: OpenProcess takes the pid by value and returns an owned handle or an error.
    unsafe { OpenProcess(access, false, pid) }.map(OwnedHandle)
}

pub struct Event(OwnedHandle);

impl Event {
    pub fn auto() -> windows::core::Result<Event> {
        Self::create(false)
    }

    pub fn manual() -> windows::core::Result<Event> {
        Self::create(true)
    }

    fn create(manual: bool) -> windows::core::Result<Event> {
        // SAFETY: CreateEventW with no name or attributes returns an owned handle or an error.
        let handle = unsafe { CreateEventW(None, manual, false, None) }?;
        Ok(Event(OwnedHandle(handle)))
    }

    #[must_use]
    pub fn raw(&self) -> HANDLE {
        self.0.raw()
    }

    pub fn set(&self) {
        // SAFETY: the event handle is owned by this struct and open.
        let _ = unsafe { SetEvent(self.raw()) };
    }

    pub fn reset(&self) {
        // SAFETY: the event handle is owned by this struct and open.
        let _ = unsafe { ResetEvent(self.raw()) };
    }

    #[must_use]
    pub fn wait(&self, timeout: Duration) -> bool {
        matches!(wait_any(&[self.raw()], millis(timeout)), Woke::Signaled(0))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Woke {
    Signaled(usize),
    TimedOut,
    Failed,
}

#[must_use]
pub fn millis(timeout: Duration) -> u32 {
    saturate::<u32, _>(timeout.as_millis().min(u128::from(FOREVER - 1)))
}

#[must_use]
pub fn wait_any(handles: &[HANDLE], timeout_ms: u32) -> Woke {
    // SAFETY: the caller owns every handle in `handles` for the length of the wait.
    let result = unsafe { WaitForMultipleObjects(handles, false, timeout_ms) };
    if result == WAIT_TIMEOUT {
        return Woke::TimedOut;
    }
    let index = saturate::<usize, _>(result.0.wrapping_sub(WAIT_OBJECT_0.0));
    if index < handles.len() {
        Woke::Signaled(index)
    } else {
        Woke::Failed
    }
}

pub struct Apartment {
    owned: bool,
}

impl Apartment {
    pub fn mta() -> Apartment {
        static KEEP_ALIVE: OnceLock<()> = OnceLock::new();
        KEEP_ALIVE.get_or_init(|| {
            // SAFETY: CoIncrementMTAUsage takes no pointers, and the cookie is kept for the life of the process.
            let _ = unsafe { CoIncrementMTAUsage() };
        });
        // SAFETY: this guard calls CoUninitialize once on drop when the call succeeds.
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        Apartment { owned: hr.is_ok() }
    }
}

impl Drop for Apartment {
    fn drop(&mut self) {
        if self.owned {
            // SAFETY: this guard owns the CoInitializeEx call that succeeded on this thread.
            unsafe { CoUninitialize() };
        }
    }
}

pub struct MediaFoundation(());

impl MediaFoundation {
    pub fn start() -> windows::core::Result<MediaFoundation> {
        // SAFETY: this guard calls MFShutdown once on drop when the call succeeds.
        unsafe { MFStartup(MF_VERSION, MFSTARTUP_LITE) }?;
        Ok(MediaFoundation(()))
    }
}

impl Drop for MediaFoundation {
    fn drop(&mut self) {
        // SAFETY: this guard owns the MFStartup call that succeeded.
        let _ = unsafe { MFShutdown() };
    }
}

pub struct MmcssTask(HANDLE);

impl MmcssTask {
    pub fn join(task: &str) -> Option<MmcssTask> {
        let mut index = 0u32;
        // SAFETY: the task name HSTRING and `index` both live across the call.
        unsafe { AvSetMmThreadCharacteristicsW(&HSTRING::from(task), &raw mut index) }
            .ok()
            .map(MmcssTask)
    }
}

impl Drop for MmcssTask {
    fn drop(&mut self) {
        // SAFETY: `self.0` is the handle AvSetMmThreadCharacteristicsW returned on this thread.
        let _ = unsafe { AvRevertMmThreadCharacteristics(self.0) };
    }
}

fn set_thread_info<Info>(
    class: THREAD_INFORMATION_CLASS,
    value: &Info,
) -> windows::core::Result<()> {
    // SAFETY: `value` is a live Info and the size passed is size_of::<Info>(), which matches the class the caller picked.
    unsafe {
        SetThreadInformation(
            GetCurrentThread(),
            class,
            std::ptr::from_ref(value).cast(),
            saturate::<u32, _>(size_of::<Info>()),
        )
    }
}

pub fn thread_full_speed() {
    let state = THREAD_POWER_THROTTLING_STATE {
        Version: THREAD_POWER_THROTTLING_CURRENT_VERSION,
        ControlMask: THREAD_POWER_THROTTLING_EXECUTION_SPEED,
        StateMask: 0,
    };
    let _ = set_thread_info(ThreadPowerThrottling, &state);
}

pub fn thread_background() {
    let throttle = THREAD_POWER_THROTTLING_STATE {
        Version: THREAD_POWER_THROTTLING_CURRENT_VERSION,
        ControlMask: THREAD_POWER_THROTTLING_EXECUTION_SPEED,
        StateMask: THREAD_POWER_THROTTLING_EXECUTION_SPEED,
    };
    if let Err(error) = set_thread_info(ThreadPowerThrottling, &throttle) {
        tracing::debug!("thread power throttling: {error}");
    }
    let memory = MEMORY_PRIORITY_INFORMATION {
        MemoryPriority: MEMORY_PRIORITY_LOW,
    };
    if let Err(error) = set_thread_info(ThreadMemoryPriority, &memory) {
        tracing::debug!("thread memory priority: {error}");
    }
}

pub fn wide(text: impl AsRef<OsStr>) -> Vec<u16> {
    text.as_ref().encode_wide().chain(Some(0)).collect()
}

#[must_use]
pub fn until_nul(units: &[u16]) -> &[u16] {
    &units[..units
        .iter()
        .position(|&unit| unit == 0)
        .unwrap_or(units.len())]
}

pub fn guard_callback<Output>(
    name: &str,
    fallback: Output,
    body: impl FnOnce() -> Output,
) -> Output {
    match catch_unwind(AssertUnwindSafe(body)) {
        Ok(value) => value,
        Err(payload) => {
            tracing::error!("{name} panicked: {}", panic_text(payload.as_ref()));
            fallback
        }
    }
}

fn panic_text(payload: &(dyn Any + Send)) -> &str {
    payload
        .downcast_ref::<&str>()
        .copied()
        .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
        .unwrap_or("unknown panic")
}
