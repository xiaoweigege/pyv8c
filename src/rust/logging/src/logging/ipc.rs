//! Windows shared-memory publication ring and sidecar process protocol.
use super::{Error, Event, Stats, journal::Journal};
use std::ffi::c_void;
use std::io;
use std::mem::size_of;
use std::os::windows::io::AsRawHandle;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU8, AtomicU32, AtomicU64, Ordering};
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, INVALID_HANDLE_VALUE, SetLastError,
    WAIT_FAILED, WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows_sys::Win32::System::JobObjects::IsProcessInJob;
use windows_sys::Win32::System::Memory::{
    CreateFileMappingW, FILE_MAP_ALL_ACCESS, MEMORY_MAPPED_VIEW_ADDRESS, MapViewOfFile,
    OpenFileMappingW, PAGE_READWRITE, UnmapViewOfFile,
};
use windows_sys::Win32::System::Threading::{
    CREATE_BREAKAWAY_FROM_JOB, CREATE_NO_WINDOW, CreateEventW, EVENT_MODIFY_STATE,
    GetCurrentProcess, GetExitCodeProcess, OpenEventW, OpenProcess, PROCESS_SYNCHRONIZE,
    SYNCHRONIZATION_SYNCHRONIZE, SetEvent, WaitForMultipleObjects, WaitForSingleObject,
};

const MAGIC: u64 = 0x3150_474f_4c43_5650; // PVCLOGP1
const VERSION: u32 = 2;
const CAPACITY: u64 = 256;
const PAYLOAD_BYTES: usize = 64 * 1024;
const SLOT_HEADER: usize = 4;
const SLOT_BYTES: usize = SLOT_HEADER + PAYLOAD_BYTES;
const START_TIMEOUT: Duration = Duration::from_secs(15);
const CLOSE_TIMEOUT: Duration = Duration::from_secs(30);
const ERROR_BYTES: usize = 512;
const STAGES: [&str; 8] = [
    "",
    "open",
    "recovery",
    "write",
    "sync",
    "writer_exit",
    "publish",
    "validation",
];

#[repr(C, align(64))]
struct Shared {
    magic: u64,
    version: u32,
    capacity: u32,
    host_pid: u32,
    writer_pid: AtomicU32,
    ready: AtomicU32,
    closed: AtomicU32,
    done: AtomicU32,
    failure: AtomicU32,
    system_error: AtomicI32,
    error_text: [AtomicU8; ERROR_BYTES],
    write_seq: AtomicU64,
    read_seq: AtomicU64,
    durable_seq: AtomicU64,
    flush_seq: AtomicU64,
    backpressure: AtomicU64,
}

impl Shared {
    fn new(host_pid: u32) -> Self {
        Self {
            magic: MAGIC,
            version: VERSION,
            capacity: CAPACITY as u32,
            host_pid,
            writer_pid: AtomicU32::new(0),
            ready: AtomicU32::new(0),
            closed: AtomicU32::new(0),
            done: AtomicU32::new(0),
            failure: AtomicU32::new(0),
            system_error: AtomicI32::new(0),
            error_text: [const { AtomicU8::new(0) }; ERROR_BYTES],
            write_seq: AtomicU64::new(0),
            read_seq: AtomicU64::new(0),
            durable_seq: AtomicU64::new(0),
            flush_seq: AtomicU64::new(0),
            backpressure: AtomicU64::new(0),
        }
    }

    // The child reports one terminal error before exit. Publish its details last
    // via the stage word, so a racing stats/flush never sees a partial message.
    fn fail(&self, error: &Error) {
        for (dst, byte) in self
            .error_text
            .iter()
            .take(ERROR_BYTES - 1)
            .zip(error.message.bytes())
        {
            dst.store(byte, Ordering::Relaxed);
        }
        self.system_error
            .store(error.system_error.unwrap_or_default(), Ordering::Relaxed);
        let stage = STAGES.iter().position(|&s| s == error.stage).unwrap_or(3);
        self.failure.store(stage as u32, Ordering::Release);
    }

