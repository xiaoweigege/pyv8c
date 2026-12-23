use super::Event;
use chrono::{Local, TimeZone, Utc};
use std::io::{self, Write};

pub(super) const MAX_RECORD_BYTES: usize = 16 * 1024 * 1024;

#[derive(Default)]
pub(in crate::logging) struct Clock {
    seconds: Option<u64>,
    prefix: String,
}

impl Clock {
    pub(in crate::logging) fn loguru(
        &mut self,
        out: &mut Vec<u8>,
        event: &Event,
        color: bool,
    ) -> io::Result<()> {
        let seconds = event.ts_us / 1_000_000;
        if self.seconds != Some(seconds) {
            let utc = Utc
                .timestamp_opt(seconds as i64, 0)
                .single()
                .ok_or_else(|| {
                    io::Error::new(io::ErrorKind::InvalidData, "timestamp out of range")
                })?;
            self.prefix = utc
                .with_timezone(&Local)
                .format("%Y-%m-%d %H:%M:%S")
                .to_string();
            self.seconds = Some(seconds);
        }
        let level = if color {
            out.extend_from_slice(b"\x1b[32m");
            match event.level.as_str() {
                "TRACE" => "\x1b[36;1m",
                "DEBUG" => "\x1b[34;1m",
                "SUCCESS" => "\x1b[32;1m",
                "CRITICAL" => "\x1b[41;37;1m",
                "WARNING" => "\x1b[33;1m",
                "ERROR" => "\x1b[31;1m",
                _ => "\x1b[1m",
            }
        } else {
            ""
        };
        out.extend_from_slice(self.prefix.as_bytes());
        let millis = (event.ts_us % 1_000_000) / 1_000;
        if color {
            write!(
                out,
                ".{millis:03}\x1b[0m | {level}{:<8}\x1b[0m | \x1b[36m",
                event.level
            )?;
        } else {
            write!(out, ".{millis:03} | {:<8} | ", event.level)?;
        }
        write_module(out, &event.module);
        if event.line == 0 {
            write!(out, ":{}:-", event.function)?;
        } else {
            write!(out, ":{}:{}", event.function, event.line)?;
        }
        if color {
            write!(out, "\x1b[0m - {level}")?;
        } else {
            out.extend_from_slice(b" - ");
        }
        if event.message.is_empty() {
            out.extend_from_slice(event.name.as_bytes());
        } else {
            out.extend_from_slice(event.message.as_bytes());
        }
        for (key, value) in &event.fields {
            out.push(b' ');
            out.extend_from_slice(key.as_bytes());
            out.push(b'=');
            serde_json::to_writer(&mut *out, value)?;
        }
        if color {
            out.extend_from_slice(b"\x1b[0m");
        }
        out.push(10);
        Ok(())
    }
}

fn write_module(out: &mut Vec<u8>, module: &str) {
    let mut remaining = module;
    while let Some(index) = remaining.find("::") {
        out.extend_from_slice(&remaining.as_bytes()[..index]);
        out.push(b'.');
        remaining = &remaining[index + 2..];
    }
    out.extend_from_slice(remaining.as_bytes());
}

pub(super) fn jsonl(
    out: &mut Vec<u8>,
    sequence: u64,
    event: &Event,
    event_json: &mut Vec<u8>,
) -> io::Result<()> {
    let start = out.len();
    event_json.clear();
    serde_json::to_writer(&mut *event_json, event)?;
    out.extend_from_slice(br#"{"v":1,"seq":"#);
    out.extend_from_slice(sequence.to_string().as_bytes());
    out.extend_from_slice(br#","event":"#);
    out.extend_from_slice(event_json);
    let crc = crc32fast::hash(&out[start..]);
    out.extend_from_slice(br#","crc":"#);
    out.extend_from_slice(crc.to_string().as_bytes());
    out.extend_from_slice(&[b'}', 10]);
    Ok(())
}

pub(super) fn index_record(
    out: &mut Vec<u8>,
    sequence: u64,
    event: &Event,
    offset: u64,
    text: &[u8],
) {
    let start = out.len();
    out.extend_from_slice(&sequence.to_le_bytes());
    out.extend_from_slice(&event.run.to_le_bytes());
    out.extend_from_slice(&(event.producer as u64).to_le_bytes());
    out.extend_from_slice(&event.local.to_le_bytes());
    out.extend_from_slice(&offset.to_le_bytes());
    out.extend_from_slice(&(text.len() as u32).to_le_bytes());
    out.extend_from_slice(&crc32fast::hash(text).to_le_bytes());
    debug_assert_eq!(out.len() - start, 48);
    out.extend_from_slice(&crc32fast::hash(&out[start..]).to_le_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn sample() -> Event {
        Event {
            run: 1,
            producer: 2,
            local: 3,
            ts_us: 1_735_000_000_007_000,
            level: "INFO".into(),
            module: "pyv8c.network".into(),
            function: "request".into(),
            line: 86,
            name: "pyv8c.network".into(),
            message: "开始加载".into(),
            fields: BTreeMap::from([
                ("count".into(), serde_json::json!(3)),
                ("language".into(), serde_json::json!("zh-CN")),
            ]),
        }
    }

    #[test]
    fn jsonl_checksum_and_event_payload_are_replayable() {
        let event = sample();
        let mut row = Vec::new();
        jsonl(&mut row, 9, &event, &mut Vec::new()).unwrap();
        assert!(row.ends_with(&[b'}', 10]));
        let marker = row
            .windows(7)
            .rposition(|window| window == br#","crc":"#)
            .unwrap();
        let crc_text = std::str::from_utf8(&row[marker + 7..row.len() - 2]).unwrap();
        assert_eq!(
            crc_text.parse::<u32>().unwrap(),
            crc32fast::hash(&row[..marker])
        );
        let decoded: serde_json::Value = serde_json::from_slice(&row).unwrap();
        assert_eq!(decoded["event"]["message"], "开始加载");
        assert_eq!(decoded["event"]["fields"]["count"], 3);
    }

    #[test]
    fn index_record_is_fixed_width_and_checksummed() {
        let mut bytes = Vec::new();
        index_record(&mut bytes, 9, &sample(), 42, b"body");
        assert_eq!(bytes.len(), 52);
        assert_eq!(
            u32::from_le_bytes(bytes[48..52].try_into().unwrap()),
            crc32fast::hash(&bytes[..48])
        );
    }

    #[test]
    fn loguru_text_uses_source_coordinates_and_json_fields() {
        let mut event = sample();
        event.module = "pyv8c::network".into();
        event.message.clear();
        event.name = "network.response".into();
        let mut text = Vec::new();
        Clock::default().loguru(&mut text, &event, false).unwrap();
        let text = String::from_utf8(text).unwrap();
        assert!(text.contains(
            r##" | INFO     | pyv8c.network:request:86 - network.response count=3 language="zh-CN""##
        ));
        assert_eq!(text.as_bytes().last(), Some(&10));
    }
}
