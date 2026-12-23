use super::Event;
use super::PositionMap;
use std::fs::{File, OpenOptions};
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use windows_sys::Win32::Foundation::HANDLE;
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, FILE_SHARE_READ, GetFileInformationByHandle,
};

const HEADER_BYTES: usize = 32;
const ENTRY_BYTES: usize = 52;
const MAGIC: &[u8; 8] = b"PYV8IDX1";
static TAIL_ID: AtomicU64 = AtomicU64::new(0);

fn corrupt(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

fn open_shared(path: &Path) -> io::Result<(File, bool)> {
    use std::os::windows::fs::OpenOptionsExt;
    match OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .share_mode(FILE_SHARE_READ)
        .open(path)
    {
        Ok(file) => Ok((file, true)),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => OpenOptions::new()
            .read(true)
            .write(true)
            .share_mode(FILE_SHARE_READ)
            .open(path)
            .map(|file| (file, false)),
        Err(error) => Err(error),
    }
}

fn open_existing_shared(path: &Path) -> io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    OpenOptions::new()
        .read(true)
        .write(true)
        .share_mode(FILE_SHARE_READ)
        .open(path)
}

fn create_shared_new(path: &Path) -> io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .share_mode(FILE_SHARE_READ)
        .open(path)
}

fn index_path(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(".idx");
    PathBuf::from(name)
}

fn identity(file: &File) -> io::Result<(u64, u64)> {
    use std::os::windows::io::AsRawHandle;
    let mut info = std::mem::MaybeUninit::<BY_HANDLE_FILE_INFORMATION>::zeroed();
    let ok =
        unsafe { GetFileInformationByHandle(file.as_raw_handle() as HANDLE, info.as_mut_ptr()) };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    let info = unsafe { info.assume_init() };
    let file_id = ((info.nFileIndexHigh as u64) << 32) | info.nFileIndexLow as u64;
    Ok((info.dwVolumeSerialNumber as u64, file_id))
}

fn header(volume: u64, file_id: u64) -> [u8; HEADER_BYTES] {
    let mut out = [0; HEADER_BYTES];
    out[..8].copy_from_slice(MAGIC);
    out[8..16].copy_from_slice(&volume.to_le_bytes());
    out[16..24].copy_from_slice(&file_id.to_le_bytes());
    out[24..28].copy_from_slice(&0u32.to_le_bytes());
    let checksum = crc32fast::hash(&out[..28]);
    out[28..32].copy_from_slice(&checksum.to_le_bytes());
    out
}

fn quarantine(path: &Path, suffix: &str, bytes: &[u8]) -> io::Result<()> {
    if bytes.is_empty() {
        return Ok(());
    }
    for _ in 0..1000 {
        let id = TAIL_ID.fetch_add(1, Ordering::Relaxed);
        let mut name = path.as_os_str().to_os_string();
        name.push(format!(".tail.{}.{}.{}", std::process::id(), id, suffix));
        let tail = PathBuf::from(name);
        let mut file = match OpenOptions::new().write(true).create_new(true).open(&tail) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        };
        file.write_all(bytes)?;
        file.sync_all()?;
        return Ok(());
    }
    Err(corrupt("could not allocate a unique recovery tail"))
}

fn quarantine_stream(path: &Path, suffix: &str, source: &mut File, length: u64) -> io::Result<()> {
    for _ in 0..1000 {
        let id = TAIL_ID.fetch_add(1, Ordering::Relaxed);
        let mut name = path.as_os_str().to_os_string();
        name.push(format!(".tail.{}.{}.{}", std::process::id(), id, suffix));
        let tail = PathBuf::from(name);
        let mut destination = match OpenOptions::new().write(true).create_new(true).open(&tail) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        };
        let mut remaining = length;
        let mut buffer = [0u8; 64 * 1024];
        while remaining != 0 {
            let take = remaining.min(buffer.len() as u64) as usize;
            source.read_exact(&mut buffer[..take])?;
            destination.write_all(&buffer[..take])?;
            remaining -= take as u64;
        }
        destination.sync_all()?;
        return Ok(());
    }
    Err(corrupt("could not allocate a unique recovery tail"))
}

fn recover_tail(path: &Path, file: &mut File, valid_len: u64, kind: &str) -> io::Result<()> {
    let len = file.metadata()?.len();
    if len <= valid_len {
        return Ok(());
    }
    file.seek(SeekFrom::Start(valid_len))?;
    quarantine_stream(path, kind, file, len - valid_len)?;
    file.set_len(valid_len)?;
    file.sync_all()
}

