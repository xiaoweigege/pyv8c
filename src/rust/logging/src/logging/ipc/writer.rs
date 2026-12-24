//! Independent writer drains every published record after host exit.
use super::super::{Error, console::Console, journal::Journal};
use super::protocol::*;
use std::{io, path::Path, sync::atomic::Ordering};
use windows_sys::Win32::{
    Foundation::{WAIT_FAILED, WAIT_OBJECT_0},
    System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForMultipleObjects},
};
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
            .map_err(|error| Error::io("open", error))?;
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
