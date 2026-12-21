use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender};

pub const SLOTS: usize = 4;
pub const BACK: u16 = 0x0020;
pub const START: u16 = 0x0010;
const CHORD: u16 = BACK | START;
pub const POLL: Duration = Duration::from_millis(33);
pub const SEEK: Duration = Duration::from_secs(2);

pub type Read = Box<dyn FnMut(usize) -> Option<u16> + Send>;
pub type Post = Box<dyn Fn() + Send>;

#[derive(Debug)]
pub struct Pads {
    connected: [bool; SLOTS],
    held: [bool; SLOTS],
    next_seek: Instant,
}

impl Pads {
    #[must_use]
    pub fn new(now: Instant) -> Pads {
        Pads {
            connected: [false; SLOTS],
            held: [false; SLOTS],
            next_seek: now,
        }
    }

    pub fn poll(&mut self, read: &mut dyn FnMut(usize) -> Option<u16>, now: Instant) -> bool {
        let seek = now >= self.next_seek;
        if seek {
            self.next_seek = now + SEEK;
        }
        let mut fired = false;
        for slot in 0..SLOTS {
            if !seek && !self.connected[slot] {
                continue;
            }
            let Some(buttons) = read(slot) else {
                self.connected[slot] = false;
                self.held[slot] = false;
                continue;
            };
            let both = buttons & CHORD == CHORD;
            if !self.connected[slot] {
                self.connected[slot] = true;
                self.held[slot] = both;
                continue;
            }
            fired |= both && !self.held[slot];
            self.held[slot] = both;
        }
        fired
    }

    #[must_use]
    pub fn wait(&self, now: Instant) -> Duration {
        if self.connected.contains(&true) {
            POLL
        } else {
            self.next_seek.saturating_duration_since(now)
        }
    }
}

pub struct Gamepad {
    tx: Option<Sender<bool>>,
    thread: Option<JoinHandle<()>>,
}

impl Gamepad {
    #[must_use]
    pub fn start(read: Read, post: Post) -> Gamepad {
        let (tx, rx) = crossbeam_channel::unbounded();
        let thread = std::thread::Builder::new()
            .name("gamepad".into())
            .stack_size(64 * 1024)
            .spawn(move || watch(read, &post, &rx))
            .map_err(|err| tracing::error!("gamepad thread: {err}"))
            .ok();
        Gamepad {
            tx: Some(tx),
            thread,
        }
    }

    pub fn set(&self, on: bool) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(on);
        }
    }
}

impl Drop for Gamepad {
    fn drop(&mut self) {
        self.tx.take();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn watch(mut read: Read, post: &Post, rx: &Receiver<bool>) {
    let mut pads: Option<Pads> = None;
    loop {
        let wanted = match &pads {
            None => {
                let Ok(on) = rx.recv() else { break };
                Some(on)
            }
            Some(state) => match rx.recv_timeout(state.wait(Instant::now())) {
                Ok(on) => Some(on),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => break,
            },
        };
        if let Some(mut on) = wanted {
            while let Ok(newer) = rx.try_recv() {
                on = newer;
            }
            pads = match (on, pads.take()) {
                (false, _) => None,
                (true, Some(state)) => Some(state),
                (true, None) => Some(Pads::new(Instant::now())),
            };
        }
        if let Some(state) = &mut pads
            && state.poll(&mut read, Instant::now())
        {
            post();
        }
    }
}

#[cfg(windows)]
pub fn xinput() -> Read {
    use windows::Win32::UI::Input::XboxController::{XINPUT_STATE, XInputGetState};
    const CONNECTED: u32 = 0;
    Box::new(|slot| {
        let index = u32::try_from(slot).ok()?;
        let mut state = XINPUT_STATE::default();
        // SAFETY: `state` is a valid, writable XINPUT_STATE for the length of the call.
        let found = unsafe { XInputGetState(index, &raw mut state) };
        (found == CONNECTED).then_some(state.Gamepad.wButtons.0)
    })
}