fn register(positions: &mut PositionMap, event: &Event) -> io::Result<()> {
    let key = (event.run, event.producer);
    if positions
        .get(&key)
        .is_some_and(|last| last.checked_add(1) != Some(event.local))
    {
        return Err(corrupt(
            "journal producer position is duplicated or discontinuous",
        ));
    }
    positions.insert(key, event.local);
    Ok(())
}

fn record_entry(
    bytes: &[u8],
    seq: u64,
    body: &mut File,
    expected_offset: u64,
    positions: &mut PositionMap,
) -> io::Result<u64> {
    let sequence = u64::from_le_bytes(bytes[..8].try_into().unwrap());
    let run = u64::from_le_bytes(bytes[8..16].try_into().unwrap());
    let producer64 = u64::from_le_bytes(bytes[16..24].try_into().unwrap());
    let local = u64::from_le_bytes(bytes[24..32].try_into().unwrap());
    let offset = u64::from_le_bytes(bytes[32..40].try_into().unwrap());
    let size = u32::from_le_bytes(bytes[40..44].try_into().unwrap()) as usize;
    let body_crc = u32::from_le_bytes(bytes[44..48].try_into().unwrap());
    let entry_crc = u32::from_le_bytes(bytes[48..52].try_into().unwrap());
    if sequence != seq
        || producer64 > u32::MAX as u64
        || offset != expected_offset
        || size == 0
        || size > super::format::MAX_RECORD_BYTES
        || crc32fast::hash(&bytes[..48]) != entry_crc
    {
        return Err(corrupt("invalid or non-contiguous log index entry"));
    }
    let mut text = vec![0; size];
    body.seek(SeekFrom::Start(offset))?;
    body.read_exact(&mut text)
        .map_err(|_| corrupt("indexed log body is truncated"))?;
    if text.last() != Some(&10) || crc32fast::hash(&text) != body_crc {
        return Err(corrupt("log body does not match its index entry"));
    }
    let event = Event {
        run,
        producer: producer64 as u32,
        local,
        ts_us: 0,
        level: String::new(),
        module: String::new(),
        function: String::new(),
        line: 0,
        name: String::new(),
        message: String::new(),
        fields: Default::default(),
    };
    register(positions, &event)?;
    expected_offset
        .checked_add(size as u64)
        .ok_or_else(|| corrupt("log body offset overflow"))
}

fn open_loguru(path: &Path, positions: &mut PositionMap) -> io::Result<(File, Option<File>, u64)> {
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        std::fs::create_dir_all(parent)?;
    }
    let (mut body, body_created) = open_shared(path)?;
    let body_len = body.metadata()?.len();
    let idx_path = index_path(path);
    let (mut index, index_created) = match open_existing_shared(&idx_path) {
        Ok(index) => (index, false),
        Err(error) if error.kind() == io::ErrorKind::NotFound && body_created && body_len == 0 => {
            (create_shared_new(&idx_path)?, true)
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Err(corrupt("Loguru index is missing for existing body"));
        }
        Err(error) => return Err(error),
    };
    let (volume, file_id) = identity(&body)?;
    let idx_len = index.metadata()?.len();
    let mut sequence = 0u64;
    let mut expected_body = 0u64;
    if index_created {
        if !body_created || body_len != 0 {
            return Err(corrupt("Loguru index is missing for existing body"));
        }
        index.write_all(&header(volume, file_id))?;
        index.sync_all()?;
    } else {
        if idx_len == 0 {
            return Err(corrupt("empty Loguru index"));
        }
        let mut got = [0; HEADER_BYTES];
        index.seek(SeekFrom::Start(0))?;
        index
            .read_exact(&mut got)
            .map_err(|_| corrupt("truncated Loguru index header"))?;
        if got != header(volume, file_id) {
            return Err(corrupt(
                "Loguru index belongs to another file or has an invalid header",
            ));
        }
        let records = idx_len - HEADER_BYTES as u64;
        let full = records / ENTRY_BYTES as u64;
        let mut raw = [0; ENTRY_BYTES];
        for _ in 0..full {
            index.read_exact(&mut raw)?;
            sequence = sequence
                .checked_add(1)
                .ok_or_else(|| corrupt("index sequence overflow"))?;
            expected_body = record_entry(&raw, sequence, &mut body, expected_body, positions)?;
        }
        let valid_index_len = HEADER_BYTES as u64 + full * ENTRY_BYTES as u64;
        let partial_index_len = idx_len - valid_index_len;
        if partial_index_len != 0 {
            index.seek(SeekFrom::Start(valid_index_len))?;
            let mut tail = vec![0; partial_index_len as usize];
            index.read_exact(&mut tail)?;
            quarantine(&idx_path, "idx", &tail)?;
        }
        if body.metadata()?.len() > expected_body {
            recover_tail(path, &mut body, expected_body, "log")?;
        }
        if partial_index_len != 0 {
            index.set_len(valid_index_len)?;
            index.sync_all()?;
        }
    }
    body.sync_all()?;
    index.sync_all()?;
    body.seek(SeekFrom::End(0))?;
    index.seek(SeekFrom::End(0))?;
    Ok((body, Some(index), sequence))
}

