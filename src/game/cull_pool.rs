//! The section culling's helper threads. They sleep between frames, and waking one takes tens
//! of µs (the trace showed ~30): [`CullPool::wake`] gets them onto a core while the frame still
//! culls caves and resorts, and [`CullPool::run`] waits only for the helpers that joined in.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// How long a woken helper spins for its job before it sleeps again.
const SPIN: Duration = Duration::from_micros(500);

/// The helpers, started on first use.
pub(super) struct CullPool {
    /// Helpers wanted besides the frame's thread; 0 culls on it alone.
    helpers: usize,
    crew: Option<Crew>,
}

impl CullPool {
    /// Half the cores less the frame's thread, at most 3: the meshers and
    /// the integrated server keep the rest.
    pub(super) fn new() -> Self {
        let cores = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
        Self::with_helpers((cores / 2).saturating_sub(1).min(3))
    }

    pub(super) fn with_helpers(helpers: usize) -> Self {
        Self {
            helpers,
            crew: None,
        }
    }

    /// Whether the helpers are running.
    #[cfg(test)]
    pub(super) fn started(&self) -> bool {
        self.crew.is_some()
    }

    /// The helpers there are, starting them if they aren't yet; 0 where none would start.
    pub(super) fn helpers(&mut self) -> usize {
        if self.helpers > 0 && self.crew.is_none() {
            match Crew::start(self.helpers) {
                Ok(crew) => self.crew = Some(crew),
                Err(e) => {
                    melon_base::warn!("Section culling stays on one thread: {e}");
                    self.helpers = 0;
                }
            }
        }
        self.helpers
    }

    /// Gets the helpers onto a core ahead of a [`Self::run`] soon after.
    pub(super) fn wake(&self) {
        if let Some(crew) = &self.crew {
            lock(&crew.shared.state).wakes += 1;
            crew.shared.call.notify_all();
        }
    }

    /// Runs `work` on this thread and on every helper that wakes in time, until each returns.
    pub(super) fn run(&self, work: &(dyn Fn() + Sync)) {
        let Some(crew) = &self.crew else {
            work();
            return;
        };
        let shared = &*crew.shared;
        // The helpers get the address of `work`, a `&dyn Fn` on this stack: `Closing` below
        // takes the job back and waits for every helper inside it before `work` goes away,
        // unwinding included.
        let job = Job(std::ptr::from_ref(&work).cast::<()>());
        {
            let mut state = lock(&shared.state);
            state.job = Some(job);
            state.posted += 1;
            shared.posted.store(state.posted, Ordering::Release);
        }
        shared.call.notify_all();
        let _closing = Closing(shared);
        work();
    }
}

impl Default for CullPool {
    fn default() -> Self {
        Self::new()
    }
}

/// Takes the job back and waits for the helpers inside it.
struct Closing<'a>(&'a Shared);

impl Drop for Closing<'_> {
    fn drop(&mut self) {
        let mut state = lock(&self.0.state);
        state.job = None;
        while state.inside > 0 {
            state = self
                .0
                .done
                .wait(state)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }
}

/// The frame's work, lent for one [`CullPool::run`]: the address of its `&(dyn Fn() + Sync)`.
#[derive(Clone, Copy)]
struct Job(*const ());

// SAFETY: the work is `Sync`, and `CullPool::run` keeps it alive while any helper calls it.
unsafe impl Send for Job {}

#[derive(Default)]
struct State {
    job: Option<Job>,
    /// Jobs posted so far.
    posted: u64,
    /// Wakes so far.
    wakes: u64,
    /// Helpers calling the job now.
    inside: usize,
    stop: bool,
}

struct Shared {
    state: Mutex<State>,
    /// Helpers sleep here until a job, a wake or the stop.
    call: Condvar,
    /// The frame waits here for the helpers inside the job.
    done: Condvar,
    /// `State::posted`, for spinning without the lock.
    posted: AtomicU64,
}

fn lock(state: &Mutex<State>) -> MutexGuard<'_, State> {
    state.lock().unwrap_or_else(PoisonError::into_inner)
}

struct Crew {
    shared: Arc<Shared>,
    threads: Vec<JoinHandle<()>>,
}

