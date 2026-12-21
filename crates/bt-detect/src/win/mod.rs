mod foreground;
mod registry;

use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::ffi::c_void;
use std::io::Read;
use std::path::Path;

use bt_core::win::{OwnedHandle, guard_callback, open_process, open_process_with, until_nul, wide};
use bt_num::{saturate, truncate};
use windows::Wdk::System::SystemInformation::{NtQuerySystemInformation, SystemProcessInformation};
use windows::Win32::Foundation::STATUS_INFO_LENGTH_MISMATCH;
use windows::Win32::Foundation::{HMODULE, HWND, LPARAM, RECT};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
};
use windows::Win32::Storage::FileSystem::{
    GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW,
};
use windows::Win32::System::Performance::{
    PDH_CSTATUS_NO_INSTANCE, PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE, PDH_HCOUNTER, PDH_HQUERY,
    PDH_MORE_DATA, PDH_NO_DATA, PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData,
    PdhGetFormattedCounterArrayW, PdhOpenQueryW,
};
use windows::Win32::System::ProcessStatus::{
    EnumProcessModulesEx, GetModuleBaseNameW, LIST_MODULES_ALL,
};
use windows::Win32::System::Threading::{
    GetCurrentProcessId, GetCurrentThread, PROCESS_NAME_WIN32, PROCESS_QUERY_INFORMATION,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_VM_READ, QueryFullProcessImageNameW,
    SetThreadPriority, THREAD_MODE_BACKGROUND_BEGIN,
};
use windows::Win32::System::WindowsProgramming::SYSTEM_PROCESS_INFORMATION;
use windows::Win32::UI::Shell::{QUNS_RUNNING_D3D_FULL_SCREEN, SHQueryUserNotificationState};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GW_OWNER, GWL_EXSTYLE, GWL_STYLE, GetClassNameW, GetForegroundWindow, GetWindow,
    GetWindowLongPtrW, GetWindowRect, GetWindowThreadProcessId, IsWindowVisible, IsZoomed,
    WS_CAPTION, WS_EX_TOOLWINDOW, WS_THICKFRAME,
};
use windows::core::{BOOL, PCWSTR, PWSTR};

pub use foreground::ForegroundWatch;
pub(crate) use registry::RegistryHost;

use crate::system::{ProcessList, Rect, System, Watch, Window, WindowList};

const GRAPHICS_MODULES: &[&str] = &[
    "d3d9.dll",
    "d3d10.dll",
    "d3d10_1.dll",
    "d3d11.dll",
    "d3d12.dll",
    "vulkan-1.dll",
    "opengl32.dll",
];
const MAX_PATH_UNITS: usize = 32 * 1024;
const MAX_MODULES: usize = 4096;
const PROCESS_BUFFER_SLACK: usize = 8 * 1024;

struct GpuQuery {
    query: PDH_HQUERY,
    counter: PDH_HCOUNTER,
    prefix: String,
}

impl Drop for GpuQuery {
    fn drop(&mut self) {
        // SAFETY: the query is owned by this struct and closed only here.
        unsafe {
            PdhCloseQuery(self.query);
        }
    }
}

pub struct WindowsSystem {
    own_pid: u32,
    process_buffer: Vec<u64>,
    path: Vec<u16>,
    modules: Vec<HMODULE>,
    module_name: Vec<u16>,
    gpu: HashMap<u32, GpuQuery>,
    gpu_items: Vec<u64>,
    enumerate: Enumerate,
}

// SAFETY: the raw list pointer is only set during an EnumWindows call on the owning thread and cleared after.
unsafe impl Send for WindowsSystem {}

struct Enumerate {
    list: *mut WindowList,
    class: Vec<u16>,
}

impl Default for WindowsSystem {
    fn default() -> WindowsSystem {
        WindowsSystem::new()
    }
}