#[derive(serde::Deserialize)]
struct JsonRow {
    v: u32,
    seq: u64,
    event: Event,
    crc: u32,
}

fn validate_json_row(
    line: &[u8],
    expected_seq: u64,
    positions: &mut PositionMap,
) -> io::Result<()> {
    if line.last() != Some(&10) {
        return Err(corrupt("incomplete JSONL row"));
    }
    let row = &line[..line.len() - 1];
    let marker = row
        .windows(7)
        .rposition(|window| window == br#","crc":"#)
        .ok_or_else(|| corrupt("JSONL checksum field is missing"))?;
    let crc_start = marker + 7;
    if row.last() != Some(&b'}') {
        return Err(corrupt("invalid JSONL row suffix"));
    }
    let crc_text = std::str::from_utf8(&row[crc_start..row.len() - 1])
        .map_err(|_| corrupt("invalid JSONL checksum"))?;
    let stored_crc = crc_text
        .parse::<u32>()
        .map_err(|_| corrupt("invalid JSONL checksum"))?;
    if crc32fast::hash(&row[..marker]) != stored_crc {
        return Err(corrupt("JSONL checksum mismatch"));
    }
    let decoded: JsonRow =
        serde_json::from_slice(row).map_err(|_| corrupt("malformed JSONL row"))?;
    if decoded.v != 1 || decoded.seq != expected_seq || decoded.crc != stored_crc {
        return Err(corrupt("JSONL version or sequence mismatch"));
    }
    register(positions, &decoded.event)
}

fn open_jsonl(path: &Path, positions: &mut PositionMap) -> io::Result<(File, Option<File>, u64)> {
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        std::fs::create_dir_all(parent)?;
    }
    let (body, _) = open_shared(path)?;
    let mut reader = BufReader::new(body);
    let mut line = Vec::new();
    let mut offset = 0u64;
    let mut sequence = 0u64;
    let mut incomplete = false;
    loop {
        line.clear();
        let complete = read_limited_line(&mut reader, &mut line)?;
        if line.is_empty() {
            break;
        }
        if !complete {
            let mut prefix = Vec::new();
            prefix.extend_from_slice(br#"{"v":1,"seq":"#);
            prefix.extend_from_slice((sequence + 1).to_string().as_bytes());
            prefix.extend_from_slice(br#","event":"#);
            if !(prefix.starts_with(&line) || line.starts_with(&prefix)) {
                return Err(corrupt("unrecognized incomplete JSONL tail"));
            }
            incomplete = true;
            break;
        }
        sequence = sequence
            .checked_add(1)
            .ok_or_else(|| corrupt("JSONL sequence overflow"))?;
        validate_json_row(&line, sequence, positions)?;
        offset = offset
            .checked_add(line.len() as u64)
            .ok_or_else(|| corrupt("JSONL offset overflow"))?;
    }
    let mut body = reader.into_inner();
    if incomplete {
        recover_tail(path, &mut body, offset, "jsonl")?;
    }
    body.sync_all()?;
    body.seek(SeekFrom::End(0))?;
    Ok((body, None, sequence))
}

fn read_limited_line(reader: &mut BufReader<File>, line: &mut Vec<u8>) -> io::Result<bool> {
    loop {
        let buffer = reader.fill_buf()?;
        if buffer.is_empty() {
            return Ok(false);
        }
        let end = buffer
            .iter()
            .position(|byte| *byte == 10)
            .map_or(buffer.len(), |i| i + 1);
        if line
            .len()
            .checked_add(end)
            .is_none_or(|len| len > super::format::MAX_RECORD_BYTES)
        {
            return Err(corrupt("JSONL row exceeds recovery limit"));
        }
        let complete = buffer.get(end - 1) == Some(&10);
        line.extend_from_slice(&buffer[..end]);
        reader.consume(end);
        if complete {
            return Ok(true);
        }
    }
}

pub(super) fn open(
    path: &Path,
    loguru: bool,
    positions: &mut PositionMap,
) -> io::Result<(File, Option<File>, u64)> {
    if loguru {
        open_loguru(path, positions)
    } else {
        open_jsonl(path, positions)
    }
}