impl Crew {
    fn start(helpers: usize) -> std::io::Result<Self> {
        let shared = Arc::new(Shared {
            state: Mutex::new(State::default()),
            call: Condvar::new(),
            done: Condvar::new(),
            posted: AtomicU64::new(0),
        });
        let mut crew = Self {
            shared,
            threads: Vec::with_capacity(helpers),
        };
        for i in 0..helpers {
            let shared = Arc::clone(&crew.shared);
            // On an error `crew` drops, which stops the helpers already started.
            crew.threads.push(
                std::thread::Builder::new()
                    .name(format!("cull-{i}"))
                    .spawn(move || {
                        melon_base::platform::raise_frame_thread_priority();
                        helper(&shared);
                    })?,
            );
        }
        Ok(crew)
    }
}

impl Drop for Crew {
    fn drop(&mut self) {
        lock(&self.shared.state).stop = true;
        self.shared.call.notify_all();
        for thread in self.threads.drain(..) {
            let _ = thread.join();
        }
    }
}

/// Leaves the job on the way out, unwinding too, so `Closing` never waits for a dead helper.
struct Inside<'a>(&'a Shared);

impl Drop for Inside<'_> {
    fn drop(&mut self) {
        let mut state = lock(&self.0.state);
        state.inside -= 1;
        if state.inside == 0 {
            self.0.done.notify_all();
        }
    }
}

/// A helper: sleeps until a job or a wake; after a wake it spins up to [`SPIN`] for the job.
fn helper(shared: &Shared) {
    let (mut posted, mut wakes) = {
        let state = lock(&shared.state);
        (state.posted, state.wakes)
    };
    let mut spin_until = None;
    loop {
        if let Some(until) = spin_until.take() {
            while shared.posted.load(Ordering::Acquire) == posted && Instant::now() < until {
                std::hint::spin_loop();
            }
        }
        let mut state = lock(&shared.state);
        while !state.stop && state.posted == posted && state.wakes == wakes {
            state = shared
                .call
                .wait(state)
                .unwrap_or_else(PoisonError::into_inner);
        }
        if state.stop {
            return;
        }
        if state.posted == posted {
            wakes = state.wakes;
            spin_until = Some(Instant::now() + SPIN);
            continue;
        }
        posted = state.posted;
        wakes = state.wakes;
        // A job taken back already was done without this helper.
        let Some(job) = state.job else {
            continue;
        };
        state.inside += 1;
        drop(state);
        let _inside = Inside(shared);
        // SAFETY: the job was still posted, and `Closing` waits for `inside` to drop to 0
        // before the `&dyn Fn` it points to and the work behind it go away.
        let work = unsafe { *job.0.cast::<&(dyn Fn() + Sync)>() };
        work();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    #[test]
    fn every_run_finishes_its_work_with_or_without_helpers() {
        for helpers in [0, 3] {
            let mut pool = CullPool::with_helpers(helpers);
            assert_eq!(pool.helpers(), helpers);
            for round in 0..200 {
                if round % 2 == 0 {
                    pool.wake();
                }
                let left = AtomicUsize::new(64);
                let done = AtomicUsize::new(0);
                pool.run(&|| {
                    while left
                        .try_update(Ordering::AcqRel, Ordering::Acquire, |n| n.checked_sub(1))
                        .is_ok()
                    {
                        done.fetch_add(1, Ordering::Relaxed);
                    }
                });
                assert_eq!(
                    done.load(Ordering::Relaxed),
                    64,
                    "{helpers} helpers, round {round}"
                );
            }
        }
    }

    #[test]
    fn a_woken_helper_joins_in() {
        let mut pool = CullPool::with_helpers(2);
        pool.helpers();
        let threads = Mutex::new(std::collections::HashSet::new());
        for _ in 0..50 {
            pool.wake();
            std::thread::sleep(Duration::from_millis(1));
            pool.run(&|| {
                threads.lock().unwrap().insert(std::thread::current().id());
                std::thread::sleep(Duration::from_millis(1));
            });
        }
        assert!(
            threads.lock().unwrap().len() > 1,
            "only the caller ran the work"
        );
    }
}
