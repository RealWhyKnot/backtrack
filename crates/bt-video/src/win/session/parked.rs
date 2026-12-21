use std::thread::JoinHandle;

use parking_lot::Mutex;

pub(super) struct Parked(Mutex<Option<JoinHandle<()>>>);

impl Parked {
    pub(super) const fn new() -> Parked {
        Parked(Mutex::new(None))
    }

    pub(super) fn is_clear(&self) -> bool {
        let finished = {
            let mut slot = self.0.lock();
            if slot.as_ref().is_some_and(|thread| !thread.is_finished()) {
                return false;
            }
            slot.take()
        };
        if let Some(thread) = finished {
            reap(thread);
        }
        true
    }

    pub(super) fn park(&self, thread: JoinHandle<()>) {
        let previous = self.0.lock().replace(thread);
        match previous {
            Some(previous) if previous.is_finished() => reap(previous),
            Some(_) => tracing::warn!("an older stuck video thread was left to finish on its own"),
            None => {}
        }
    }
}

fn reap(thread: JoinHandle<()>) {
    if thread.join().is_err() {
        tracing::warn!("a timed-out video thread panicked");
    }
}
