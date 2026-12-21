//! An owner-local recorder. No JS handles, Python callbacks or mutable state
//! in the shared binding plan. Only complete records enter the bounded buffer.
mod filter;
mod record;
mod report;
mod value;

use crate::{Plan, call::Session, plan};
use anyhow::{Result, ensure};
use pyv8c_web::Action;
use record::Record;
use serde::Deserialize;
use std::{
    fs::{File, OpenOptions},
    io::{BufWriter, Write},
    panic::{AssertUnwindSafe, catch_unwind},
    slice, str,
    sync::atomic::{AtomicU64, Ordering},
    time::Instant,
};
use value::Input;

const MAX_BYTES: usize = 16 * 1024 * 1024;
static NEXT_PAGE: AtomicU64 = AtomicU64::new(1);

#[derive(Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
enum Mode {
    Bindings,
    Deep,
}

#[derive(Deserialize)]
struct Config {
    mode: Mode,
    enabled: bool,
    #[serde(default)]
    scripts: Vec<String>,
    #[serde(default)]
    interfaces: Vec<String>,
    #[serde(default)]
    events: Vec<String>,
    #[serde(default)]
    routes: Vec<String>,
    buffer_size: usize,
    max_string_length: u32,
    output: Option<String>,
    #[serde(default)]
    deliver_on_close: bool,
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "lowercase")]
enum Command {
    Configure(Config),
    Set { enabled: bool },
    Enabled,
    Report { limit: Option<usize> },
    Drain,
    Finish,
}

fn identity(plan: &Plan, i: usize, target: u32) -> (&str, &str, &'static str, &'static str) {
    let slot = &plan.slots[i];
    let interface = plan.name(plan.interfaces[slot.owner as usize].name);
    let member = plan.name(slot.member);
    let kind = match plan.actions[i] {
        Action::Get => "get",
        Action::Set => "set",
        Action::Static | Action::Method => "method",
        Action::Construct => "construct",
    };
    let route = match target {
        1 => "python_override",
        2 => "fixed_override",
        3 => "illegal_constructor",
        _ => plan::route(slot, interface, member).unwrap_or("unknown"),
    };
    (interface, member, kind, route)
}

struct Recorder {
    config: Config,
    mask: Vec<u8>,
    probes: Vec<u8>,
    start: Instant,
    page_id: u64,
    sequence: u64,
    records: Vec<Record>,
    bytes: usize,
    last_script: Option<std::rc::Rc<str>>,
    dropped: u64,
    scratch: Vec<u8>,
    output: Option<BufWriter<File>>,
    failure: Option<std::io::Error>,
}

impl Recorder {
    fn new(config: Config, plan: &Plan) -> Result<Self> {
        ensure!(
            (1..=65536).contains(&config.max_string_length)
                && (1..=1_000_000).contains(&config.buffer_size),
            "Invalid trace limits"
        );
        let output = config
            .output
            .as_ref()
            .map(|path| {
                OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(path)
                    .map(BufWriter::new)
            })
            .transpose()?;
        Ok(Self {
            mask: filter::slots(&config, plan),
            probes: filter::properties(&config, plan),
            config,
            page_id: NEXT_PAGE.fetch_add(1, Ordering::Relaxed),
            start: Instant::now(),
            sequence: 0,
            records: Vec::new(),
            bytes: 0,
            last_script: None,
            dropped: 0,
            scratch: Vec::new(),
            output,
            failure: None,
        })
    }

    fn record(&mut self, plan: &Plan, input: &Input) {
        self.sequence += 1;
        if self.output.is_none()
            && (self.records.len() >= self.config.buffer_size || self.bytes >= MAX_BYTES)
        {
            self.dropped += 1;
            return;
        }
        let record = Record::capture(
            plan,
            input,
            self.sequence,
            self.start.elapsed().as_nanos(),
            &mut self.last_script,
        );
        if let Some(out) = &mut self.output {
            self.scratch.clear();
            if let Err(e) =
                serde_json::to_writer(&mut self.scratch, &record.event(self.page_id, plan))
                    .map_err(std::io::Error::other)
                    .and_then(|_| {
                        self.scratch.push(b'\n');
                        out.write_all(&self.scratch)
                    })
            {
                self.failure = Some(e);
                self.output = None;
            }
        }
        let bytes = record.bytes();
        if self.records.len() < self.config.buffer_size && self.bytes + bytes <= MAX_BYTES {
            self.bytes += bytes;
            self.records.push(record);
        } else {
            self.dropped += 1;
        }
    }