    fn check(&self) -> Result<(), Error> {
        let stage = self.failure.load(Ordering::Acquire);
        if stage == 0 {
            return Ok(());
        }
        let bytes: Vec<_> = self
            .error_text
            .iter()
            .map(|b| b.load(Ordering::Relaxed))
            .take_while(|b| *b != 0)
            .collect();
        let code = self.system_error.load(Ordering::Relaxed);
        Err(Error {
            system_error: (code != 0).then_some(code),
            ..Error::new(
                STAGES.get(stage as usize).copied().unwrap_or("writer_exit"),
                String::from_utf8_lossy(&bytes).into_owned(),
            )
        })
    }
}

struct Handle(HANDLE);
impl Handle {
    fn created(handle: HANDLE) -> io::Result<Self> {
        let exists = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
        let handle = Self::new(handle)?;
        if exists {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "log IPC name collision",
            ));
        }
        Ok(handle)
    }

    fn new(handle: HANDLE) -> io::Result<Self> {
        if handle.is_null() {
            Err(io::Error::from_raw_os_error(
                unsafe { GetLastError() } as i32
            ))
        } else {
            Ok(Self(handle))
        }
    }
}
impl Drop for Handle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { CloseHandle(self.0) };
        }
    }
}

struct Mapping {
    _handle: Handle,
    base: *mut u8,
}
impl Mapping {
    fn shared(&self) -> &Shared {
        unsafe { &*(self.base.cast::<Shared>()) }
    }
    fn slot(&self, absolute: u64) -> (*mut u32, *mut u8) {
        let index = absolute % CAPACITY;
        let base = unsafe {
            self.base
                .add(size_of::<Shared>() + index as usize * SLOT_BYTES)
        };
        (base.cast::<u32>(), unsafe { base.add(SLOT_HEADER) })
    }
}
impl Drop for Mapping {
    fn drop(&mut self) {
        if !self.base.is_null() {
            unsafe {
                UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS {
                    Value: self.base.cast::<c_void>(),
                });
            }
        }
    }
}

