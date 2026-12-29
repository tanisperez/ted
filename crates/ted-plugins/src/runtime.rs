//! Runs a plugin: its module in wasmtime, on a thread of its own, one message at a time. A module
//! gets nothing from ted but its messages, since it can have no imports, and one that crashes,
//! takes too long or wants too much memory is stopped without touching the rest.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use thiserror::Error;
use wasmtime::{
    Cache, CacheConfig, Config, Engine, ExternType, FuncType, Instance, Memory, Module, Store,
    StoreLimits, StoreLimitsBuilder, Trap, TypedFunc, ValType,
};

use crate::{MODULE_FILE, PluginId};

/// The exports every module has.
const MEMORY: &str = "memory";
const ALLOC: &str = "ted_alloc";
const HANDLE: &str = "ted_handle";
/// Optional: where the message of its last panic is, as the answer of [`HANDLE`].
const PANIC: &str = "ted_panic";

/// Why a module cannot be a plugin.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ModuleError {
    #[error("{0}")]
    Invalid(String),
    #[error("it needs `{0}`, which ted does not have")]
    Import(String),
    #[error("it has no `{0}`, or it is not what ted expects")]
    Export(&'static str),
}

/// Why a plugin is not running. It stays so until it is started again.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum Stopped {
    #[error("it cannot be loaded: {0}")]
    NotLoaded(String),
    #[error("it did not answer in time")]
    TimedOut,
    #[error("it failed: {0}")]
    Failed(String),
}

/// What a plugin may take before it is stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// The longest it may take with one message, and one second more for each MB of it.
    pub time: Duration,
    /// The most memory it may have, in bytes.
    pub memory: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            time: Duration::from_secs(2),
            memory: 256 * 1024 * 1024,
        }
    }
}

/// Compiles modules, once each: the result is kept on disk. One for the whole application, made
/// the first time a plugin is installed or used, since it has a thread for its cache.
#[derive(Debug, Clone)]
pub struct Runtime {
    cache: Option<Cache>,
}

impl Runtime {
    /// A runtime that keeps the compiled modules in `cache`, an absolute path. If that folder
    /// cannot be used, modules are compiled each time.
    pub fn new(cache: &Path) -> Self {
        let mut config = CacheConfig::new();
        config.with_directory(cache);
        let cache = Cache::new(config)
            .inspect_err(|error| log::warn!("plugins are not cached: {error}"))
            .ok();
        Self { cache }
    }

    /// An engine for one plugin. They are not shared because the clock that interrupts a plugin
    /// belongs to the engine.
    fn engine(&self) -> wasmtime::Result<Engine> {
        let mut config = Config::new();
        config.epoch_interruption(true).cache(self.cache.clone());
        Engine::new(&config)
    }

    /// Compiles a module and checks that it can be a plugin, without running any of it. Blocking.
    pub fn check(&self, module: &[u8]) -> Result<(), ModuleError> {
        self.compile(module).map(|_| ())
    }

    fn compile(&self, bytes: &[u8]) -> Result<(Engine, Module), ModuleError> {
        let invalid = |error: wasmtime::Error| ModuleError::Invalid(format!("{error:#}"));
        let engine = self.engine().map_err(invalid)?;
        let module = Module::from_binary(&engine, bytes).map_err(invalid)?;
        if let Some(import) = module.imports().next() {
            let name = format!("{}.{}", import.module(), import.name());
            return Err(ModuleError::Import(name));
        }
        if !matches!(module.get_export(MEMORY), Some(ExternType::Memory(_))) {
            return Err(ModuleError::Export(MEMORY));
        }
        let functions = [
            (ALLOC, vec![ValType::I32], ValType::I32),
            (HANDLE, vec![ValType::I32, ValType::I32], ValType::I64),
        ];
        for (name, takes, gives) in functions {
            let expected = FuncType::new(&engine, takes, [gives]);
            match module.get_export(name) {
                Some(ExternType::Func(found)) if FuncType::eq(&found, &expected) => {}
                _ => return Err(ModuleError::Export(name)),
            }
        }
        Ok((engine, module))
    }

    /// Starts the plugin installed in `dir`. It returns at once: the module is loaded on the
    /// thread of the plugin, and if that fails the first call says so.
    pub fn start(&self, id: &PluginId, dir: &Path, limits: Limits) -> Plugin {
        let (calls, inbox) = channel();
        let worker = Worker {
            runtime: self.clone(),
            id: id.clone(),
            module: dir.join(MODULE_FILE),
            dev: crate::dev::is_dev(dir),
            limits,
        };
        let spawned = thread::Builder::new()
            .name(format!("plugin-{id}"))
            .spawn(move || worker.run(&inbox));
        if let Err(error) = spawned {
            log::error!("plugin {id} has no thread: {error}");
        }
        Plugin { calls }
    }
}

