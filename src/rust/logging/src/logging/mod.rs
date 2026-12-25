//! Browser-scoped publication logging. Producers publish complete ordinary-data records to a
//! bounded shared-memory ring; a separate writer process owns formatting and file I/O.
mod console;
mod ipc;
mod journal;
mod tracing_layer;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Arc, OnceLock, RwLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Format {
    Loguru,
    Jsonl,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Level {
    Trace,
    Debug,
    Info,
    Success,
    Warning,
    Error,
    Critical,
}

impl Level {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Trace => "TRACE",
            Self::Debug => "DEBUG",
            Self::Info => "INFO",
            Self::Success => "SUCCESS",
            Self::Critical => "CRITICAL",
            Self::Warning => "WARNING",
            Self::Error => "ERROR",
        }
    }
    pub fn parse(value: &str) -> Option<Self> {
        match value.to_ascii_uppercase().as_str() {
            "TRACE" => Some(Self::Trace),
            "DEBUG" => Some(Self::Debug),
            "INFO" => Some(Self::Info),
            "SUCCESS" => Some(Self::Success),
            "CRITICAL" => Some(Self::Critical),
            "WARNING" => Some(Self::Warning),
            "ERROR" => Some(Self::Error),
            _ => None,
        }
    }
}

impl Format {
    fn as_str(self) -> &'static str {
        match self {
            Self::Loguru => "loguru",
            Self::Jsonl => "jsonl",
        }
    }
}

/// The stable data transferred from a Browser or one of its producers to the writer.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Event {
    pub run: u64,
    pub producer: u32,
    pub local: u64,
    pub ts_us: u64,
    pub level: String,
    /// Stable display label for the thread that created the record.
    /// This is a top-level field so text and JSONL output can expose the
    /// execution source without duplicating it in structured event fields.
    pub thread: String,
    pub module: String,
    pub function: String,
    pub line: u32,
    pub name: String,
    pub message: String,
    pub fields: BTreeMap<String, Value>,
}

/// Return the short, stable thread label used by both text and JSONL output.
/// Rust's Debug representation is ThreadId(n); the public log format keeps
/// the useful numeric identity while avoiding Rust-specific syntax.
pub(crate) fn current_thread_label() -> String {
    let id = format!("{:?}", std::thread::current().id());
    match id
        .strip_prefix("ThreadId(")
        .and_then(|value| value.strip_suffix(')'))
    {
        Some(value) => format!("Thread-{value}"),
        None => id,
    }
}