fn mapping_size() -> usize {
    size_of::<Shared>() + CAPACITY as usize * SLOT_BYTES
}
fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(Some(0)).collect()
}
fn unique_name(label: &str) -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let counter = NEXT.fetch_add(1, Ordering::Relaxed);
    let tick = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    format!(r"Local\pyv8c-log-{}-{tick}-{counter}-{label}", unsafe {
        windows_sys::Win32::System::Threading::GetCurrentProcessId()
    })
}
fn make_event(name: &str) -> io::Result<Handle> {
    let name = wide(name);
    unsafe {
        SetLastError(0);
    }
    Handle::created(unsafe { CreateEventW(ptr::null(), 0, 0, name.as_ptr()) })
}
fn map_create(name: &str, host_pid: u32) -> io::Result<Mapping> {
    let name = wide(name);
    let bytes = mapping_size();
    unsafe {
        SetLastError(0);
    }
    let raw = unsafe {
        CreateFileMappingW(
            INVALID_HANDLE_VALUE,
            ptr::null(),
            PAGE_READWRITE,
            (bytes as u64 >> 32) as u32,
            bytes as u32,
            name.as_ptr(),
        )
    };
    let map_handle = Handle::created(raw)?;
    let view = unsafe { MapViewOfFile(map_handle.0, FILE_MAP_ALL_ACCESS, 0, 0, bytes) };
    if view.Value.is_null() {
        return Err(io::Error::from_raw_os_error(
            unsafe { GetLastError() } as i32
        ));
    }
    let base = view.Value.cast::<u8>();
    unsafe {
        ptr::write(base.cast::<Shared>(), Shared::new(host_pid));
    }
    Ok(Mapping {
        _handle: map_handle,
        base,
    })
}
fn map_open(name: &str) -> io::Result<Mapping> {
    let name = wide(name);
    let map_handle =
        Handle::new(unsafe { OpenFileMappingW(FILE_MAP_ALL_ACCESS, 0, name.as_ptr()) })?;
    let bytes = mapping_size();
    let view = unsafe { MapViewOfFile(map_handle.0, FILE_MAP_ALL_ACCESS, 0, 0, bytes) };
    if view.Value.is_null() {
        return Err(io::Error::from_raw_os_error(
            unsafe { GetLastError() } as i32
        ));
    }
    let mapping = Mapping {
        _handle: map_handle,
        base: view.Value.cast::<u8>(),
    };
    let shared = mapping.shared();
    if shared.magic != MAGIC || shared.version != VERSION || shared.capacity as u64 != CAPACITY {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "log writer protocol mismatch",
        ));
    }
    Ok(mapping)
}
fn open_event(name: &str) -> io::Result<Handle> {
    let name = wide(name);
    Handle::new(unsafe {
        OpenEventW(
            EVENT_MODIFY_STATE | SYNCHRONIZATION_SYNCHRONIZE,
            0,
            name.as_ptr(),
        )
    })
}
fn signal(handle: HANDLE) -> io::Result<()> {
    if unsafe { SetEvent(handle) } == 0 {
        Err(io::Error::from_raw_os_error(
            unsafe { GetLastError() } as i32
        ))
    } else {
        Ok(())
    }
}
fn wait(handle: HANDLE, millis: u32) -> io::Result<bool> {
    match unsafe { WaitForSingleObject(handle, millis) } {
        WAIT_OBJECT_0 => Ok(true),
        WAIT_TIMEOUT => Ok(false),
        WAIT_FAILED => Err(io::Error::from_raw_os_error(
            unsafe { GetLastError() } as i32
        )),
        _ => Err(io::Error::other("unexpected writer wait result")),
    }
}

// Auto-reset events have exactly one host waiter each. Serializing flush and
// publication independently lets producers continue while a file sync runs.
#[derive(Default)]
struct Gate {
    busy: Mutex<bool>,
    changed: Condvar,
}

struct Permit<'a>(&'a Gate);
impl Gate {
    fn enter(&self, budget: &Budget) -> Result<Permit<'_>, Error> {
        let mut busy = self.busy.lock().unwrap();
        while *busy {
            busy = self
                .changed
                .wait_timeout(busy, budget.remaining()?)
                .unwrap()
                .0;
        }
        *busy = true;
        Ok(Permit(self))
    }
}
impl Drop for Permit<'_> {
    fn drop(&mut self) {
        *self.0.busy.lock().unwrap() = false;
        self.0.changed.notify_one();
    }
}

struct Budget {
    start: Instant,
    timeout: Duration,
    stage: &'static str,
}
impl Budget {
    fn new(timeout: Duration, stage: &'static str) -> Self {
        Self {
            start: Instant::now(),
            timeout,
            stage,
        }
    }
    fn remaining(&self) -> Result<Duration, Error> {
        let remaining = self.timeout.saturating_sub(self.start.elapsed());
        if remaining.is_zero() {
            return Err(Error::new(self.stage, "log operation timed out"));
        }
        Ok(remaining)
    }
    fn wait(&self, handles: &[HANDLE]) -> Result<u32, Error> {
        loop {
            let ms = self
                .remaining()?
                .as_micros()
                .div_ceil(1000)
                .clamp(1, u128::from(u32::MAX - 1)) as u32;
            match unsafe { WaitForMultipleObjects(handles.len() as u32, handles.as_ptr(), 0, ms) } {
                WAIT_TIMEOUT => continue,
                WAIT_FAILED => return Err(Error::io(self.stage, io::Error::last_os_error())),
                n if n < handles.len() as u32 => return Ok(n),
                _ => return Err(Error::new(self.stage, "unexpected wait status")),
            }
        }
    }
}

