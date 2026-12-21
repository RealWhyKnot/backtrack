use bt_num::saturate;
use serde::{Deserialize, Serialize};

pub const KEEP_EVENTS: usize = 64;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProcessStats {
    pub pid: u32,
    pub processes: u32,
    pub working_set: u64,
    pub private_working_set: u64,
    pub peak_working_set: u64,
    pub private_bytes: u64,
    pub page_faults: u64,
    pub cpu_ms: u64,
    pub threads: u32,
    pub handles: u32,
    pub read_bytes: u64,
    pub write_bytes: u64,
}

impl ProcessStats {
    pub fn add(&mut self, other: &ProcessStats) {
        self.processes += other.processes;
        self.working_set += other.working_set;
        self.private_working_set += other.private_working_set;
        self.peak_working_set += other.peak_working_set;
        self.private_bytes += other.private_bytes;
        self.page_faults += other.page_faults;
        self.cpu_ms += other.cpu_ms;
        self.threads += other.threads;
        self.handles += other.handles;
        self.read_bytes += other.read_bytes;
        self.write_bytes += other.write_bytes;
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Profile {
    pub efficiency: bool,
    pub memory_priority: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AdapterMemory {
    pub luid: String,
    pub name: String,
    pub integrated: bool,
    pub local_usage: u64,
    pub local_budget: u64,
    pub nonlocal_usage: u64,
    pub nonlocal_budget: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BufferPerf {
    pub store: String,
    pub seconds: f64,
    pub keep_seconds: f64,
    pub bytes_used: u64,
    pub bytes_reserved: u64,
    pub pushed_bytes: u64,
    pub packets: u64,
    pub dropped_for_space: u64,
    pub writes_pending: u64,
    pub keyframes_ms: Vec<u64>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct EncoderPerf {
    pub name: String,
    pub hardware: bool,
    pub codec: Option<String>,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub bitrate: u32,
    pub frames: u64,
    pub repeated: u64,
    pub dropped: u64,
    pub keyframe_interval_ms: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Linger {
    pub started_ms: u64,
    pub until_ms: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PerfEventKind {
    RecordingProfile,
    IdleProfile,
    Trim,
    SessionStart,
    SessionStop,
    BufferOpen,
    BufferRelease,
    LingerStart,
    Paused,
    Resumed,
    Saved,
    SaveFailed,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PerfEvent {
    pub at_ms: u64,
    pub kind: PerfEventKind,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub detail: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<u64>,
}

impl PerfEvent {
    #[must_use]
    pub fn new(at_ms: u64, kind: PerfEventKind) -> PerfEvent {
        PerfEvent {
            at_ms,
            kind,
            detail: String::new(),
            before: None,
            after: None,
        }
    }

    #[must_use]
    pub fn detail(mut self, detail: impl Into<String>) -> PerfEvent {
        self.detail = detail.into();
        self
    }

    #[must_use]
    pub fn bytes(mut self, before: u64, after: u64) -> PerfEvent {
        self.before = Some(before);
        self.after = Some(after);
        self
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RecorderPerf {
    pub at_ms: u64,
    pub process: ProcessStats,
    pub profile: Option<Profile>,
    pub adapters: Vec<AdapterMemory>,
    pub buffer: Option<BufferPerf>,
    pub encoder: Option<EncoderPerf>,
    pub linger: Option<Linger>,
    pub events: Vec<PerfEvent>,
    pub trims: u64,
    pub profile_switches: u64,
    pub sessions: u64,
}

#[must_use]
pub fn unix_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| saturate::<u64, _>(elapsed.as_millis()))
}

pub fn push_event(events: &mut std::collections::VecDeque<PerfEvent>, event: PerfEvent) {
    while events.len() >= KEEP_EVENTS {
        events.pop_front();
    }
    events.push_back(event);
}

#[cfg(windows)]
pub use win::{current, descendants, profile, working_set};

#[cfg(not(windows))]
pub fn current() -> ProcessStats {
    ProcessStats {
        pid: std::process::id(),
        processes: 1,
        ..ProcessStats::default()
    }
}

#[cfg(not(windows))]
pub fn descendants(_root: u32) -> ProcessStats {
    ProcessStats::default()
}

#[cfg(not(windows))]
pub fn profile() -> Option<Profile> {
    None
}

#[cfg(not(windows))]
pub fn working_set() -> u64 {
    0
}

#[cfg(windows)]
mod win {
    use std::collections::{HashMap, VecDeque};
    use std::ffi::c_void;

    use bt_num::saturate;
    use windows::Win32::Foundation::{CloseHandle, FILETIME, HANDLE};
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    };
    use windows::Win32::System::ProcessStatus::{
        GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
        PROCESS_MEMORY_COUNTERS_EX2,
    };
    use windows::Win32::System::Threading::{
        GetCurrentProcess, GetCurrentProcessId, GetProcessHandleCount, GetProcessInformation,
        GetProcessIoCounters, GetProcessTimes, IO_COUNTERS, MEMORY_PRIORITY,
        MEMORY_PRIORITY_INFORMATION, OpenProcess, PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        PROCESS_POWER_THROTTLING_EXECUTION_SPEED, PROCESS_POWER_THROTTLING_STATE,
        PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_VM_READ, ProcessMemoryPriority,
        ProcessPowerThrottling,
    };

    use super::{ProcessStats, Profile};

    struct Entry {
        parent: u32,
        threads: u32,
    }

    fn snapshot() -> HashMap<u32, Entry> {
        let mut out = HashMap::new();
        // SAFETY: CreateToolhelp32Snapshot takes no pointers and returns an owned handle or an error.
        let Ok(snap) = (unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }) else {
            return out;
        };
        let mut entry = PROCESSENTRY32W {
            dwSize: saturate::<u32, _>(size_of::<PROCESSENTRY32W>()),
            ..Default::default()
        };
        // SAFETY: `snap` is the open snapshot, and `entry` has dwSize set.
        let mut more = unsafe { Process32FirstW(snap, &raw mut entry) }.is_ok();
        while more {
            out.insert(
                entry.th32ProcessID,
                Entry {
                    parent: entry.th32ParentProcessID,
                    threads: entry.cntThreads,
                },
            );
            // SAFETY: `snap` is the open snapshot, and `entry` has dwSize set.
            more = unsafe { Process32NextW(snap, &raw mut entry) }.is_ok();
        }
        // SAFETY: `snap` is the snapshot opened above and is closed only here.
        let _ = unsafe { CloseHandle(snap) };
        out
    }

    fn ms(time: FILETIME) -> u64 {
        ((u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime)) / 10_000
    }

    fn created(process: HANDLE) -> Option<u64> {
        let mut times = [FILETIME::default(); 4];
        // SAFETY: `process` is an open handle, and every out-pointer is a writable FILETIME.
        unsafe {
            GetProcessTimes(
                process,
                &raw mut times[0],
                &raw mut times[1],
                &raw mut times[2],
                &raw mut times[3],
            )
        }
        .ok()?;
        Some((u64::from(times[0].dwHighDateTime) << 32) | u64::from(times[0].dwLowDateTime))
    }

    fn read(process: HANDLE, pid: u32, threads: u32) -> ProcessStats {
        let mut stats = ProcessStats {
            pid,
            processes: 1,
            threads,
            ..ProcessStats::default()
        };
        let mut ex2 = PROCESS_MEMORY_COUNTERS_EX2 {
            cb: saturate::<u32, _>(size_of::<PROCESS_MEMORY_COUNTERS_EX2>()),
            ..Default::default()
        };
        // SAFETY: `ex2` is a PROCESS_MEMORY_COUNTERS_EX2 whose cb matches its size, which the API accepts in place of the base struct.
        let got_ex2 = unsafe {
            GetProcessMemoryInfo(
                process,
                std::ptr::from_mut(&mut ex2).cast::<PROCESS_MEMORY_COUNTERS>(),
                ex2.cb,
            )
        }
        .is_ok();
        if got_ex2 {
            stats.working_set = saturate::<u64, _>(ex2.WorkingSetSize);
            stats.private_working_set = saturate::<u64, _>(ex2.PrivateWorkingSetSize);
            stats.peak_working_set = saturate::<u64, _>(ex2.PeakWorkingSetSize);
            stats.private_bytes = saturate::<u64, _>(ex2.PrivateUsage);
            stats.page_faults = u64::from(ex2.PageFaultCount);
        } else {
            let mut ex = PROCESS_MEMORY_COUNTERS_EX {
                cb: saturate::<u32, _>(size_of::<PROCESS_MEMORY_COUNTERS_EX>()),
                ..Default::default()
            };
            // SAFETY: `ex` is a PROCESS_MEMORY_COUNTERS_EX whose cb matches its size, which the API accepts in place of the base struct.
            if unsafe {
                GetProcessMemoryInfo(
                    process,
                    std::ptr::from_mut(&mut ex).cast::<PROCESS_MEMORY_COUNTERS>(),
                    ex.cb,
                )
            }
            .is_ok()
            {
                stats.working_set = saturate::<u64, _>(ex.WorkingSetSize);
                stats.peak_working_set = saturate::<u64, _>(ex.PeakWorkingSetSize);
                stats.private_bytes = saturate::<u64, _>(ex.PrivateUsage);
                stats.page_faults = u64::from(ex.PageFaultCount);
            }
        }
        let mut times = [FILETIME::default(); 4];
        // SAFETY: `process` is an open handle, and every out-pointer is a writable FILETIME.
        if unsafe {
            GetProcessTimes(
                process,
                &raw mut times[0],
                &raw mut times[1],
                &raw mut times[2],
                &raw mut times[3],
            )
        }
        .is_ok()
        {
            stats.cpu_ms = ms(times[2]) + ms(times[3]);
        }
        let mut handles = 0u32;
        // SAFETY: `process` is an open handle, and `handles` is a writable local.
        if unsafe { GetProcessHandleCount(process, &raw mut handles) }.is_ok() {
            stats.handles = handles;
        }
        let mut io = IO_COUNTERS::default();
        // SAFETY: `process` is an open handle, and `io` is a writable local.
        if unsafe { GetProcessIoCounters(process, &raw mut io) }.is_ok() {
            stats.read_bytes = io.ReadTransferCount;
            stats.write_bytes = io.WriteTransferCount;
        }
        stats
    }

    #[must_use]
    pub fn current() -> ProcessStats {
        // SAFETY: GetCurrentProcessId takes no arguments.
        let pid = unsafe { GetCurrentProcessId() };
        let threads = snapshot().get(&pid).map_or(0, |entry| entry.threads);
        // SAFETY: GetCurrentProcess returns a pseudo-handle that never needs closing.
        read(unsafe { GetCurrentProcess() }, pid, threads)
    }

    #[must_use]
    pub fn working_set() -> u64 {
        let mut counters = PROCESS_MEMORY_COUNTERS {
            cb: saturate::<u32, _>(size_of::<PROCESS_MEMORY_COUNTERS>()),
            ..Default::default()
        };
        // SAFETY: `counters` is writable and its cb matches its size.
        match unsafe { GetProcessMemoryInfo(GetCurrentProcess(), &raw mut counters, counters.cb) } {
            Ok(()) => saturate::<u64, _>(counters.WorkingSetSize),
            Err(_) => 0,
        }
    }

    pub fn descendants(root: u32) -> ProcessStats {
        let mut total = ProcessStats::default();
        let table = snapshot();
        // SAFETY: GetCurrentProcessId takes no arguments.
        let Some(root_created) = (if root == unsafe { GetCurrentProcessId() } {
            // SAFETY: GetCurrentProcess returns a pseudo-handle that never needs closing.
            created(unsafe { GetCurrentProcess() })
        } else {
            None
        }) else {
            return total;
        };
        let mut children: HashMap<u32, Vec<u32>> = HashMap::new();
        for (pid, entry) in &table {
            if *pid != entry.parent {
                children.entry(entry.parent).or_default().push(*pid);
            }
        }
        let mut queue: VecDeque<(u32, u64)> = VecDeque::from([(root, root_created)]);
        let mut seen = 0usize;
        while let Some((parent, parent_created)) = queue.pop_front() {
            for &pid in children.get(&parent).map(Vec::as_slice).unwrap_or_default() {
                seen += 1;
                if seen > 256 {
                    return total;
                }
                // SAFETY: OpenProcess takes the pid by value and returns an owned handle or an error.
                let Ok(process) = (unsafe {
                    OpenProcess(
                        PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_VM_READ,
                        false,
                        pid,
                    )
                }) else {
                    continue;
                };
                let born = created(process);
                if born.is_some_and(|child_born| child_born >= parent_created) {
                    let threads = table.get(&pid).map_or(0, |entry| entry.threads);
                    total.add(&read(process, pid, threads));
                    queue.push_back((pid, born.unwrap_or(parent_created)));
                }
                // SAFETY: `process` was opened above and is closed only here.
                let _ = unsafe { CloseHandle(process) };
            }
        }
        total
    }

    #[must_use]
    pub fn profile() -> Option<Profile> {
        let mut throttle = PROCESS_POWER_THROTTLING_STATE {
            Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
            ..Default::default()
        };
        let mut memory = MEMORY_PRIORITY_INFORMATION {
            MemoryPriority: MEMORY_PRIORITY(0),
        };
        // SAFETY: each out-pointer is a writable local of the size passed with it.
        unsafe {
            GetProcessInformation(
                GetCurrentProcess(),
                ProcessPowerThrottling,
                std::ptr::from_mut(&mut throttle).cast::<c_void>(),
                saturate::<u32, _>(size_of::<PROCESS_POWER_THROTTLING_STATE>()),
            )
            .ok()?;
            GetProcessInformation(
                GetCurrentProcess(),
                ProcessMemoryPriority,
                std::ptr::from_mut(&mut memory).cast::<c_void>(),
                saturate::<u32, _>(size_of::<MEMORY_PRIORITY_INFORMATION>()),
            )
            .ok()?;
        }
        Some(Profile {
            efficiency: throttle.StateMask & PROCESS_POWER_THROTTLING_EXECUTION_SPEED != 0,
            memory_priority: memory.MemoryPriority.0,
        })
    }
}
