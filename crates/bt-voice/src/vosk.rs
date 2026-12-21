use crate::pack::Pack;
use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::sync::{Mutex, MutexGuard, PoisonError};

use bt_num::int_to_f32;

type ModelNew = unsafe extern "C" fn(*const c_char) -> *mut c_void;
type ModelFree = unsafe extern "C" fn(*mut c_void);
type RecognizerNewGrm = unsafe extern "C" fn(*mut c_void, f32, *const c_char) -> *mut c_void;
type SetWords = unsafe extern "C" fn(*mut c_void, c_int);
type AcceptShorts = unsafe extern "C" fn(*mut c_void, *const i16, c_int) -> c_int;
type Text = unsafe extern "C" fn(*mut c_void) -> *const c_char;
type RecognizerFree = unsafe extern "C" fn(*mut c_void);
type SetLogLevel = unsafe extern "C" fn(c_int);
type Shutdown = unsafe extern "C" fn();

struct Api {
    model_new: ModelNew,
    model_free: ModelFree,
    recognizer_new_grm: RecognizerNewGrm,
    set_words: SetWords,
    accept: AcceptShorts,
    result: Text,
    final_result: Text,
    recognizer_free: RecognizerFree,
    shutdown: Option<Shutdown>,
}

struct Models {
    live: usize,
    trimmed: bool,
}

impl Models {
    fn may_trim(&mut self) -> bool {
        let first = self.live == 1 && !self.trimmed;
        self.trimmed |= first;
        first
    }

    fn trim(&mut self, shutdown: Shutdown) -> Option<usize> {
        self.may_trim().then(|| platform::trim(shutdown))
    }
}

static MODELS: Mutex<Models> = Mutex::new(Models {
    live: 0,
    trimmed: false,
});

fn models() -> MutexGuard<'static, Models> {
    MODELS.lock().unwrap_or_else(PoisonError::into_inner)
}

const HELD_MIN: usize = 1 << 20;

fn vanished(before: &[(usize, usize)], after: &[(usize, usize)]) -> Vec<(usize, usize)> {
    before
        .iter()
        .copied()
        .filter(|(base, _)| after.binary_search_by_key(base, |range| range.0).is_err())
        .collect()
}

pub struct Model {
    api: Api,
    model: *mut c_void,
}

// SAFETY: the Vosk model is only read after loading, and vosk allows a model to move between threads.
unsafe impl Send for Model {}

pub struct Recognizer<'model> {
    model: &'model Model,
    raw: *mut c_void,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fed {
    Listening,
    Finished,
}

impl Model {
    pub fn load(pack: &Pack) -> Result<Model, String> {
        let api = platform::load(&pack.lib.join("libvosk.dll"))?;
        let path = CString::new(platform::narrow_path(&pack.model)?).map_err(|error| {
            tracing::debug!("speech model path: {error}");
            "The speech model folder has an odd name.".to_string()
        })?;
        models().live += 1;
        // SAFETY: `path` is a NUL-terminated string that outlives the call.
        let model = unsafe { (api.model_new)(path.as_ptr()) };
        if model.is_null() {
            models().live -= 1;
            return Err("The speech model didn't load. Try downloading it again.".into());
        }
        Ok(Model { api, model })
    }

    pub fn recognizer(&self, rate: u32, grammar: &str) -> Result<Recognizer<'_>, String> {
        let grammar = CString::new(grammar).map_err(|error| {
            tracing::debug!("speech grammar: {error}");
            "The speech grammar is broken.".to_string()
        })?;
        // SAFETY: `self.model` is a loaded model, and `grammar` is NUL-terminated and outlives the call.
        let raw = unsafe {
            (self.api.recognizer_new_grm)(self.model, int_to_f32(rate), grammar.as_ptr())
        };
        if raw.is_null() {
            return Err("Speech recognition didn't start.".into());
        }
        // SAFETY: `raw` was just checked to be a live recognizer.
        unsafe { (self.api.set_words)(raw, 1) };
        Ok(Recognizer { model: self, raw })
    }

    pub fn trim(&self) {
        let Some(shutdown) = self.api.shutdown else {
            tracing::warn!("the speech library has no blas_shutdown, so its math buffers stay");
            return;
        };
        let freed = models().trim(shutdown);
        if let Some(freed) = freed {
            tracing::info!("freed {} MiB of speech math buffers", freed >> 20);
        }
    }
}