    fn drain(&mut self, plan: &Plan, report: &mut Vec<u8>, closing: bool) -> Result<()> {
        if let Some(error) = self.failure.take() {
            return Err(error.into());
        }
        if let Some(file) = &mut self.output {
            file.flush()?;
        }
        if closing && !self.config.deliver_on_close {
            return Ok(());
        }
        report.extend_from_slice(br#"{"events":["#);
        for (i, record) in self.records.iter().enumerate() {
            if i != 0 {
                report.push(b',');
            }
            serde_json::to_writer(&mut *report, &record.event(self.page_id, plan))?;
        }
        write!(report, "],\"dropped\":{}}}", self.dropped)?;
        // The serialized reply is also transient. Do not retain a deep
        // capture's high-water mark for the remaining lifetime of the page.
        self.records = Vec::new();
        self.last_script = None;
        self.scratch = Vec::new();
        self.bytes = 0;
        self.dropped = 0;
        Ok(())
    }
}

#[derive(Default)]
pub(crate) struct State {
    recorder: Option<Box<Recorder>>,
}

impl State {
    fn command(&mut self, cmd: Command, plan: &Plan) -> Result<Vec<u8>> {
        let mut output = Vec::new();
        match cmd {
            Command::Configure(config) => {
                ensure!(self.recorder.is_none(), "Trace is already configured");
                self.recorder = Some(Box::new(Recorder::new(config, plan)?));
            }
            Command::Enabled => {
                let enabled = self.recorder.as_ref().is_some_and(|r| r.config.enabled);
                write!(output, "{enabled}")?;
            }
            Command::Set { enabled } => {
                if let Some(recorder) = &mut self.recorder {
                    recorder.config.enabled = enabled;
                } else if enabled {
                    self.recorder = Some(Box::new(Recorder::new(
                        Config {
                            mode: Mode::Bindings,
                            enabled,
                            scripts: vec![],
                            interfaces: vec![],
                            events: vec![],
                            routes: vec![],
                            buffer_size: 8192,
                            max_string_length: 4096,
                            output: None,
                            deliver_on_close: false,
                        },
                        plan,
                    )?));
                }
            }
            Command::Report { limit } => {
                let (page, records, dropped) =
                    self.recorder.as_ref().map_or((0, &[][..], 0), |r| {
                        (r.page_id, r.records.as_slice(), r.dropped)
                    });
                let summary = report::summarize(plan, page, records, dropped, limit);
                serde_json::to_writer(&mut output, &summary)?;
            }
            Command::Drain | Command::Finish => {
                if let Some(recorder) = &mut self.recorder {
                    recorder.drain(plan, &mut output, matches!(cmd, Command::Finish))?;
                } else if matches!(cmd, Command::Drain) {
                    output.extend_from_slice(br#"{"events":[],"dropped":0}"#);
                } else {
                    return Ok(output);
                }
            }
        }
        if output.is_empty() {
            output.extend_from_slice(b"{}");
        }
        Ok(output)
    }
}

#[repr(C)]
struct Control {
    max_string: u32,
    filtered: u32,
    probes: *const u8,
}
const _: () = assert!(size_of::<Control>() == 16);

#[unsafe(no_mangle)]
unsafe extern "C" fn bindings_trace_control(
    s: &mut Session,
    text: *const u8,
    len: usize,
    reply: &mut Control,
    sink: unsafe extern "C" fn(*mut std::ffi::c_void, *const u8, usize),
    data: *mut std::ffi::c_void,
) -> bool {
    let trace = &mut s.trace;
    let result = catch_unwind(AssertUnwindSafe(|| {
        let cmd = serde_json::from_slice(unsafe { slice::from_raw_parts(text, len) })?;
        trace.command(cmd, &s.plan)
    }));
    let (ok, output) = match result {
        Ok(Ok(bytes)) => (true, bytes),
        Ok(Err(err)) => (false, err.to_string().into_bytes()),
        Err(_) => (false, b"Trace command failed".to_vec()),
    };
    // The engine sink copies once before the temporary buffer is released.
    unsafe { sink(data, output.as_ptr(), output.len()) };
    if let Some(r) = &trace.recorder {
        reply.max_string = if r.config.enabled {
            r.config.max_string_length
        } else {
            0
        };
        reply.filtered =
            u32::from(!r.mask.is_empty()) | (u32::from(!r.config.scripts.is_empty()) << 1);
        if !r.probes.is_empty() {
            reply.probes = r.probes.as_ptr();
        }
    }
    ok
}

unsafe fn source<'a>(data: *const u8, n: usize) -> Option<&'a str> {
    if n == 0 || data.is_null() {
        return None;
    }
    str::from_utf8(unsafe { slice::from_raw_parts(data, n) }).ok()
}

#[unsafe(no_mangle)]
unsafe extern "C" fn bindings_trace_select(
    s: &Session,
    slot: u32,
    target: u32,
    script: *const u8,
    len: usize,
) -> bool {
    let Some(r) = &s.trace.recorder else {
        return false;
    };
    if script.is_null() {
        return r
            .mask
            .get(slot as usize)
            .is_some_and(|mask| target < 4 && mask & (1 << target) != 0);
    }
    filter::script(
        &r.config.scripts,
        unsafe { source(script, len) }.unwrap_or_default(),
    )
}

#[unsafe(no_mangle)]
extern "C" fn bindings_trace_record(s: &mut Session, input: &Input) {
    if let Some(recorder) = &mut s.trace.recorder {
        let _ = catch_unwind(AssertUnwindSafe(|| recorder.record(&s.plan, input)));
    }
}
