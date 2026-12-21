use bt_core::win::OwnedHandle;
pub(super) use bt_core::win::{Apartment, Event, MediaFoundation, MmcssTask, Woke, wait_any};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::Threading::{
    CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, CreateWaitableTimerExW, SetWaitableTimer,
    TIMER_ALL_ACCESS,
};

pub(super) struct TickTimer {
    handle: OwnedHandle,
    pub high_resolution: bool,
}

impl TickTimer {
    pub(super) fn new() -> windows::core::Result<TickTimer> {
        // SAFETY: CreateWaitableTimerExW with no name or attributes returns an owned handle or an error.
        let high = unsafe {
            CreateWaitableTimerExW(
                None,
                None,
                CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
                TIMER_ALL_ACCESS.0,
            )
        };
        let (handle, high_resolution) = match high {
            Ok(timer) => (timer, true),
            Err(_) => (
                // SAFETY: CreateWaitableTimerExW with no name or attributes returns an owned handle or an error.
                unsafe { CreateWaitableTimerExW(None, None, 0, TIMER_ALL_ACCESS.0) }?,
                false,
            ),
        };
        Ok(TickTimer {
            handle: OwnedHandle::new(handle),
            high_resolution,
        })
    }

    pub(super) fn arm_after(&self, hns: i64) -> windows::core::Result<()> {
        let due = -(hns.max(1));
        // SAFETY: the timer handle is owned by this struct, and `due` outlives the call.
        unsafe { SetWaitableTimer(self.handle.raw(), &raw const due, 0, None, None, false) }
    }

    pub(super) fn handle(&self) -> HANDLE {
        self.handle.raw()
    }
}
