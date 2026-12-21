use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;

pub type Prepare = Box<dyn Fn(&Path, &AtomicBool) -> Result<(), String> + Send>;

const MAX_WAITING: usize = 64;

#[derive(Default)]
struct Queue {
    paths: VecDeque<PathBuf>,
    gaming: bool,
    stopped: bool,
    working: Option<(PathBuf, Arc<AtomicBool>)>,
}

#[derive(Default)]
struct Shared {
    queue: Mutex<Queue>,
    wake: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

pub struct Preparer {
    shared: Arc<Shared>,
    worker: Option<JoinHandle<()>>,
}

impl Preparer {
    #[must_use]
    pub fn start(prepare: Prepare) -> Preparer {
        let shared = Arc::new(Shared::default());
        let inner = Arc::clone(&shared);
        let worker = std::thread::Builder::new()
            .name("clip-prep".into())
            .spawn(move || work(&inner, &prepare))
            .map_err(|err| tracing::warn!("couldn't start the clip prep thread: {err}"))
            .ok();
        Preparer { shared, worker }
    }

    pub fn add(&self, path: &Path) {
        let mut queue = self.shared.lock();
        let working = queue.working.as_ref().is_some_and(|(item, _)| item == path);
        if working || queue.paths.iter().any(|item| item == path) {
            return;
        }
        if queue.paths.len() >= MAX_WAITING {
            queue.paths.pop_front();
        }
        queue.paths.push_back(path.to_path_buf());
        drop(queue);
        self.shared.wake.notify_all();
    }

    pub fn set_gaming(&self, gaming: bool) {
        let mut queue = self.shared.lock();
        queue.gaming = gaming;
        if gaming && let Some((_, cancel)) = &queue.working {
            cancel.store(true, Ordering::SeqCst);
        }
        drop(queue);
        self.shared.wake.notify_all();
    }
}

impl Drop for Preparer {
    fn drop(&mut self) {
        let mut queue = self.shared.lock();
        queue.stopped = true;
        if let Some((_, cancel)) = &queue.working {
            cancel.store(true, Ordering::SeqCst);
        }
        drop(queue);
        self.shared.wake.notify_all();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn work(shared: &Shared, prepare: &Prepare) {
    loop {
        let (path, cancel) = {
            let mut queue = shared.lock();
            while !queue.stopped && (queue.gaming || queue.paths.is_empty()) {
                queue = shared
                    .wake
                    .wait(queue)
                    .unwrap_or_else(PoisonError::into_inner);
            }
            let Some(path) = queue.paths.pop_front().filter(|_| !queue.stopped) else {
                return;
            };
            let cancel = Arc::new(AtomicBool::new(false));
            queue.working = Some((path.clone(), Arc::clone(&cancel)));
            drop(queue);
            (path, cancel)
        };
        let result = prepare(&path, &cancel);
        let mut queue = shared.lock();
        queue.working = None;
        let stopped = queue.stopped;
        let again = !stopped && cancel.load(Ordering::SeqCst);
        if again {
            queue.paths.push_front(path.clone());
        }
        drop(queue);
        if stopped {
            return;
        }
        if !again && let Err(err) = result {
            tracing::info!(
                "couldn't get {} ready for the editor: {err}",
                path.display()
            );
        }
    }
}