impl Drop for Model {
    fn drop(&mut self) {
        // SAFETY: `self.model` is owned by this struct and freed only here.
        unsafe { (self.api.model_free)(self.model) };
        models().live -= 1;
    }
}

fn owned(text: *const c_char) -> String {
    if text.is_null() {
        return String::new();
    }
    // SAFETY: `text` is non-null and points at a NUL-terminated string vosk owns until the next call on the recognizer.
    unsafe { CStr::from_ptr(text) }
        .to_string_lossy()
        .into_owned()
}

impl Recognizer<'_> {
    pub fn feed(&mut self, samples: &[i16]) -> Result<Fed, String> {
        let len = c_int::try_from(samples.len()).map_err(|error| {
            tracing::debug!("{} samples: {error}", samples.len());
            "Too much audio at once.".to_string()
        })?;
        // SAFETY: `self.raw` is a live recognizer, and `samples` holds `len` values.
        match unsafe { (self.model.api.accept)(self.raw, samples.as_ptr(), len) } {
            0 => Ok(Fed::Listening),
            1 => Ok(Fed::Finished),
            _ => Err("Speech recognition stopped working.".into()),
        }
    }

    pub fn result(&mut self) -> String {
        // SAFETY: `self.raw` is a live recognizer.
        owned(unsafe { (self.model.api.result)(self.raw) })
    }

    pub fn final_result(&mut self) -> String {
        // SAFETY: `self.raw` is a live recognizer.
        owned(unsafe { (self.model.api.final_result)(self.raw) })
    }
}

impl Drop for Recognizer<'_> {
    fn drop(&mut self) {
        // SAFETY: `self.raw` is owned by this struct and freed only here, before the model it borrows.
        unsafe { (self.model.api.recognizer_free)(self.raw) };
    }
}

#[cfg(windows)]
mod platform {
    use std::ffi::c_void;
    use std::path::Path;

    use bt_num::saturate;
    use windows::Win32::Foundation::HMODULE;
    use windows::Win32::Storage::FileSystem::GetShortPathNameW;
    use windows::Win32::System::LibraryLoader::{
        GetProcAddress, LOAD_LIBRARY_SEARCH_DEFAULT_DIRS, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR,
        LoadLibraryExW,
    };
    use windows::Win32::System::Memory::{
        MEM_FREE, MEM_PRIVATE, MEM_RESERVE, MEMORY_BASIC_INFORMATION, PAGE_NOACCESS, VirtualAlloc,
        VirtualQuery,
    };
    use windows::core::{HSTRING, PCSTR};

    use super::Api;

    fn find<Proc: Copy>(module: HMODULE, name: &'static [u8]) -> Result<Proc, String> {
        // SAFETY: `module` is loaded, and `name` is a NUL-terminated static.
        let found = unsafe { GetProcAddress(module, PCSTR(name.as_ptr())) };
        match found {
            // SAFETY: every caller picks a `Proc` that is the extern fn type matching `name`'s C signature, which is pointer sized like `proc_ptr`.
            Some(proc_ptr) => Ok(unsafe { std::mem::transmute_copy(&proc_ptr) }),
            None => Err("The speech library is out of date. Try downloading it again.".into()),
        }
    }