struct Call {
    message: Vec<u8>,
    /// `None` if nobody waits for it.
    answer: Option<async_channel::Sender<Result<Vec<u8>, Stopped>>>,
}

/// A plugin at work. Dropping it ends its thread, once it is done with the message it has.
#[derive(Debug)]
pub struct Plugin {
    calls: Sender<Call>,
}

impl Plugin {
    /// Queues a message, and gives the answer when the plugin has it. Never blocks, so it can be
    /// used from the main thread. Messages are handled in order. One whose answer nobody waits
    /// for any more (the future was dropped) is skipped if its turn has not come.
    pub fn call(
        &self,
        message: Vec<u8>,
    ) -> impl Future<Output = Result<Vec<u8>, Stopped>> + Send + use<> {
        let receiver = self.queue(message);
        async move { receiver.recv().await.unwrap_or_else(|_| Err(gone())) }
    }

    /// Queues a message whose answer does not matter. It is not skipped.
    pub(crate) fn tell(&self, message: Vec<u8>) {
        let _ = self.calls.send(Call {
            message,
            answer: None,
        });
    }

    /// As [`Plugin::call`], and waits for the answer. Never on the main thread.
    pub fn call_blocking(&self, message: Vec<u8>) -> Result<Vec<u8>, Stopped> {
        let receiver = self.queue(message);
        receiver.recv_blocking().unwrap_or_else(|_| Err(gone()))
    }

    /// If the thread is gone the sender of the answer goes with the call, and the receiver sees
    /// it.
    fn queue(&self, message: Vec<u8>) -> async_channel::Receiver<Result<Vec<u8>, Stopped>> {
        let (answer, receiver) = async_channel::bounded(1);
        let _ = self.calls.send(Call {
            message,
            answer: Some(answer),
        });
        receiver
    }
}

fn gone() -> Stopped {
    Stopped::Failed("its thread is gone".into())
}

struct Worker {
    runtime: Runtime,
    id: PluginId,
    module: PathBuf,
    /// Whether it says why it panics. Only to its author: the message may have a text of the user.
    dev: bool,
    limits: Limits,
}

impl Worker {
    fn run(self, inbox: &Receiver<Call>) {
        let started = Instant::now();
        let mut guest = Guest::load(&self);
        match &guest {
            Ok(_) => log::info!("plugin {} loaded in {:?}", self.id, started.elapsed()),
            Err(reason) => log::warn!("plugin {} stopped: {reason}", self.id),
        }
        while let Ok(call) = inbox.recv() {
            if (call.answer.as_ref()).is_some_and(|answer| answer.is_closed()) {
                continue;
            }
            let answer = match &mut guest {
                Ok(running) => running.send(&call.message),
                Err(reason) => Err(reason.clone()),
            };
            if let (Err(reason), Ok(_)) = (&answer, &guest) {
                log::warn!("plugin {} stopped: {reason}", self.id);
                // This also frees its memory.
                guest = Err(reason.clone());
            }
            if let Some(waiting) = call.answer {
                let _ = waiting.try_send(answer);
            }
        }
    }
}

struct Guest {
    store: Store<StoreLimits>,
    memory: Memory,
    alloc: TypedFunc<u32, u32>,
    handle: TypedFunc<(u32, u32), u64>,
    panic: Option<TypedFunc<(), u64>>,
    watchdog: Watchdog,
}

impl Guest {
    fn load(worker: &Worker) -> Result<Self, Stopped> {
        let not_loaded = |reason: String| Stopped::NotLoaded(reason);
        let bytes = fs::read(&worker.module).map_err(|error| not_loaded(error.to_string()))?;
        let (engine, module) = worker
            .runtime
            .compile(&bytes)
            .map_err(|error| not_loaded(error.to_string()))?;
        let limits = StoreLimitsBuilder::new()
            .memory_size(worker.limits.memory)
            .table_elements(100_000)
            .trap_on_grow_failure(true)
            .build();
        let mut store = Store::new(&engine, limits);
        store.limiter(|limits| limits);
        let watchdog = Watchdog::new(engine, worker.limits.time)
            .map_err(|error| not_loaded(error.to_string()))?;
        // A module may run code as it is loaded.
        let instance = watchdog
            .watch(&mut store, Duration::ZERO, |store| {
                Instance::new(store, &module, &[])
            })
            .map_err(|error| match stopped(&error) {
                Stopped::Failed(reason) => not_loaded(reason),
                other => other,
            })?;
        let missing = |error: wasmtime::Error| not_loaded(error.to_string());
        Ok(Self {
            memory: instance
                .get_memory(&mut store, MEMORY)
                .ok_or_else(|| not_loaded(ModuleError::Export(MEMORY).to_string()))?,
            alloc: instance
                .get_typed_func(&mut store, ALLOC)
                .map_err(missing)?,
            handle: instance
                .get_typed_func(&mut store, HANDLE)
                .map_err(missing)?,
            panic: (worker.dev)
                .then(|| instance.get_typed_func(&mut store, PANIC).ok())
                .flatten(),
            store,
            watchdog,
        })
    }