impl Event {
    pub fn new(
        level: Level,
        target: impl Into<String>,
        function: impl Into<String>,
        line: u32,
        name: impl Into<String>,
        message: impl Into<String>,
        fields: BTreeMap<String, Value>,
    ) -> Self {
        Self {
            run: 0,
            producer: 1,
            local: 0,
            ts_us: 0,
            level: level.as_str().into(),
            thread: current_thread_label(),
            module: target.into(),
            function: function.into(),
            line,
            name: name.into(),
            message: message.into(),
            fields,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Receipt {
    pub event_id: String,
    /// Sequence in this Browser's publication ring. It is not a disk-sync sequence.
    pub publish_sequence: u64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Stats {
    pub state: &'static str,
    pub published: u64,
    pub written: u64,
    pub durable: u64,
    pub pending: u64,
    pub backpressure_count: u64,
    pub writer_pid: u32,
    pub last_error: Option<String>,
    pub console_dropped: u64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Error {
    pub stage: &'static str,
    pub published: bool,
    pub message: String,
    pub system_error: Option<i32>,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.stage, self.message)
    }
}

impl std::error::Error for Error {}

impl Error {
    fn new(stage: &'static str, message: impl Into<String>) -> Self {
        Self {
            stage,
            published: false,
            message: message.into(),
            system_error: None,
        }
    }

    fn io(stage: &'static str, error: std::io::Error) -> Self {
        Self {
            system_error: error.raw_os_error(),
            ..Self::new(stage, error.to_string())
        }
    }
}

enum State {
    Active(Arc<ipc::ProcessWriter>),
    Finished(Stats),
}

pub struct LogContext {
    // This lock only hands out a short-lived IPC reference; never hold it while
    // waiting for space, a writer acknowledgement, or process exit.
    state: RwLock<State>,
    close_result: OnceLock<Result<(), Error>>,
    automatic_failure: OnceLock<Error>,
    run: u64,
    minimum_level: Level,
}

impl LogContext {
    pub fn dispatch(self: &Arc<Self>) -> tracing::Dispatch {
        tracing_layer::dispatch(Arc::clone(self))
    }

    pub fn start(
        executable: &Path,
        path: Option<&Path>,
        format: Format,
        minimum_level: Level,
        console: bool,
    ) -> Result<Arc<Self>, Error> {
        let writer = ipc::ProcessWriter::start(executable, path, format.as_str(), console)?;
        let run = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos() as u64
            ^ (u64::from(writer.pid()) << 32);
        Ok(Arc::new(Self {
            state: RwLock::new(State::Active(Arc::new(writer))),
            close_result: OnceLock::new(),
            automatic_failure: OnceLock::new(),
            run,
            minimum_level,
        }))
    }

    pub fn enabled(&self, level: Level) -> bool {
        level >= self.minimum_level
    }

    fn writer(&self, stage: &'static str) -> Result<Arc<ipc::ProcessWriter>, Error> {
        match &*self.state.read().unwrap() {
            State::Active(writer) => Ok(writer.clone()),
            State::Finished(_) => Err(Error::new(stage, "log writer is closed")),
        }
    }

    /// Explicit application events bypass the automatic level filter.
    /// None selects immediate admission. Never wait for a lock, free space,
    /// or an acknowledgement on the caller's event loop.
    pub fn publish_explicit(
        &self,
        mut event: Event,
        timeout: Option<Duration>,
    ) -> Result<Receipt, Error> {
        if event.thread.is_empty() {
            event.thread = current_thread_label();
        }
        event.run = self.run;
        event.producer = 1;
        event.ts_us = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_micros() as u64;
        let producer = event.producer;
        let writer = if timeout.is_some() {
            self.writer("publish")?
        } else {
            let state = self
                .state
                .try_read()
                .map_err(|_| Error::new("backpressure", "log writer state is busy"))?;
            match &*state {
                State::Active(writer) => writer.clone(),
                State::Finished(_) => return Err(Error::new("publish", "log writer is closed")),
            }
        };
        let sequence = writer.publish(event, timeout)?;
        Ok(Receipt {
            event_id: format!("{}:{producer}:{sequence}", self.run),
            publish_sequence: sequence,
        })
    }

    /// Trace publication ignores the ordinary log-level filter and waits for
    /// bounded shared-ring admission. The independent writer owns persistence.
    pub fn publish_trace(&self, fields: BTreeMap<String, Value>) -> Result<Receipt, Error> {
        let event = Event::new(
            Level::Trace,
            "pyv8c.trace",
            "",
            0,
            "web_api.trace",
            "",
            fields,
        );
        let result = self.publish_explicit(event, Some(Duration::from_secs(30)));
        if let Err(error) = &result {
            let _ = self.automatic_failure.set(error.clone());
        }
        result
    }

    pub fn publish_auto(
        &self,
        mut event: Event,
        timeout: Duration,
    ) -> Result<Option<Receipt>, Error> {
        let result = match Level::parse(&event.level) {
            Some(level) if !self.enabled(level) => return Ok(None),
            Some(_) => {
                fn bound(text: &mut String) -> bool {
                    if text.len() <= 2048 {
                        return false;
                    }
                    let mut end = 2048;
                    while !text.is_char_boundary(end) {
                        end -= 1;
                    }
                    text.truncate(end);
                    text.push_str("<truncated>");
                    true
                }
                let mut truncated = bound(&mut event.message);
                for value in event.fields.values_mut() {
                    if let Value::String(text) = value {
                        truncated |= bound(text);
                    }
                }
                if truncated {
                    event.fields.insert("truncated".into(), true.into());
                }
                self.publish_explicit(event, Some(timeout)).map(Some)
            }
            None => Err(Error::new("publish", "unsupported log level")),
        };
        if let Err(error) = &result {
            // Automatic producers do not have a Python waiter. Surface their
            // first failure through stats/flush/close as well as to the caller.
            let _ = self.automatic_failure.set(error.clone());
        }
        result
    }

    fn report_failure<T>(&self, result: Result<T, Error>) -> Result<T, Error> {
        let value = result?;
        match self.automatic_failure.get() {
            Some(error) => Err(error.clone()),
            None => Ok(value),
        }
    }

    /// Flush already published data even if an unrelated automatic record failed.
    pub fn flush(&self, timeout: Duration) -> Result<u64, Error> {
        self.report_failure(self.writer("sync")?.flush(timeout))
    }

    pub fn stats(&self) -> Result<Stats, Error> {
        let mut stats = match &*self.state.read().unwrap() {
            State::Active(writer) => writer.stats(),
            State::Finished(stats) => stats.clone(),
        };
        if let Some(error) = self.automatic_failure.get() {
            stats.last_error.get_or_insert_with(|| error.to_string());
            stats.state = "failed";
        }
        Ok(stats)
    }

    /// Concurrent callers join the same close. Replace IPC resources with a
    /// snapshot so that retaining a closed Browser does not pin a mapping.
    pub fn close(&self) -> Result<(), Error> {
        self.close_result
            .get_or_init(|| {
                let writer = self.writer("writer_exit")?;
                let result = self.report_failure(writer.finish());
                let mut stats = writer.stats();
                match &result {
                    Ok(()) => stats.state = "closed",
                    Err(error) => {
                        stats.state = "failed";
                        stats.last_error = Some(error.to_string());
                    }
                }
                *self.state.write().unwrap() = State::Finished(stats);
                result
            })
            .clone()
    }
}

/// Entry point used by the packaged sidecar executable.
#[doc(hidden)]
pub fn run_writer_process() -> std::io::Result<()> {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    if args.len() != 4 {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "expected <mapping> <path> <format> <console>",
        ));
    }
    let path = (!args[1].is_empty()).then(|| Path::new(&args[1]));
    let console = args[3]
        .parse()
        .map_err(|_| std::io::Error::other("invalid console flag"))?;
    ipc::writer_main(&args[0], path, &args[2], console)
}
