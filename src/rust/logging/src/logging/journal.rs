//! Single-writer journal for the two public log formats.
pub(super) mod format;
mod recovery;

use super::Event;
use std::collections::HashMap;
use std::fs::File;
use std::io::{self, Write};
use std::path::Path;

type PositionMap = HashMap<(u64, u32), u64>;

pub struct Journal {
    body: File,
    index: Option<File>,
    sequence: u64,
    offset: u64,
    positions: PositionMap,
    pending: PositionMap,
    body_buf: Vec<u8>,
    index_buf: Vec<u8>,
    event_buf: Vec<u8>,
    clock: format::Clock,
    failed: bool,
}

fn corrupt(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

fn sync(file: &File) -> io::Result<()> {
    file.sync_all()
}

fn validate_position(previous: Option<&u64>, local: u64) -> io::Result<()> {
    if previous.is_some_and(|last| last.checked_add(1) != Some(local)) {
        return Err(corrupt("producer local sequence must be continuous"));
    }
    Ok(())
}

impl Journal {
    pub fn open(path: &Path, format_name: &str) -> io::Result<Self> {
        let loguru = match format_name {
            "loguru" => true,
            "jsonl" => false,
            _ => return Err(corrupt("format must be loguru or jsonl")),
        };
        let mut positions = PositionMap::new();
        let (body, index, sequence) = recovery::open(path, loguru, &mut positions)?;
        let offset = body.metadata()?.len();
        Ok(Self {
            body,
            index,
            sequence,
            offset,
            positions,
            pending: PositionMap::new(),
            body_buf: Vec::new(),
            index_buf: Vec::new(),
            event_buf: Vec::new(),
            clock: format::Clock::default(),
            failed: false,
        })
    }

    /// Appends bytes to the OS file cache. The ring slot can be reused after this returns;
    /// only a durable flush advances the durability barrier.
    pub fn append_buffered(&mut self, events: &[Event]) -> io::Result<()> {
        if self.failed {
            return Err(io::Error::other("journal is failed; reopen to recover"));
        }
        if events.is_empty() {
            return Ok(());
        }
        self.body_buf.clear();
        self.index_buf.clear();
        self.event_buf.clear();
        self.pending.clear();
        let mut sequence = self.sequence;
        for event in events {
            let key = (event.run, event.producer);
            validate_position(
                self.pending.get(&key).or_else(|| self.positions.get(&key)),
                event.local,
            )?;
            self.pending.insert(key, event.local);
            sequence = sequence
                .checked_add(1)
                .ok_or_else(|| corrupt("file sequence overflow"))?;
            let start = self.body_buf.len();
            let offset = self
                .offset
                .checked_add(start as u64)
                .ok_or_else(|| corrupt("file offset overflow"))?;
            if self.index.is_some() {
                self.clock.loguru(&mut self.body_buf, event, false)?;
                format::index_record(
                    &mut self.index_buf,
                    sequence,
                    event,
                    offset,
                    &self.body_buf[start..],
                );
            } else {
                format::jsonl(&mut self.body_buf, sequence, event, &mut self.event_buf)?;
            }
            if self.body_buf.len() - start > format::MAX_RECORD_BYTES {
                return Err(corrupt("record exceeds configured recovery limit"));
            }
        }

        // If either stream write fails, the journal must be reopened before appending again.
        self.failed = true;
        self.body.write_all(&self.body_buf)?;
        if let Some(index) = &mut self.index {
            index.write_all(&self.index_buf)?;
        }
        self.positions.extend(self.pending.drain());
        self.offset = self
            .offset
            .checked_add(self.body_buf.len() as u64)
            .ok_or_else(|| corrupt("file offset overflow"))?;
        self.sequence = sequence;
        self.failed = false;
        Ok(())
    }

    pub fn flush_durable(&self) -> io::Result<()> {
        sync(&self.body)?;
        if let Some(index) = &self.index {
            sync(index)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{Journal, validate_position};
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn producer_positions_must_be_strictly_continuous() {
        assert!(validate_position(None, 9).is_ok());
        assert!(validate_position(Some(&9), 10).is_ok());
        assert_eq!(
            validate_position(Some(&9), 9).unwrap_err().kind(),
            std::io::ErrorKind::InvalidData
        );
        assert_eq!(
            validate_position(Some(&9), 11).unwrap_err().kind(),
            std::io::ErrorKind::InvalidData
        );
    }

    #[test]
    fn output_file_handle_enforces_one_writer_and_releases_after_close() {
        for format in ["loguru", "jsonl"] {
            let nonce = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let path = std::env::temp_dir().join(format!(
                "pyv8c-log-lock-{}-{nonce}.{format}",
                std::process::id()
            ));
            let first = Journal::open(&path, format).unwrap();
            assert!(
                Journal::open(&path, format).is_err(),
                "a second writer opened the active {format} journal"
            );
            drop(first);
            let reopened = Journal::open(&path, format).unwrap();
            drop(reopened);
            std::fs::remove_file(&path).unwrap();
            if format == "loguru" {
                let mut index = path.as_os_str().to_os_string();
                index.push(".idx");
                std::fs::remove_file(std::path::PathBuf::from(index)).unwrap();
            }
        }
    }
}
