//! Shared memory layout and Windows handle ownership for both processes.
use super::super::{Error, Event};
use std::{
    ffi::c_void,
    io,
    mem::size_of,
    ptr,
    sync::atomic::{AtomicI32, AtomicU8, AtomicU32, AtomicU64, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use windows_sys::Win32::{
    Foundation::{
        CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, INVALID_HANDLE_VALUE,
        SetLastError, WAIT_FAILED, WAIT_OBJECT_0, WAIT_TIMEOUT,
    },
    System::{
        Memory::{
            CreateFileMappingW, FILE_MAP_ALL_ACCESS, MEMORY_MAPPED_VIEW_ADDRESS, MapViewOfFile,
            OpenFileMappingW, PAGE_READWRITE, UnmapViewOfFile,
        },
        Threading::{
            CreateEventW, EVENT_MODIFY_STATE, OpenEventW, SYNCHRONIZATION_SYNCHRONIZE, SetEvent,
            WaitForSingleObject,
        },
    },
};
pub(super) const MAGIC: u64 = 0x3150_474f_4c43_5650; // PVCLOGP1
pub(super) const VERSION: u32 = 4;
// Commit the mapping once. Small records consume only their aligned frame,
// growing into untouched pages on demand without a new mapping or handshake.
pub(super) const RING_BYTES: usize = 16 * 1024 * 1024;
pub(super) const PAYLOAD_BYTES: usize = 64 * 1024;
pub(super) const HEADER: usize = size_of::<u32>();
pub(super) const START_TIMEOUT: Duration = Duration::from_secs(15);
pub(super) const CLOSE_TIMEOUT: Duration = Duration::from_secs(30);
pub(super) const ERROR_BYTES: usize = 512;
pub(super) const STAGES: [&str; 7] = [
    "",
    "open",
    "write",
    "sync",
    "writer_exit",
    "publish",
    "validation",
];

#[repr(C, align(64))]
pub(super) struct Shared {
    pub(super) magic: u64,
    pub(super) version: u32,
    pub(super) capacity: u32,
    pub(super) host_pid: u32,
    pub(super) writer_pid: AtomicU32,
    pub(super) ready: AtomicU32,
    pub(super) closed: AtomicU32,
    pub(super) done: AtomicU32,
    pub(super) failure: AtomicU32,
    pub(super) system_error: AtomicI32,
    pub(super) error_text: [AtomicU8; ERROR_BYTES],
    pub(super) write_seq: AtomicU64,
    pub(super) read_seq: AtomicU64,
    pub(super) consumed_bytes: AtomicU64,
    pub(super) durable_seq: AtomicU64,
    pub(super) flush_seq: AtomicU64,
    pub(super) backpressure: AtomicU64,
    pub(super) console_dropped: AtomicU64,
}

impl Shared {
    pub(super) fn new(host_pid: u32) -> Self {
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
    pub(super) fn fail(&self, error: &Error) {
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
        let stage = STAGES.iter().position(|&s| s == error.stage).unwrap_or(2);
        self.failure.store(stage as u32, Ordering::Release);
    }

    pub(super) fn check(&self) -> Result<(), Error> {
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

pub(super) struct Handle(pub(super) HANDLE);
impl Handle {
    pub(super) fn created(handle: HANDLE) -> io::Result<Self> {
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

    pub(super) fn new(handle: HANDLE) -> io::Result<Self> {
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

pub(super) struct Mapping {
    pub(super) _handle: Handle,
    pub(super) base: *mut u8,
}
impl Mapping {
    pub(super) fn shared(&self) -> &Shared {
        unsafe { &*(self.base.cast::<Shared>()) }
    }
    // A length header always fits at the aligned cursor. If the body would
    // straddle the end, keep the header in place and put the body at offset 0.
    pub(super) fn header(&self, cursor: u64) -> *mut u32 {
        let index = cursor as usize % RING_BYTES;
        unsafe { self.base.add(size_of::<Shared>() + index).cast() }
    }

    pub(super) fn frame(&self, cursor: u64, len: usize) -> (*mut u8, u64) {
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
    pub(super) fn decode(&self, cursor: &mut u64, sequence: u64) -> Result<Event, Error> {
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

pub(super) fn mapping_size() -> usize {
    size_of::<Shared>() + RING_BYTES
}
pub(super) fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(Some(0)).collect()
}
pub(super) fn unique_name(label: &str) -> String {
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
pub(super) fn make_event(name: &str) -> io::Result<Handle> {
    let name = wide(name);
    unsafe {
        SetLastError(0);
    }
    Handle::created(unsafe { CreateEventW(ptr::null(), 0, 0, name.as_ptr()) })
}
pub(super) fn map_create(name: &str, host_pid: u32) -> io::Result<Mapping> {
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
pub(super) fn map_open(name: &str) -> io::Result<Mapping> {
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
pub(super) fn open_event(name: &str) -> io::Result<Handle> {
    let name = wide(name);
    Handle::new(unsafe {
        OpenEventW(
            EVENT_MODIFY_STATE | SYNCHRONIZATION_SYNCHRONIZE,
            0,
            name.as_ptr(),
        )
    })
}
pub(super) fn signal(handle: HANDLE) -> io::Result<()> {
    if unsafe { SetEvent(handle) } == 0 {
        Err(io::Error::from_raw_os_error(
            unsafe { GetLastError() } as i32
        ))
    } else {
        Ok(())
    }
}
pub(super) fn wait(handle: HANDLE, millis: u32) -> io::Result<bool> {
    match unsafe { WaitForSingleObject(handle, millis) } {
        WAIT_OBJECT_0 => Ok(true),
        WAIT_TIMEOUT => Ok(false),
        WAIT_FAILED => Err(io::Error::from_raw_os_error(
            unsafe { GetLastError() } as i32
        )),
        _ => Err(io::Error::other("unexpected writer wait result")),
    }
}
