//! Windows shared-memory publication ring and sidecar process protocol.
use super::{Error, Event, Stats, console::Console, journal::Journal};
use std::ffi::c_void;
use std::io::{self, IsTerminal};
use std::mem::size_of;
use std::os::windows::io::AsRawHandle;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU8, AtomicU32, AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, ERROR_TIMEOUT, GetLastError, HANDLE, INVALID_HANDLE_VALUE,
    SetLastError, WAIT_FAILED, WAIT_OBJECT_0, WAIT_TIMEOUT,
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
    WaitOnAddress, WakeByAddressAll,
};

const MAGIC: u64 = 0x3150_474f_4c43_5650; // PVCLOGP1
const VERSION: u32 = 4;
// Commit the mapping once. Small records consume only their aligned frame,
// growing into untouched pages on demand without a new mapping or handshake.
const RING_BYTES: usize = 16 * 1024 * 1024;
const PAYLOAD_BYTES: usize = 64 * 1024;
const HEADER: usize = size_of::<u32>();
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
    consumed_bytes: AtomicU64,
    durable_seq: AtomicU64,
    flush_seq: AtomicU64,
    backpressure: AtomicU64,
    console_dropped: AtomicU64,
}

impl Shared {
    fn new(host_pid: u32) -> Self {
        Self {
            magic: MAGIC,
            version: VERSION,
            capacity: RING_BYTES as u32,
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
            consumed_bytes: AtomicU64::new(0),
            durable_seq: AtomicU64::new(0),
            flush_seq: AtomicU64::new(0),
            backpressure: AtomicU64::new(0),
            console_dropped: AtomicU64::new(0),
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
    // A length header always fits at the aligned cursor. If the body would
    // straddle the end, keep the header in place and put the body at offset 0.
    fn header(&self, cursor: u64) -> *mut u32 {
        let index = cursor as usize % RING_BYTES;
        unsafe { self.base.add(size_of::<Shared>() + index).cast() }
    }

    fn frame(&self, cursor: u64, len: usize) -> (*mut u8, u64) {
        let start = cursor as usize % RING_BYTES + HEADER;
        let padding = if start + len > RING_BYTES {
            RING_BYTES - start
        } else {
            0
        };
        let offset = (start + padding) % RING_BYTES;
        let next = cursor + (HEADER + padding + len.next_multiple_of(HEADER)) as u64;
        (unsafe { self.base.add(size_of::<Shared>() + offset) }, next)
    }

    // Only the sidecar consumes frames, after acquiring write_seq. Do not
    // release any bytes to the producer until the entire batch is written.
    fn decode(&self, cursor: &mut u64, sequence: u64) -> Result<Event, Error> {
        let len = unsafe { ptr::read(self.header(*cursor)) } as usize;
        if len == 0 || len > PAYLOAD_BYTES {
            return Err(Error::new("write", "invalid shared log frame length"));
        }
        let (data, next) = self.frame(*cursor, len);
        let bytes = unsafe { std::slice::from_raw_parts(data, len) };
        let mut event: Event = serde_json::from_slice(bytes)
            .map_err(|error| Error::new("write", format!("invalid event payload: {error}")))?;
        event.local = sequence;
        *cursor = next;
        Ok(event)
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
    size_of::<Shared>() + RING_BYTES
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
    if shared.magic != MAGIC || shared.version != VERSION || shared.capacity as usize != RING_BYTES
    {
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
// A try-publisher never waits, even to release its permit. Only explicit
// waiting operations park on this process-local address. 0 free, 1 held,
// 2 held with potential waiters.
#[derive(Default)]
struct Gate(AtomicU32);
struct Permit<'a>(&'a AtomicU32);
impl Gate {
    fn try_enter(&self) -> Option<Permit<'_>> {
        self.0
            .compare_exchange(0, 1, Ordering::Acquire, Ordering::Relaxed)
            .ok()
            .map(|_| Permit(&self.0))
    }

    fn enter(&self, budget: &Budget) -> Result<Permit<'_>, Error> {
        if let Some(permit) = self.try_enter() {
            return Ok(permit);
        }
        let busy = 2u32;
        loop {
            let ms = budget.millis()?;
            if self.0.swap(busy, Ordering::Acquire) == 0 {
                return Ok(Permit(&self.0));
            }
            // WaitOnAddress compares before sleeping, including races with Drop.
            let ok = unsafe {
                WaitOnAddress(
                    self.0.as_ptr().cast(),
                    (&raw const busy).cast(),
                    size_of::<u32>(),
                    ms,
                )
            };
            if ok == 0 {
                let error = io::Error::last_os_error();
                if error.raw_os_error() != Some(ERROR_TIMEOUT as i32) {
                    return Err(Error::io(budget.stage, error));
                }
            }
        }
    }
}
impl Drop for Permit<'_> {
    fn drop(&mut self) {
        if self.0.swap(0, Ordering::Release) == 2 {
            unsafe { WakeByAddressAll(self.0.as_ptr().cast()) };
        }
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
    fn millis(&self) -> Result<u32, Error> {
        Ok(self
            .remaining()?
            .as_micros()
            .div_ceil(1000)
            .clamp(1, u128::from(u32::MAX - 1)) as u32)
    }
    fn wait(&self, handles: &[HANDLE]) -> Result<u32, Error> {
        loop {
            let ms = self.millis()?;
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
    produced_bytes: AtomicU64,
    flush: Gate,
    closing: AtomicBool,
    file: bool,
}

// SAFETY: all host threads retain an Arc during calls; the mapping and handles
// outlive every waiter. Only the publication permit writes frames. The writer
// reads them between acquiring write_seq and releasing consumed_bytes.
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
    pub fn start(
        executable: &Path,
        path: Option<&Path>,
        format: &str,
        console: bool,
    ) -> Result<Self, Error> {
        use std::os::windows::process::CommandExt;
        let open = |e| Error::io("open", e);
        let name = unique_name("map");
        let host_pid = std::process::id();
        let mapping = map_create(&name, host_pid).map_err(open)?;
        let wake = make_event(&format!("{name}.wake")).map_err(open)?;
        let ack = make_event(&format!("{name}.ack")).map_err(open)?;
        let space = make_event(&format!("{name}.space")).map_err(open)?;
        if path.is_none() && !console {
            return Err(Error::new("open", "missing log destination"));
        }
        // An actual console buffer is only valid in processes sharing that
        // console. Redirected handles work without creating a new window.
        let flags = if console && io::stderr().is_terminal() {
            0
        } else {
            CREATE_NO_WINDOW
        } | if in_job().map_err(open)? {
            CREATE_BREAKAWAY_FROM_JOB
        } else {
            0
        };
        let mut child = Command::new(executable)
            .arg(&name)
            .arg(path.unwrap_or_else(|| Path::new("")))
            .arg(format)
            .arg(console.to_string())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(if console {
                Stdio::inherit()
            } else {
                Stdio::null()
            })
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
            produced_bytes: AtomicU64::new(0),
            flush: Gate::default(),
            closing: AtomicBool::new(false),
            file: path.is_some(),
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

    pub fn publish(&self, event: Event, timeout: Option<Duration>) -> Result<u64, Error> {
        let budget = timeout.map(|t| Budget::new(t, "publish"));
        // Serialization is independent of ordering. The reader derives local
        // from the committed sequence, never from a speculative reservation.
        let bytes =
            serde_json::to_vec(&event).map_err(|e| Error::new("validation", e.to_string()))?;
        if bytes.len() > PAYLOAD_BYTES {
            return Err(Error::new(
                "validation",
                "encoded log record exceeds the 64 KiB limit",
            ));
        }
        let shared = self.mapping.shared();
        // Keep kernel calls outside the immediate producer's critical section.
        if budget.is_none() {
            self.check()?;
        }
        let permit = match &budget {
            Some(b) => self.publish.enter(b)?,
            None => self.publish.try_enter().ok_or_else(|| {
                shared.backpressure.fetch_add(1, Ordering::Relaxed);
                Error::new("backpressure", "another producer is publishing")
            })?,
        };
        let next = shared
            .write_seq
            .load(Ordering::Relaxed)
            .checked_add(1)
            .ok_or_else(|| Error::new("publish", "publication sequence overflow"))?;
        let cursor = self.produced_bytes.load(Ordering::Relaxed);
        let (data, end) = self.mapping.frame(cursor, bytes.len());
        let mut stalled = false;
        loop {
            if self.closing.load(Ordering::Acquire) {
                return Err(Error::new("publish", "log writer is closing"));
            }
            if budget.is_some() {
                self.check()?;
            }
            if end - shared.consumed_bytes.load(Ordering::Acquire) <= RING_BYTES as u64 {
                break;
            }
            if !stalled {
                shared.backpressure.fetch_add(1, Ordering::Relaxed);
                stalled = true;
            }
            let Some(b) = &budget else {
                return Err(Error::new("backpressure", "log buffer is full"));
            };
            b.wait(&[self.space.0, self.child.as_raw_handle()])?;
        }
        unsafe {
            ptr::copy_nonoverlapping(bytes.as_ptr(), data, bytes.len());
            ptr::write(self.mapping.header(cursor), bytes.len() as u32);
        }
        if let Some(b) = &budget {
            b.remaining()?;
        }
        self.produced_bytes.store(end, Ordering::Relaxed);
        shared.write_seq.store(next, Ordering::Release);
        drop(permit);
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
        let completed = if self.file {
            &shared.durable_seq
        } else {
            &shared.read_seq
        };
        if completed.load(Ordering::Acquire) < target {
            shared.flush_seq.store(target, Ordering::Release);
            signal(self.wake.0).map_err(|e| Error::io("sync", e))?;
            while completed.load(Ordering::Acquire) < target {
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
            console_dropped: shared.console_dropped.load(Ordering::Acquire),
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
        let completed = if self.file {
            &shared.durable_seq
        } else {
            &shared.read_seq
        };
        if completed.load(Ordering::Acquire) != shared.write_seq.load(Ordering::Acquire) {
            return Err(Error::new(
                "writer_exit",
                "writer did not finish all published records",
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

pub fn writer_main(
    map_name: &str,
    path: Option<&Path>,
    format: &str,
    console: bool,
) -> io::Result<()> {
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
        let mut journal = path
            .map(|p| Journal::open(p, format))
            .transpose()
            .map_err(|error| Error::io("recovery", error))?;
        let mirror = journal.is_some();
        let mut display = if console {
            match Console::start(mirror) {
                Ok(output) => Some(output),
                Err(_) if mirror => None,
                Err(error) => return Err(Error::io("open", error)),
            }
        } else if mirror {
            None
        } else {
            return Err(Error::new("open", "missing log destination"));
        };
        shared.ready.store(1, Ordering::Release);
        signal(ack.0).map_err(|error| Error::io("open", error))?;
        loop {
            let read = shared.read_seq.load(Ordering::Acquire);
            // Acquire the seal before the final observation of write_seq.
            let closed = shared.closed.load(Ordering::Acquire) != 0;
            let published = shared.write_seq.load(Ordering::Acquire);
            let flush = shared.flush_seq.load(Ordering::Acquire);
            let done = closed && read == published;
            if let Some(file) = &journal
                && (done || (flush > shared.durable_seq.load(Ordering::Acquire) && read >= flush))
            {
                file.flush_durable()
                    .map_err(|error| Error::io("sync", error))?;
                shared.durable_seq.store(read, Ordering::Release);
                signal(ack.0).map_err(|error| Error::io("sync", error))?;
            }
            if done {
                if let Some(output) = display {
                    shared
                        .console_dropped
                        .store(output.finish(read), Ordering::Release);
                }
                shared.done.store(1, Ordering::Release);
                signal(ack.0).map_err(|error| Error::io("sync", error))?;
                signal(space.0).map_err(|error| Error::io("sync", error))?;
                return Ok(());
            }
            if read < published {
                let end = published.min(read.saturating_add(64));
                let mut events = Vec::with_capacity((end - read) as usize);
                let mut cursor = shared.consumed_bytes.load(Ordering::Relaxed);
                for absolute in read..end {
                    events.push(mapping.decode(&mut cursor, absolute + 1)?);
                }
                if let Some(file) = &mut journal {
                    file.append_buffered(&events)
                        .map_err(|error| Error::io("write", error))?;
                }
                if console {
                    let dropped = match &mut display {
                        Some(output) => output
                            .submit(events)
                            .map_err(|error| Error::io("write", error))?,
                        None => end - read,
                    };
                    if dropped != 0 {
                        shared.console_dropped.fetch_add(dropped, Ordering::Relaxed);
                    }
                }
                shared.read_seq.store(end, Ordering::Release);
                shared.consumed_bytes.store(cursor, Ordering::Release);
                signal(space.0).map_err(|error| Error::io("write", error))?;
                // File flush waiters only need a signal after sync_all.
                if !mirror {
                    signal(ack.0).map_err(|error| Error::io("write", error))?;
                }
                continue;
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
