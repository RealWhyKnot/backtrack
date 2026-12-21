use crossbeam_channel::Sender;

use crate::backend::Platform;

pub struct SystemPlatform;

#[cfg(windows)]
pub(crate) mod win {
    use std::ffi::c_void;
    use std::sync::Arc;
    use std::thread::JoinHandle;

    use bt_core::win::{Event, FOREVER, Woke, open_process, wait_any};
    use bt_num::saturate;
    use crossbeam_channel::Sender;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONULL, MonitorFromWindow};
    use windows::Win32::System::Threading::{
        GetCurrentProcess, MEMORY_PRIORITY_INFORMATION, MEMORY_PRIORITY_LOW,
        MEMORY_PRIORITY_NORMAL, PROCESS_INFORMATION_CLASS,
        PROCESS_POWER_THROTTLING_CURRENT_VERSION, PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
        PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION, PROCESS_POWER_THROTTLING_STATE,
        ProcessMemoryPriority, ProcessPowerThrottling, SetProcessInformation,
        SetProcessWorkingSetSize,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        HWND_BOTTOM, IsIconic, IsWindow, SW_SHOWNOACTIVATE, SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE,
        SWP_NOMOVE, SWP_NOSIZE, SetWindowPos, ShowWindowAsync,
    };

    fn hwnd(window: isize) -> HWND {
        HWND(std::ptr::without_provenance_mut(window.cast_unsigned()))
    }

    pub(crate) fn window_minimized(window: isize) -> bool {
        // SAFETY: IsIconic only reads the handle and returns false for a window that is gone.
        unsafe { IsIconic(hwnd(window)) }.as_bool()
    }

    pub(crate) fn restore_behind(window: isize) -> bool {
        // SAFETY: ShowWindowAsync only posts a show request to the window's own thread.
        let shown = unsafe { ShowWindowAsync(hwnd(window), SW_SHOWNOACTIVATE) }.as_bool();
        if !shown {
            return false;
        }
        let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS;
        let outcome =
            // SAFETY: SetWindowPos with SWP_ASYNCWINDOWPOS posts the z-order change and reads no pointers.
            unsafe { SetWindowPos(hwnd(window), Some(HWND_BOTTOM), 0, 0, 0, 0, flags) };
        if let Err(err) = outcome {
            tracing::debug!("couldn't move the restored window behind the others: {err}");
        }
        true
    }

    pub(crate) fn apply_profile(recording: bool) {
        let both = PROCESS_POWER_THROTTLING_EXECUTION_SPEED
            | PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION;
        let throttle = PROCESS_POWER_THROTTLING_STATE {
            Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
            ControlMask: both,
            StateMask: if recording {
                PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION
            } else {
                both
            },
        };
        let memory = MEMORY_PRIORITY_INFORMATION {
            MemoryPriority: if recording {
                MEMORY_PRIORITY_NORMAL
            } else {
                MEMORY_PRIORITY_LOW
            },
        };
        set_info(ProcessPowerThrottling, &throttle);
        set_info(ProcessMemoryPriority, &memory);
    }

    fn set_info<Info>(class: PROCESS_INFORMATION_CLASS, value: &Info) {
        // SAFETY: `value` is a live Info and the size passed is size_of::<Info>(), which matches the class the caller picked.
        let result = unsafe {
            SetProcessInformation(
                GetCurrentProcess(),
                class,
                std::ptr::from_ref(value).cast::<c_void>(),
                saturate::<u32, _>(size_of::<Info>()),
            )
        };
        if let Err(error) = result {
            tracing::debug!("SetProcessInformation({}) failed: {error}", class.0);
        }
    }

    pub(crate) fn trim_memory() {
        if let Err(err) =
            // SAFETY: SetProcessWorkingSetSize takes no pointers, and usize::MAX twice asks Windows to trim the set.
            unsafe { SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX) }
        {
            tracing::debug!("SetProcessWorkingSetSize failed: {err}");
        }
    }

    pub(crate) fn monitor_of_window(window: isize) -> Option<isize> {
        let monitor =
            // SAFETY: MonitorFromWindow only reads the handle and returns null for a window that is gone.
            unsafe { MonitorFromWindow(HWND(std::ptr::without_provenance_mut(window.cast_unsigned())), MONITOR_DEFAULTTONULL) };
        (!monitor.is_invalid()).then_some(monitor.0.addr().cast_signed())
    }

    pub(crate) fn window_open(window: isize) -> bool {
        // SAFETY: IsWindow only checks whether the handle names a live window.
        unsafe {
            IsWindow(Some(HWND(std::ptr::without_provenance_mut(
                window.cast_unsigned(),
            ))))
        }
        .as_bool()
    }

    pub(crate) struct ProcessExitWatch {
        cancel: Arc<Event>,
        thread: Option<JoinHandle<()>>,
    }

    impl Drop for ProcessExitWatch {
        fn drop(&mut self) {
            self.cancel.set();
            if let Some(thread) = self.thread.take() {
                let _ = thread.join();
            }
        }
    }

    pub(crate) fn watch_exit(pid: u32, exited: Sender<u32>) -> Option<ProcessExitWatch> {
        let process = open_process(pid)
            .inspect_err(|err| tracing::debug!("can't wait on process {pid}: {err}"))
            .ok()?;
        let cancel = Arc::new(
            Event::manual()
                .inspect_err(|err| tracing::debug!("CreateEventW failed: {err}"))
                .ok()?,
        );
        let wake = Arc::clone(&cancel);
        let spawned = std::thread::Builder::new()
            .name("bt-game-exit".into())
            .stack_size(64 * 1024)
            .spawn(move || {
                if wait_any(&[process.raw(), wake.raw()], FOREVER) == Woke::Signaled(0) {
                    let _ = exited.send(pid);
                }
            });
        match spawned {
            Ok(thread) => Some(ProcessExitWatch {
                cancel,
                thread: Some(thread),
            }),
            Err(err) => {
                tracing::debug!("can't start the exit watch thread: {err}");
                None
            }
        }
    }
}

impl Platform for SystemPlatform {
    fn idle_profile(&self) {
        #[cfg(windows)]
        win::apply_profile(false);
    }

    fn recording_profile(&self) {
        #[cfg(windows)]
        win::apply_profile(true);
    }

    fn trim_memory(&self) {
        #[cfg(windows)]
        win::trim_memory();
    }

    fn monitor_of_window(&self, window: isize) -> Option<isize> {
        #[cfg(windows)]
        {
            win::monitor_of_window(window)
        }
        #[cfg(not(windows))]
        {
            let _ = window;
            None
        }
    }

    fn window_open(&self, window: isize) -> bool {
        #[cfg(windows)]
        {
            win::window_open(window)
        }
        #[cfg(not(windows))]
        {
            let _ = window;
            true
        }
    }

    fn window_minimized(&self, window: isize) -> bool {
        #[cfg(windows)]
        {
            win::window_minimized(window)
        }
        #[cfg(not(windows))]
        {
            let _ = window;
            false
        }
    }

    fn restore_behind(&self, window: isize) -> bool {
        #[cfg(windows)]
        {
            win::restore_behind(window)
        }
        #[cfg(not(windows))]
        {
            let _ = window;
            false
        }
    }

    fn watch_exit(&self, pid: u32, exited: Sender<u32>) -> Option<Box<dyn Send>> {
        #[cfg(windows)]
        {
            win::watch_exit(pid, exited).map(|watch| -> Box<dyn Send> { Box::new(watch) })
        }
        #[cfg(not(windows))]
        {
            let _ = (pid, exited);
            None
        }
    }
}