impl WindowsSystem {
    #[must_use]
    pub fn new() -> WindowsSystem {
        WindowsSystem {
            // SAFETY: GetCurrentProcessId takes no arguments.
            own_pid: unsafe { GetCurrentProcessId() },
            process_buffer: Vec::new(),
            path: vec![0; MAX_PATH_UNITS],
            modules: vec![HMODULE::default(); MAX_MODULES],
            module_name: vec![0; 260],
            gpu: HashMap::new(),
            gpu_items: Vec::new(),
            enumerate: Enumerate {
                list: std::ptr::null_mut(),
                class: vec![0; 256],
            },
        }
    }

    fn open_gpu(pid: u32) -> Option<GpuQuery> {
        let mut query = PDH_HQUERY::default();
        // SAFETY: `query` is a writable local.
        if unsafe { PdhOpenQueryW(PCWSTR::null(), 0, &raw mut query) } != 0 {
            return None;
        }
        let path = wide(format!(
            r"\GPU Engine(pid_{pid}_*engtype_3D)\Utilization Percentage"
        ));
        let mut counter = PDH_HCOUNTER::default();
        // SAFETY: `path` is NUL-terminated, and `query` was opened above.
        let added =
            unsafe { PdhAddEnglishCounterW(query, PCWSTR(path.as_ptr()), 0, &raw mut counter) };
        let gpu = GpuQuery {
            query,
            counter,
            prefix: format!("pid_{pid}_"),
        };
        (added == 0).then_some(gpu)
    }
}

unsafe extern "system" fn enum_window(hwnd: HWND, lparam: LPARAM) -> BOOL {
    // SAFETY: `lparam` carries the Enumerate pointer `windows` exposed, which lives for the whole EnumWindows call.
    let state = unsafe {
        &mut *std::ptr::with_exposed_provenance_mut::<Enumerate>(lparam.0.cast_unsigned())
    };
    guard_callback("window list", BOOL(0), || {
        collect_window(hwnd, state);
        BOOL(1)
    })
}

fn collect_window(hwnd: HWND, state: &mut Enumerate) {
    // SAFETY: `state.list` points at the caller's list for the whole EnumWindows call.
    let list = unsafe { &mut *state.list };
    // SAFETY: `hwnd` came from EnumWindows, and every out-pointer is a writable local of the size passed.
    unsafe {
        if !IsWindowVisible(hwnd).as_bool() {
            return;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&raw mut pid));
        let mut cloaked = 0u32;
        let _ = DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            std::ptr::from_mut(&mut cloaked).cast(),
            saturate::<u32, _>(size_of::<u32>()),
        );
        let owner = GetWindow(hwnd, GW_OWNER).map_or(0, |owner| owner.0.addr().cast_signed());
        let ex_style = truncate::<u32, _>(GetWindowLongPtrW(hwnd, GWL_EXSTYLE));
        let style = truncate::<u32, _>(GetWindowLongPtrW(hwnd, GWL_STYLE));
        let mut rect = RECT::default();
        let _ = GetWindowRect(hwnd, &raw mut rect);
        let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: saturate::<u32, _>(size_of::<MONITORINFO>()),
            ..MONITORINFO::default()
        };
        let monitor_rect = if GetMonitorInfoW(monitor, &raw mut info).as_bool() {
            Rect::new(
                info.rcMonitor.left,
                info.rcMonitor.top,
                info.rcMonitor.right,
                info.rcMonitor.bottom,
            )
        } else {
            Rect::default()
        };
        let mut window = Window::new(
            hwnd.0.addr().cast_signed(),
            pid,
            Rect::new(rect.left, rect.top, rect.right, rect.bottom),
            monitor_rect,
        );
        window.cloaked = cloaked != 0;
        window.owner = owner;
        window.style.tool = ex_style & WS_EX_TOOLWINDOW.0 != 0;
        window.style.maximized = IsZoomed(hwnd).as_bool();
        window.style.bordered =
            style & WS_CAPTION.0 == WS_CAPTION.0 || style & WS_THICKFRAME.0 != 0;
        let length = saturate::<usize, _>(GetClassNameW(hwnd, &mut state.class).max(0));
        list.push_utf16(window, &state.class[..length], &[]);
    }
}