    pub(super) fn load(dll: &Path) -> Result<Api, String> {
        let flags = LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_DEFAULT_DIRS;
        // SAFETY: the path HSTRING outlives the call, and the flags keep the search to the DLL's own folder and system folders.
        let module = unsafe { LoadLibraryExW(&HSTRING::from(dll.as_os_str()), None, flags) }
            .map_err(|error| format!("The speech library didn't load: {}", error.message()))?;
        let set_log_level: super::SetLogLevel = find(module, b"vosk_set_log_level\0")?;
        // SAFETY: `set_log_level` was just resolved from the loaded library and takes an int.
        unsafe { set_log_level(-1) };
        Ok(Api {
            model_new: find(module, b"vosk_model_new\0")?,
            model_free: find(module, b"vosk_model_free\0")?,
            recognizer_new_grm: find(module, b"vosk_recognizer_new_grm\0")?,
            set_words: find(module, b"vosk_recognizer_set_words\0")?,
            accept: find(module, b"vosk_recognizer_accept_waveform_s\0")?,
            result: find(module, b"vosk_recognizer_result\0")?,
            final_result: find(module, b"vosk_recognizer_final_result\0")?,
            recognizer_free: find(module, b"vosk_recognizer_free\0")?,
            shutdown: find(module, b"blas_shutdown\0").ok(),
        })
    }

    pub(super) fn trim(shutdown: super::Shutdown) -> usize {
        let before = allocations();
        // SAFETY: the only loaded model is borrowed on this thread and no model can load meanwhile, so no BLAS call is running.
        unsafe { shutdown() };
        let gone = super::vanished(&before, &allocations());
        for &(base, len) in &gone {
            let at = std::ptr::without_provenance::<c_void>(base);
            // SAFETY: the range was just released, so reserving it with no access takes nobody's memory.
            let held = unsafe { VirtualAlloc(Some(at), len, MEM_RESERVE, PAGE_NOACCESS) };
            if held.is_null() {
                tracing::warn!("couldn't hold the released range at {base:#x}");
            }
        }
        gone.iter().map(|range| range.1).sum()
    }

    fn allocations() -> Vec<(usize, usize)> {
        let mut found: Vec<(usize, usize)> = Vec::new();
        let mut at = 0usize;
        loop {
            let mut info = MEMORY_BASIC_INFORMATION::default();
            let size = std::mem::size_of::<MEMORY_BASIC_INFORMATION>();
            let query = std::ptr::without_provenance::<c_void>(at);
            // SAFETY: `info` is a writable buffer of exactly `size` bytes.
            if unsafe { VirtualQuery(Some(query), &raw mut info, size) } == 0 {
                break;
            }
            let base = info.AllocationBase.addr();
            if info.State != MEM_FREE && info.Type == MEM_PRIVATE {
                match found.last_mut() {
                    Some(last) if last.0 == base => last.1 += info.RegionSize,
                    _ => found.push((base, info.RegionSize)),
                }
            }
            match info.BaseAddress.addr().checked_add(info.RegionSize) {
                Some(next) if next > at => at = next,
                _ => break,
            }
        }
        found.retain(|range| range.1 >= super::HELD_MIN);
        found
    }

    pub(super) fn narrow_path(path: &Path) -> Result<String, String> {
        let text = path.to_string_lossy();
        if text.is_ascii() {
            return Ok(text.into_owned());
        }
        let wide = HSTRING::from(path.as_os_str());
        // SAFETY: `wide` is NUL-terminated, and passing no buffer only asks for the length.
        let needed = unsafe { GetShortPathNameW(&wide, None) };
        let mut buf = vec![0u16; saturate::<usize, _>(needed) + 1];
        // SAFETY: `wide` is NUL-terminated, and `buf` is sized to the length asked for above.
        let written = saturate::<usize, _>(unsafe { GetShortPathNameW(&wide, Some(&mut buf)) });
        let short = String::from_utf16_lossy(&buf[..written.min(buf.len())]);
        if written > 0 && short.is_ascii() {
            Ok(short)
        } else {
            Err(super::UNREADABLE_PATH.into())
        }
    }
}

#[cfg(not(windows))]
mod platform {
    use std::path::Path;

    use super::Api;

    pub fn load(_dll: &Path) -> Result<Api, String> {
        Err("Voice commands need Windows.".into())
    }

    pub fn trim(_shutdown: super::Shutdown) -> usize {
        0
    }

    pub fn narrow_path(path: &Path) -> Result<String, String> {
        let text = path.to_string_lossy();
        match text.is_ascii() {
            true => Ok(text.into_owned()),
            false => Err(super::UNREADABLE_PATH.into()),
        }
    }
}

const UNREADABLE_PATH: &str =
    "Speech recognition can't read its folder because the path has letters it doesn't support.";
