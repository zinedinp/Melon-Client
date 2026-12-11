//! The `mods` thread: loads the modules, then hands them their events in
//! order. A module that traps, hangs or fails `init` is turned off.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender};

use super::state::ModuleSpec;
use super::{EPOCH_MILLIS, Loaded};
use crate::bindings::events::Event;
use crate::shared::{Shared, lock};

/// A `handle` call this long is logged.
const SLOW: Duration = Duration::from_millis(50);

pub(crate) enum Job {
    /// What happened, for module `module`.
    Handle { module: usize, events: Vec<Event> },
}

pub(crate) struct Worker {
    jobs: Option<Sender<Job>>,
    stop: Arc<AtomicBool>,
    threads: Vec<JoinHandle<()>>,
}

impl Worker {
    /// Starts the thread; the modules load on it.
    pub(crate) fn start(
        specs: Vec<ModuleSpec>,
        extracted: Vec<PathBuf>,
        cache_dir: PathBuf,
        shared: Arc<Shared>,
    ) -> Self {
        let (jobs, inbox) = crossbeam_channel::unbounded();
        let stop = Arc::new(AtomicBool::new(false));
        let mut threads = Vec::new();
        let flag = stop.clone();
        let spawned = std::thread::Builder::new()
            .name("mods".into())
            .spawn(move || {
                run(
                    &specs,
                    &extracted.into(),
                    &cache_dir,
                    &shared,
                    &inbox,
                    &flag,
                );
            });
        match spawned {
            Ok(thread) => threads.push(thread),
            Err(e) => melon_base::warn!("Client mods not started: {e}"),
        }
        Self {
            jobs: Some(jobs),
            stop,
            threads,
        }
    }

    /// Queues `job`; dropped when the thread is gone.
    pub(crate) fn send(&self, job: Job) {
        if let Some(jobs) = &self.jobs {
            let _ = jobs.send(job);
        }
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        self.jobs = None;
        for thread in self.threads.drain(..) {
            let _ = thread.join();
        }
    }
}

/// The thread's body: an executor of its own, the engine, the modules.
fn run(
    specs: &[ModuleSpec],
    extracted: &Arc<[PathBuf]>,
    cache_dir: &std::path::Path,
    shared: &Arc<Shared>,
    inbox: &Receiver<Job>,
    stop: &Arc<AtomicBool>,
) {
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(e) => {
            melon_base::warn!("Client mods not started: {e}");
            return;
        }
    };
    let setup = super::engine(cache_dir).and_then(|engine| Ok((super::linker(&engine)?, engine)));
    let (linker, engine) = match setup {
        Ok(setup) => setup,
        Err(e) => {
            melon_base::warn!("Client mods not started: {e:#}");
            return;
        }
    };
    let ticker = epoch_ticker(engine.clone(), stop.clone());
    runtime.block_on(async {
        let mut modules = Vec::with_capacity(specs.len());
        for (index, spec) in specs.iter().enumerate() {
            let started = Instant::now();
            let loaded = match super::load(&engine, &linker, (index, spec), shared, extracted).await
            {
                Ok(mut loaded) => match loaded.init().await {
                    Ok(()) => Some(loaded),
                    Err(e) => fail(shared, index, spec, "init", &e),
                },
                Err(e) => fail(shared, index, spec, "load", &e),
            };
            if loaded.is_some() {
                melon_base::info!(
                    "Client module {}/{} ready in {} ms",
                    spec.id,
                    spec.name,
                    started.elapsed().as_millis()
                );
            }
            modules.push(loaded);
        }
        while let Ok(job) = inbox.recv() {
            match job {
                Job::Handle { module, events } => {
                    let Some(slot) = modules.get_mut(module) else {
                        continue;
                    };
                    let Some(loaded) = slot else { continue };
                    let started = Instant::now();
                    if let Err(e) = loaded.handle(events).await {
                        *slot = fail(shared, module, &loaded.spec, "handle", &e);
                        continue;
                    }
                    let took = started.elapsed();
                    if took >= SLOW {
                        melon_base::info!(
                            "{}: handling events took {} ms",
                            loaded.spec.id,
                            took.as_millis()
                        );
                    }
                }
            }
        }
    });
    ticker.thread().unpark();
    let _ = ticker.join();
}

/// Logs why module `index` stopped, takes its panels away and asks for a toast.
fn fail(
    shared: &Shared,
    index: usize,
    spec: &ModuleSpec,
    step: &str,
    e: &wasmtime::Error,
) -> Option<Loaded> {
    melon_base::warn!(
        "Client module {}/{} turned off ({step}): {e:#}",
        spec.id,
        spec.name
    );
    shared.set_panel(index, 0, None);
    shared.set_panel(index, 1, None);
    lock(&shared.fields).by_id.retain(|_, f| f.owner != index);
    lock(&shared.failures).push(spec.id.clone());
    None
}

/// Moves the engine's epoch on, so deadlines pass, until `stop`. Parked
/// between ticks: an unpark after `stop` ends it without waiting out a tick.
fn epoch_ticker(engine: wasmtime::Engine, stop: Arc<AtomicBool>) -> JoinHandle<()> {
    std::thread::Builder::new()
        .name("mods epoch".into())
        .spawn(move || {
            let interval = Duration::from_millis(EPOCH_MILLIS);
            let mut next = Instant::now() + interval;
            while !stop.load(Ordering::Relaxed) {
                let now = Instant::now();
                if now < next {
                    std::thread::park_timeout(next - now);
                    continue;
                }
                engine.increment_epoch();
                next += interval;
            }
        })
        .unwrap_or_else(|e| {
            melon_base::warn!("Client mods run without deadlines: {e}");
            std::thread::spawn(|| {})
        })
}