impl System for WindowsSystem {
    fn own_pid(&self) -> u32 {
        self.own_pid
    }

    fn processes(&mut self, out: &mut ProcessList) {
        out.clear();
        let mut tries = 0;
        loop {
            let mut needed = 0u32;
            // SAFETY: the buffer length passed is the buffer's real size in bytes.
            let status = unsafe {
                NtQuerySystemInformation(
                    SystemProcessInformation,
                    self.process_buffer.as_mut_ptr().cast(),
                    saturate::<u32, _>(self.process_buffer.len() * size_of::<u64>()),
                    &raw mut needed,
                )
            };
            if status == STATUS_INFO_LENGTH_MISMATCH && tries < 4 {
                tries += 1;
                let words = saturate::<usize, _>(needed) / size_of::<u64>() + PROCESS_BUFFER_SLACK;
                self.process_buffer
                    .resize(words.max(self.process_buffer.len() * 2), 0);
                continue;
            }
            if status.is_err() {
                return;
            }
            break;
        }
        let base = self.process_buffer.as_ptr();
        let end = self.process_buffer.len() * size_of::<u64>();
        let mut offset = 0usize;
        while offset + size_of::<SYSTEM_PROCESS_INFORMATION>() <= end {
            // SAFETY: the loop keeps a whole SYSTEM_PROCESS_INFORMATION inside the filled, u64-aligned buffer.
            let entry = unsafe { &*base.byte_add(offset).cast::<SYSTEM_PROCESS_INFORMATION>() };
            let name: &[u16] = if entry.ImageName.Buffer.is_null() {
                &[]
            } else {
                // SAFETY: ImageName points at Length bytes of UTF-16 inside the same buffer.
                unsafe {
                    std::slice::from_raw_parts(
                        entry.ImageName.Buffer.0,
                        saturate::<usize, _>(entry.ImageName.Length) / 2,
                    )
                }
            };
            out.push_utf16(
                saturate::<u32, _>(entry.UniqueProcessId.0.addr()),
                saturate::<u32, _>(entry.Reserved2.addr()),
                name,
            );
            if entry.NextEntryOffset == 0 {
                break;
            }
            offset += saturate::<usize, _>(entry.NextEntryOffset);
        }
    }

    fn windows(&mut self, out: &mut WindowList) {
        out.clear();
        self.enumerate.list = out;
        let state = std::ptr::from_mut(&mut self.enumerate);
        // SAFETY: `state` stays valid until EnumWindows returns, and the callback is a plain extern fn.
        unsafe {
            let _ = EnumWindows(
                Some(enum_window),
                LPARAM(state.expose_provenance().cast_signed()),
            );
        }
        self.enumerate.list = std::ptr::null_mut();
    }

    fn foreground(&mut self) -> isize {
        // SAFETY: GetForegroundWindow takes no arguments.
        unsafe { GetForegroundWindow() }.0.addr().cast_signed()
    }

    fn d3d_fullscreen(&mut self) -> bool {
        // SAFETY: SHQueryUserNotificationState takes no arguments.
        unsafe { SHQueryUserNotificationState() }
            .is_ok_and(|state| state == QUNS_RUNNING_D3D_FULL_SCREEN)
    }

    fn exe_path(&mut self, pid: u32) -> Option<String> {
        let process = open_process_with(pid, PROCESS_QUERY_LIMITED_INFORMATION).ok()?;
        let mut length = saturate::<u32, _>(self.path.len());
        // SAFETY: `self.path` holds `length` u16s, and `process` is open.
        unsafe {
            QueryFullProcessImageNameW(
                process.raw(),
                PROCESS_NAME_WIN32,
                PWSTR(self.path.as_mut_ptr()),
                &raw mut length,
            )
        }
        .ok()?;
        Some(String::from_utf16_lossy(
            &self.path[..saturate::<usize, _>(length)],
        ))
    }