pub(super) struct ProcessWriter {
    mapping: Mapping,
    wake: Handle,
    ack: Handle,
    space: Handle,
    child: Child,
    publish: Gate,
    flush: Gate,
    closing: AtomicBool,
}

// SAFETY: all host threads retain an Arc during calls; the mapping and handles
// outlive every waiter. Only the publication permit writes slots. The writer
// reads them between acquiring write_seq and releasing read_seq.
unsafe impl Send for ProcessWriter {}
unsafe impl Sync for ProcessWriter {}

fn in_job() -> io::Result<bool> {
    let mut in_job = 0;
    if unsafe { IsProcessInJob(GetCurrentProcess(), ptr::null_mut(), &mut in_job) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(in_job != 0)
}

impl ProcessWriter {
    pub fn start(executable: &Path, path: &Path, format: &str) -> Result<Self, Error> {
        use std::os::windows::process::CommandExt;
        let open = |e| Error::io("open", e);
        let name = unique_name("map");
        let host_pid = std::process::id();
        let mapping = map_create(&name, host_pid).map_err(open)?;
        let wake = make_event(&format!("{name}.wake")).map_err(open)?;
        let ack = make_event(&format!("{name}.ack")).map_err(open)?;
        let space = make_event(&format!("{name}.space")).map_err(open)?;
        let flags = CREATE_NO_WINDOW
            | if in_job().map_err(open)? {
                CREATE_BREAKAWAY_FROM_JOB
            } else {
                0
            };
        let mut child = Command::new(executable)
            .arg(&name)
            .arg(path)
            .arg(format)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(flags)
            .spawn()
            .map_err(open)?;
        let startup = (|| {
            let index = Budget::new(START_TIMEOUT, "open").wait(&[child.as_raw_handle(), ack.0])?;
            let shared = mapping.shared();
            shared.check()?;
            if index == 0
                || shared.ready.load(Ordering::Acquire) != 1
                || shared.writer_pid.load(Ordering::Acquire) != child.id()
            {
                return Err(Error::new(
                    "open",
                    "writer exited or failed its protocol handshake",
                ));
            }
            Ok(())
        })();
        if let Err(error) = startup {
            // No event may be accepted before the handshake.
            let _ = child.kill();
            let _ = child.wait();
            return Err(error);
        }
        Ok(Self {
            mapping,
            wake,
            ack,
            space,
            child,
            publish: Gate::default(),
            flush: Gate::default(),
            closing: AtomicBool::new(false),
        })
    }

    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    fn check(&self) -> Result<(), Error> {
        let shared = self.mapping.shared();
        let process = self.child.as_raw_handle();
        let exited = wait(process, 0).map_err(|e| Error::io("writer_exit", e))?;
        shared.check()?;
        if exited {
            let mut code = 0;
            if unsafe { GetExitCodeProcess(process, &mut code) } == 0 {
                return Err(Error::io("writer_exit", io::Error::last_os_error()));
            }
            if code != 0
                || shared.done.load(Ordering::Acquire) == 0
                || shared.closed.load(Ordering::Acquire) == 0
            {
                return Err(Error::new(
                    "writer_exit",
                    format!("log writer exited unexpectedly (code {code})"),
                ));
            }
        }
        Ok(())
    }

    pub fn publish(&self, mut event: Event, timeout: Duration) -> Result<u64, Error> {
        let budget = Budget::new(timeout, "publish");
        let _permit = self.publish.enter(&budget)?;
        let shared = self.mapping.shared();
        let current = shared.write_seq.load(Ordering::Relaxed);
        let next = current
            .checked_add(1)
            .ok_or_else(|| Error::new("publish", "publication sequence overflow"))?;
        event.local = next;
        let bytes =
            serde_json::to_vec(&event).map_err(|e| Error::new("validation", e.to_string()))?;
        if bytes.len() > PAYLOAD_BYTES {
            return Err(Error::new(
                "validation",
                "encoded log record exceeds the 64 KiB limit",
            ));
        }
        let mut stalled = false;
        loop {
            if self.closing.load(Ordering::Acquire) {
                return Err(Error::new("publish", "log writer is closing"));
            }
            self.check()?;
            if current - shared.read_seq.load(Ordering::Acquire) < CAPACITY {
                break;
            }
            if !stalled {
                shared.backpressure.fetch_add(1, Ordering::Relaxed);
                stalled = true;
            }
            budget.wait(&[self.space.0, self.child.as_raw_handle()])?;
        }
        let (len, data) = self.mapping.slot(current);
        unsafe {
            ptr::copy_nonoverlapping(bytes.as_ptr(), data, bytes.len());
            ptr::write(len, bytes.len() as u32);
        }
        budget.remaining()?;
        shared.write_seq.store(next, Ordering::Release);
        signal(self.wake.0).map_err(|e| Error {
            published: true,
            ..Error::io("publish", e)
        })?;
        Ok(next)
    }

    pub fn flush(&self, timeout: Duration) -> Result<u64, Error> {
        let budget = Budget::new(timeout, "sync");
        let shared = self.mapping.shared();
        let target = shared.write_seq.load(Ordering::Acquire);
        let _permit = self.flush.enter(&budget)?;
        self.check()?;
        if shared.durable_seq.load(Ordering::Acquire) < target {
            shared.flush_seq.store(target, Ordering::Release);
            signal(self.wake.0).map_err(|e| Error::io("sync", e))?;
            while shared.durable_seq.load(Ordering::Acquire) < target {
                self.check()?;
                budget.wait(&[self.ack.0, self.child.as_raw_handle()])?;
            }
        }
        Ok(target)
    }

    pub fn stats(&self) -> Stats {
        let shared = self.mapping.shared();
        let error = self.check().err();
        let state = if error.is_some() {
            "failed"
        } else if self.closing.load(Ordering::Acquire) {
            "closing"
        } else {
            "open"
        };
        let durable = shared.durable_seq.load(Ordering::Acquire);
        let written = shared.read_seq.load(Ordering::Acquire);
        let published = shared.write_seq.load(Ordering::Acquire);
        Stats {
            state,
            published,
            written,
            durable,
            pending: published.saturating_sub(written),
            backpressure_count: shared.backpressure.load(Ordering::Relaxed),
            writer_pid: self.pid(),
            last_error: error.map(|e| e.to_string()),
        }
    }

    pub fn finish(&self) -> Result<(), Error> {
        let budget = Budget::new(CLOSE_TIMEOUT, "writer_exit");
        self.closing.store(true, Ordering::Release);
        // Interrupt a full-ring publisher. Do not hold a permit over I/O.
        signal(self.space.0).map_err(|e| Error::io("writer_exit", e))?;
        {
            let _permit = self.publish.enter(&budget)?;
            self.seal().map_err(|e| Error::io("writer_exit", e))?;
        }
        budget.wait(&[self.child.as_raw_handle()])?;
        self.check()?;
        let shared = self.mapping.shared();
        if shared.durable_seq.load(Ordering::Acquire) != shared.write_seq.load(Ordering::Acquire) {
            return Err(Error::new(
                "writer_exit",
                "writer did not sync all published records",
            ));
        }
        Ok(())
    }

    fn seal(&self) -> io::Result<()> {
        self.mapping.shared().closed.store(1, Ordering::Release);
        signal(self.wake.0)
    }
}

impl Drop for ProcessWriter {
    fn drop(&mut self) {
        // The final Arc can also be dropped during interpreter shutdown.
        // The writer owns its own view, so no thread has to wait here.
        if self.mapping.shared().closed.load(Ordering::Acquire) == 0 {
            let _ = self.seal();
        }
    }
}

pub fn writer_main(map_name: &str, path: &Path, format: &str) -> io::Result<()> {
    let mapping = map_open(map_name)?;
    let shared = mapping.shared();
    let wake = open_event(&format!("{map_name}.wake"))?;
    let ack = open_event(&format!("{map_name}.ack"))?;
    let space = open_event(&format!("{map_name}.space"))?;
    let host = match Handle::new(unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, shared.host_pid) }) {
        Ok(handle) => handle,
        Err(error) => {
            shared.fail(&Error::io("open", error));
            shared.ready.store(1, Ordering::Release);
            shared.done.store(1, Ordering::Release);
            let _ = signal(ack.0);
            return Err(io::Error::last_os_error());
        }
    };
    shared.writer_pid.store(
        unsafe { windows_sys::Win32::System::Threading::GetCurrentProcessId() },
        Ordering::Release,
    );
    let result = (|| {
        let mut journal =
            Journal::open(path, format).map_err(|error| Error::io("recovery", error))?;
        shared.ready.store(1, Ordering::Release);
        signal(ack.0).map_err(|error| Error::io("open", error))?;
        loop {
            let read = shared.read_seq.load(Ordering::Acquire);
            let published = shared.write_seq.load(Ordering::Acquire);
            if read < published {
                let end = published.min(read.saturating_add(64));
                let mut events = Vec::with_capacity((end - read) as usize);
                for absolute in read..end {
                    let (len_ptr, data_ptr) = mapping.slot(absolute);
                    let len = unsafe { ptr::read_volatile(len_ptr) } as usize;
                    if len == 0 || len > PAYLOAD_BYTES {
                        return Err(Error::new("write", "invalid shared log slot length"));
                    }
                    let bytes = unsafe { std::slice::from_raw_parts(data_ptr, len) };
                    events.push(serde_json::from_slice::<Event>(bytes).map_err(|error| {
                        Error::new("write", format!("invalid event payload: {error}"))
                    })?);
                }
                journal
                    .append_buffered(&events)
                    .map_err(|error| Error::io("write", error))?;
                shared.read_seq.store(end, Ordering::Release);
                signal(space.0).map_err(|error| Error::io("write", error))?;
                signal(ack.0).map_err(|error| Error::io("write", error))?;
                continue;
            }
            let flush = shared.flush_seq.load(Ordering::Acquire);
            if flush > shared.durable_seq.load(Ordering::Acquire) && read >= flush {
                journal
                    .flush_durable()
                    .map_err(|error| Error::io("sync", error))?;
                shared.durable_seq.store(read, Ordering::Release);
                signal(ack.0).map_err(|error| Error::io("sync", error))?;
                continue;
            }
            if shared.closed.load(Ordering::Acquire) != 0 {
                journal
                    .flush_durable()
                    .map_err(|error| Error::io("sync", error))?;
                shared.durable_seq.store(read, Ordering::Release);
                shared.done.store(1, Ordering::Release);
                signal(ack.0).map_err(|error| Error::io("sync", error))?;
                signal(space.0).map_err(|error| Error::io("sync", error))?;
                return Ok(());
            }
            let handles = [wake.0, host.0];
            match unsafe { WaitForMultipleObjects(2, handles.as_ptr(), 0, u32::MAX) } {
                n if n == WAIT_OBJECT_0 => {}
                n if n == WAIT_OBJECT_0 + 1 => {
                    shared.closed.store(1, Ordering::Release);
                }
                WAIT_FAILED => return Err(Error::io("write", io::Error::last_os_error())),
                _ => return Err(Error::new("write", "unexpected sidecar wait result")),
            }
        }
    })();
    match result {
        Ok(()) => Ok(()),
        Err(error) => {
            shared.fail(&error);
            shared.ready.store(1, Ordering::Release);
            shared.done.store(1, Ordering::Release);
            let _ = signal(ack.0);
            let _ = signal(space.0);
            Err(io::Error::other(error.to_string()))
        }
    }
}