    /// Gives a message to the plugin, and its answer.
    fn send(&mut self, message: &[u8]) -> Result<Vec<u8>, Stopped> {
        let Self {
            store,
            memory,
            alloc,
            handle,
            panic,
            watchdog,
        } = self;
        let len = u32::try_from(message.len())
            .map_err(|_| Stopped::Failed("the message is too big".into()))?;
        let answer = watchdog.watch(store, time_for(message.len()), |store| {
            let at = alloc.call(&mut *store, len)?;
            memory.write(&mut *store, at as usize, message)?;
            handle.call(&mut *store, (at, len))
        });
        let failed = match answer {
            Ok(answer) => {
                return read(memory.data(&*store), answer)
                    .map(<[u8]>::to_vec)
                    .ok_or_else(|| Stopped::Failed("its answer is out of its memory".into()));
            }
            Err(error) => stopped(&error),
        };
        if let (Stopped::Failed(_), Some(panic)) = (&failed, panic)
            && let Ok(said) = watchdog.watch(store, Duration::ZERO, |store| panic.call(store, ()))
            && let Some(said) = read(memory.data(&*store), said).filter(|said| !said.is_empty())
        {
            return Err(Stopped::Failed(String::from_utf8_lossy(said).into_owned()));
        }
        Err(failed)
    }
}

/// What a function of the plugin gives: the high half is where it is, and the low half how much it
/// takes.
fn read(memory: &[u8], answer: u64) -> Option<&[u8]> {
    let (at, len) = ((answer >> 32) as usize, (answer & 0xffff_ffff) as usize);
    memory.get(at..at.checked_add(len)?)
}

/// How much longer a plugin may take with a message of `len` bytes: a big file is not its fault.
fn time_for(len: usize) -> Duration {
    Duration::from_secs_f64(len as f64 / f64::from(1024 * 1024))
}

fn stopped(error: &wasmtime::Error) -> Stopped {
    match error.downcast_ref::<Trap>() {
        Some(Trap::Interrupt) => Stopped::TimedOut,
        Some(trap) => Stopped::Failed(trap.to_string()),
        None => Stopped::Failed(error.root_cause().to_string()),
    }
}

/// Interrupts a plugin that takes too long, from a thread that sleeps while the plugin does.
struct Watchdog {
    engine: Engine,
    limit: Duration,
    shared: Arc<Shared>,
}

#[derive(Default)]
struct Shared {
    state: Mutex<Watch>,
    changed: Condvar,
}

#[derive(Default, Clone, Copy)]
enum Watch {
    #[default]
    Idle,
    Until(Instant),
    Over,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Watch> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn set(&self, watch: Watch) {
        *self.lock() = watch;
        self.changed.notify_one();
    }
}

impl Watchdog {
    fn new(engine: Engine, limit: Duration) -> std::io::Result<Self> {
        let shared = Arc::new(Shared::default());
        let (theirs, clock) = (shared.clone(), engine.clone());
        thread::Builder::new()
            .name("plugin-watchdog".into())
            .spawn(move || Self::run(&theirs, &clock))?;
        Ok(Self {
            engine,
            limit,
            shared,
        })
    }

    fn run(shared: &Shared, engine: &Engine) {
        let mut state = shared.lock();
        loop {
            state = match *state {
                Watch::Over => return,
                Watch::Idle => shared
                    .changed
                    .wait(state)
                    .unwrap_or_else(PoisonError::into_inner),
                Watch::Until(end) => {
                    let left = end.saturating_duration_since(Instant::now());
                    if left.is_zero() {
                        // With the lock taken the call cannot end, so it is never the next one
                        // that is interrupted.
                        engine.increment_epoch();
                        *state = Watch::Idle;
                        state
                    } else {
                        shared
                            .changed
                            .wait_timeout(state, left)
                            .unwrap_or_else(PoisonError::into_inner)
                            .0
                    }
                }
            };
        }
    }

    /// Runs `work`, which fails with [`Trap::Interrupt`] if it goes over the limit and `more`.
    fn watch<R>(
        &self,
        store: &mut Store<StoreLimits>,
        more: Duration,
        work: impl FnOnce(&mut Store<StoreLimits>) -> R,
    ) -> R {
        debug_assert!(Engine::same(store.engine(), &self.engine));
        store.set_epoch_deadline(1);
        self.shared
            .set(Watch::Until(Instant::now() + self.limit + more));
        let result = work(store);
        self.shared.set(Watch::Idle);
        result
    }
}

impl Drop for Watchdog {
    fn drop(&mut self) {
        self.shared.set(Watch::Over);
    }
}