    fn graphics_api(&mut self, pid: u32) -> Option<bool> {
        let process = open_process_with(pid, PROCESS_QUERY_INFORMATION | PROCESS_VM_READ).ok()?;
        let mut needed = 0u32;
        // SAFETY: the size passed is the real byte size of `self.modules`, and `process` is open.
        unsafe {
            EnumProcessModulesEx(
                process.raw(),
                self.modules.as_mut_ptr(),
                saturate::<u32, _>(self.modules.len() * size_of::<HMODULE>()),
                &raw mut needed,
                LIST_MODULES_ALL,
            )
        }
        .ok()?;
        let count = (saturate::<usize, _>(needed) / size_of::<HMODULE>()).min(self.modules.len());
        for &module in &self.modules[..count] {
            // SAFETY: `module` came from EnumProcessModulesEx for this open process.
            let length = saturate::<usize, _>(unsafe {
                GetModuleBaseNameW(process.raw(), Some(module), &mut self.module_name)
            });
            let name = String::from_utf16_lossy(&self.module_name[..length]);
            if GRAPHICS_MODULES
                .iter()
                .any(|known| name.eq_ignore_ascii_case(known))
            {
                return Some(true);
            }
        }
        Some(false)
    }

    fn gpu_3d(&mut self, pid: u32) -> Option<f64> {
        let query = match self.gpu.entry(pid) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => {
                let query = WindowsSystem::open_gpu(pid)?;
                // SAFETY: the query is open and owned by `query`.
                unsafe { PdhCollectQueryData(query.query) };
                entry.insert(query);
                return None;
            }
        };
        // SAFETY: the query is open and owned by `query`.
        match unsafe { PdhCollectQueryData(query.query) } {
            0 => {}
            PDH_NO_DATA => return Some(0.0),
            _ => return None,
        }
        let mut size = 0u32;
        let mut count = 0u32;
        // SAFETY: passing no buffer only asks for the required size.
        let status = unsafe {
            PdhGetFormattedCounterArrayW(
                query.counter,
                PDH_FMT_DOUBLE,
                &raw mut size,
                &raw mut count,
                None,
            )
        };
        if status != PDH_MORE_DATA {
            return matches!(status, 0 | PDH_NO_DATA | PDH_CSTATUS_NO_INSTANCE).then_some(0.0);
        }
        self.gpu_items.clear();
        self.gpu_items
            .resize(saturate::<usize, _>(size).div_ceil(size_of::<u64>()), 0);
        let items = self
            .gpu_items
            .as_mut_ptr()
            .cast::<PDH_FMT_COUNTERVALUE_ITEM_W>();
        // SAFETY: `items` is u64-aligned, enough for the item type, and has room for the size PDH asked for.
        let status = unsafe {
            PdhGetFormattedCounterArrayW(
                query.counter,
                PDH_FMT_DOUBLE,
                &raw mut size,
                &raw mut count,
                Some(items),
            )
        };
        if status != 0 {
            return None;
        }
        let mut total = 0.0;
        for index in 0..saturate::<usize, _>(count) {
            // SAFETY: `index` is below the count PDH wrote into the aligned buffer.
            let entry = unsafe { &*items.add(index) };
            if entry.FmtValue.CStatus > 1 {
                continue;
            }
            // SAFETY: PDH points szName at a NUL-terminated string inside the same buffer.
            let name = unsafe { entry.szName.to_string() }.unwrap_or_default();
            if name.starts_with(&query.prefix) && name.to_ascii_lowercase().ends_with("engtype_3d")
            {
                // SAFETY: PDH_FMT_DOUBLE was requested, so the double member is the one written.
                total += unsafe { entry.FmtValue.Anonymous.doubleValue };
            }
        }
        Some(total)
    }

    fn release_gpu(&mut self, pid: u32) {
        self.gpu.remove(&pid);
    }

    fn product_name(&mut self, exe: &str) -> Option<String> {
        product_name(exe)
    }

    fn read_file(&mut self, path: &Path, limit: usize) -> Option<Vec<u8>> {
        let mut bytes = Vec::new();
        std::fs::File::open(path)
            .ok()?
            .take(saturate::<u64, _>(limit))
            .read_to_end(&mut bytes)
            .ok()?;
        Some(bytes)
    }

    fn watch(&mut self, pid: u32) -> Option<Box<dyn Watch>> {
        let handle = open_process(pid).ok()?;
        Some(Box::new(ExitWatch { handle }))
    }
}

pub(crate) struct ExitWatch {
    handle: OwnedHandle,
}

impl Watch for ExitWatch {
    fn exited(&self) -> bool {
        self.handle.signaled()
    }

    fn raw(&self) -> isize {
        self.handle.raw().0.addr().cast_signed()
    }
}

pub(crate) fn product_name(exe: &str) -> Option<String> {
    let path = wide(exe);
    // SAFETY: `path` is NUL-terminated.
    let size = unsafe { GetFileVersionInfoSizeW(PCWSTR(path.as_ptr()), None) };
    if size == 0 {
        return None;
    }
    let mut data = vec![0u8; saturate::<usize, _>(size)];
    // SAFETY: `data` holds `size` bytes, which is what GetFileVersionInfoSizeW asked for.
    unsafe { GetFileVersionInfoW(PCWSTR(path.as_ptr()), None, size, data.as_mut_ptr().cast()) }
        .ok()?;
    let mut languages = Vec::new();
    let mut pointer: *mut c_void = std::ptr::null_mut();
    let mut length = 0u32;
    let translation = wide(r"\VarFileInfo\Translation");
    // SAFETY: `data` holds the version block, and `translation` is NUL-terminated.
    if unsafe {
        VerQueryValueW(
            data.as_ptr().cast(),
            PCWSTR(translation.as_ptr()),
            &raw mut pointer,
            &raw mut length,
        )
    }
    .as_bool()
        && !pointer.is_null()
    {
        // SAFETY: VerQueryValueW pointed at `length` bytes inside `data`, which is still alive.
        let pairs = unsafe {
            std::slice::from_raw_parts(pointer.cast::<u16>(), saturate::<usize, _>(length) / 2)
        };
        for pair in pairs.as_chunks::<2>().0 {
            languages.push((pair[0], pair[1]));
        }
    }
    languages.extend([(0x0409, 0x04b0), (0x0409, 0x04e4), (0x0000, 0x04b0)]);
    for (language, codepage) in languages {
        let key = wide(format!(
            r"\StringFileInfo\{language:04x}{codepage:04x}\ProductName"
        ));
        let mut pointer: *mut c_void = std::ptr::null_mut();
        let mut length = 0u32;
        // SAFETY: `data` holds the version block, and `key` is NUL-terminated.
        let found = unsafe {
            VerQueryValueW(
                data.as_ptr().cast(),
                PCWSTR(key.as_ptr()),
                &raw mut pointer,
                &raw mut length,
            )
        };
        if found.as_bool() && !pointer.is_null() && length > 0 {
            // SAFETY: VerQueryValueW pointed at `length` u16s inside `data`, which is still alive.
            let units = unsafe {
                std::slice::from_raw_parts(pointer.cast::<u16>(), saturate::<usize, _>(length))
            };
            let name = String::from_utf16_lossy(until_nul(units))
                .trim()
                .to_string();
            if !name.is_empty() {
                return Some(name);
            }
        }
    }
    None
}

pub(crate) fn background_priority() {
    // SAFETY: this thread is our own worker, and the pseudo-handle needs no closing.
    unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN);
    }
}

pub(crate) fn warm_up_gpu_counters() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        if let Some(query) = WindowsSystem::open_gpu(0) {
            // SAFETY: the query is open and owned by `query`.
            unsafe { PdhCollectQueryData(query.query) };
        }
    });
}
