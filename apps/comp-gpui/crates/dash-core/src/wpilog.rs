//! Reader for WPILib DataLog files (`.wpilog`, allwpilib `wpiutil/doc/datalog.adoc`, version 1.0).
//! A file cut off mid-record, as when a robot loses power, reads up to the last whole record.

use std::collections::HashMap;
use std::ops::Range;

use crate::nt::NtValue;

const MAGIC: &[u8] = b"WPILOG";
const CONTROL_START: u8 = 0;
const CONTROL_FINISH: u8 = 1;
const CONTROL_SET_METADATA: u8 = 2;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub id: u32,
    pub name: String,
    pub type_str: String,
    pub metadata: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Record {
    /// Index into [`WpiLog::entries`].
    pub entry: usize,
    pub timestamp_us: i64,
    payload: Range<usize>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReadError {
    NotAWpilog,
    UnsupportedVersion(u16),
}

impl std::fmt::Display for ReadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ReadError::NotAWpilog => f.write_str("not a WPILib data log"),
            ReadError::UnsupportedVersion(v) => {
                write!(
                    f,
                    "data log version {}.{} is not supported",
                    v >> 8,
                    v & 0xff
                )
            }
        }
    }
}

impl std::error::Error for ReadError {}

#[derive(Clone, Debug)]
pub struct WpiLog {
    bytes: Vec<u8>,
    pub version: u16,
    pub header: String,
    /// Every entry ever started, in order; an id the log reuses after a finish is a new entry.
    pub entries: Vec<Entry>,
    /// Data records in file order.
    pub records: Vec<Record>,
    /// The file ends inside a record.
    pub truncated: bool,
    /// Data records of an id that was not started, and malformed control records.
    pub skipped: usize,
}

struct Cursor<'a> {
    b: &'a [u8],
    at: usize,
}

impl Cursor<'_> {
    fn take(&mut self, n: usize) -> Option<Range<usize>> {
        let end = self.at.checked_add(n).filter(|&e| e <= self.b.len())?;
        let r = self.at..end;
        self.at = end;
        Some(r)
    }

    fn uint(&mut self, n: usize) -> Option<u64> {
        let r = self.take(n)?;
        Some(
            self.b[r]
                .iter()
                .rev()
                .fold(0u64, |v, &b| (v << 8) | u64::from(b)),
        )
    }

    fn u32(&mut self) -> Option<u32> {
        self.uint(4).map(|v| v as u32)
    }

    fn string(&mut self) -> Option<String> {
        let n = self.u32()? as usize;
        let r = self.take(n)?;
        Some(String::from_utf8_lossy(&self.b[r]).into_owned())
    }
}

impl WpiLog {
    pub fn read(path: &std::path::Path) -> std::io::Result<Self> {
        let bytes = std::fs::read(path)?;
        Self::parse(bytes).map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
    }

    pub fn parse(bytes: Vec<u8>) -> Result<Self, ReadError> {
        if bytes.len() < 12 || &bytes[..6] != MAGIC {
            return Err(ReadError::NotAWpilog);
        }
        let version = u16::from_le_bytes([bytes[6], bytes[7]]);
        if version >> 8 != 1 {
            return Err(ReadError::UnsupportedVersion(version));
        }
        let mut c = Cursor { b: &bytes, at: 8 };
        let header = c.string().ok_or(ReadError::NotAWpilog)?;
        let mut log = WpiLog {
            version,
            header,
            entries: Vec::new(),
            records: Vec::new(),
            truncated: false,
            skipped: 0,
            bytes: Vec::new(),
        };
        let mut open: HashMap<u32, usize> = HashMap::new();
        while c.at < bytes.len() {
            let Some((id, timestamp_us, payload)) = next_record(&mut c) else {
                log.truncated = true;
                break;
            };
            if id != 0 {
                match open.get(&id) {
                    Some(&entry) => log.records.push(Record {
                        entry,
                        timestamp_us,
                        payload,
                    }),
                    None => log.skipped += 1,
                }
                continue;
            }
            if log.control(&bytes, payload, &mut open).is_none() {
                log.skipped += 1;
            }
        }
        log.bytes = bytes;
        Ok(log)
    }

    fn control(
        &mut self,
        bytes: &[u8],
        payload: Range<usize>,
        open: &mut HashMap<u32, usize>,
    ) -> Option<()> {
        let mut c = Cursor {
            b: &bytes[..payload.end],
            at: payload.start,
        };
        let kind = c.uint(1)? as u8;
        let id = c.u32()?;
        match kind {
            CONTROL_START => {
                let name = c.string()?;
                let type_str = c.string()?;
                let metadata = c.string()?;
                if id == 0 {
                    return None;
                }
                open.insert(id, self.entries.len());
                self.entries.push(Entry {
                    id,
                    name,
                    type_str,
                    metadata,
                });
            }
            CONTROL_FINISH => {
                open.remove(&id)?;
            }
            CONTROL_SET_METADATA => {
                let metadata = c.string()?;
                self.entries[*open.get(&id)?].metadata = metadata;
            }
            _ => return None,
        }
        Some(())
    }

    pub fn payload(&self, r: &Record) -> &[u8] {
        &self.bytes[r.payload.clone()]
    }

    pub fn entry(&self, r: &Record) -> &Entry {
        &self.entries[r.entry]
    }

    pub fn find(&self, name: &str) -> Option<usize> {
        self.entries.iter().position(|e| e.name == name)
    }

    pub fn records_of(&self, entry: usize) -> impl Iterator<Item = &Record> {
        self.records.iter().filter(move |r| r.entry == entry)
    }

    pub fn value(&self, r: &Record) -> Option<NtValue> {
        decode(&self.entry(r).type_str, self.payload(r))
    }
}

/// Header bits 0-1: id length - 1, bits 2-3: payload size length - 1, bits 4-6: timestamp
/// length - 1, all little-endian.
fn next_record(c: &mut Cursor) -> Option<(u32, i64, Range<usize>)> {
    let h = c.uint(1)? as usize;
    let id = c.uint((h & 3) + 1)? as u32;
    let size = c.uint(((h >> 2) & 3) + 1)? as usize;
    let timestamp = c.uint(((h >> 4) & 7) + 1)? as i64;
    let payload = c.take(size)?;
    Some((id, timestamp, payload))
}

fn chunks<const N: usize, T>(b: &[u8], f: impl Fn([u8; N]) -> T) -> Option<Vec<T>> {
    (b.len() % N == 0).then(|| {
        b.chunks_exact(N)
            .map(|c| f(c.try_into().expect("chunk of N")))
            .collect()
    })
}

fn string_array(b: &[u8]) -> Option<Vec<String>> {
    let mut c = Cursor { b, at: 0 };
    let n = c.u32()? as usize;
    let mut out = Vec::with_capacity(n.min(b.len() / 4));
    for _ in 0..n {
        out.push(c.string()?);
    }
    Some(out)
}

/// A record's payload as the NT value it was: DataLog's `int64` is NT's `int`, floats widen to
/// doubles, and structs, schemas, `raw` and unknown types stay bytes.
pub fn decode(type_str: &str, b: &[u8]) -> Option<NtValue> {
    Some(match type_str {
        "boolean" => match b {
            [v] => NtValue::Bool(*v != 0),
            _ => return None,
        },
        "int64" => NtValue::Int(i64::from_le_bytes(b.try_into().ok()?)),
        "float" => NtValue::Double(f64::from(f32::from_le_bytes(b.try_into().ok()?))),
        "double" => NtValue::Double(f64::from_le_bytes(b.try_into().ok()?)),
        "string" | "json" => NtValue::String(String::from_utf8_lossy(b).into_owned()),
        "boolean[]" => NtValue::BoolArray(b.iter().map(|v| *v != 0).collect()),
        "int64[]" => NtValue::IntArray(chunks(b, i64::from_le_bytes)?),
        "float[]" => NtValue::DoubleArray(chunks(b, |c| f64::from(f32::from_le_bytes(c)))?),
        "double[]" => NtValue::DoubleArray(chunks(b, f64::from_le_bytes)?),
        "string[]" => NtValue::StringArray(string_array(b)?),
        _ => NtValue::Raw(b.to_vec()),
    })
}

/// The NT type string a DataLog type stands for.
pub fn nt_type(type_str: &str) -> &str {
    match type_str {
        "int64" => "int",
        "int64[]" => "int[]",
        t => t,
    }
}

/// Writes logs for tests and tools; the reader's inverse.
#[derive(Debug)]
pub struct Writer {
    out: Vec<u8>,
    next_id: u32,
}

impl Writer {
    pub fn new(header: &str) -> Self {
        let mut out = MAGIC.to_vec();
        out.extend_from_slice(&0x0100u16.to_le_bytes());
        out.extend_from_slice(&(header.len() as u32).to_le_bytes());
        out.extend_from_slice(header.as_bytes());
        Self { out, next_id: 1 }
    }

    pub fn start(&mut self, name: &str, type_str: &str, metadata: &str, timestamp_us: i64) -> u32 {
        let id = self.next_id;
        self.next_id += 1;
        let mut p = vec![CONTROL_START];
        p.extend_from_slice(&id.to_le_bytes());
        for s in [name, type_str, metadata] {
            p.extend_from_slice(&(s.len() as u32).to_le_bytes());
            p.extend_from_slice(s.as_bytes());
        }
        self.record(0, timestamp_us, &p);
        id
    }

    pub fn finish(&mut self, id: u32, timestamp_us: i64) {
        let mut p = vec![CONTROL_FINISH];
        p.extend_from_slice(&id.to_le_bytes());
        self.record(0, timestamp_us, &p);
    }

    pub fn record(&mut self, id: u32, timestamp_us: i64, payload: &[u8]) {
        let len = |v: u64, max: usize| (1..max).find(|&n| v >> (8 * n) == 0).unwrap_or(max);
        let (il, sl, tl) = (
            len(u64::from(id), 4),
            len(payload.len() as u64, 4),
            len(timestamp_us as u64, 8),
        );
        self.out
            .push(((il - 1) | ((sl - 1) << 2) | ((tl - 1) << 4)) as u8);
        self.out.extend_from_slice(&id.to_le_bytes()[..il]);
        self.out
            .extend_from_slice(&(payload.len() as u32).to_le_bytes()[..sl]);
        self.out
            .extend_from_slice(&(timestamp_us as u64).to_le_bytes()[..tl]);
        self.out.extend_from_slice(payload);
    }

    pub fn into_bytes(self) -> Vec<u8> {
        self.out
    }
}

pub fn encode_string_array(v: &[&str]) -> Vec<u8> {
    let mut out = (v.len() as u32).to_le_bytes().to_vec();
    for s in v {
        out.extend_from_slice(&(s.len() as u32).to_le_bytes());
        out.extend_from_slice(s.as_bytes());
    }
    out
}

pub fn encode_int_array(v: &[i64]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn small() -> Vec<u8> {
        let mut w = Writer::new("hdr");
        let a = w.start("NT:/dash/hello", "int64[]", "{}", 10);
        let b = w.start("NT:/dash/auto/options", "string[]", "{}", 11);
        let c = w.start("flag", "boolean", "", 12);
        w.record(a, 1_000, &encode_int_array(&[1, 0, 2026, 0, 77, 1]));
        w.record(b, 70_000, &encode_string_array(&["Left", "Right"]));
        w.record(c, 0x1_0000_0000, &[1]);
        w.record(99, 5, &[0]);
        w.finish(c, 0x1_0000_0001);
        w.record(c, 0x1_0000_0002, &[0]);
        let c2 = w.start("flag", "double", "", 0x1_0000_0003);
        w.record(c2, 0x1_0000_0004, &2.5f64.to_le_bytes());
        w.into_bytes()
    }

    #[test]
    fn reads_what_the_writer_wrote() {
        let log = WpiLog::parse(small()).unwrap();
        assert_eq!(log.header, "hdr");
        assert_eq!(log.version, 0x0100);
        assert!(!log.truncated);
        assert_eq!(
            log.skipped, 2,
            "an unknown id and a record after its finish"
        );
        let names: Vec<(&str, &str)> = log
            .entries
            .iter()
            .map(|e| (e.name.as_str(), e.type_str.as_str()))
            .collect();
        assert_eq!(
            names,
            [
                ("NT:/dash/hello", "int64[]"),
                ("NT:/dash/auto/options", "string[]"),
                ("flag", "boolean"),
                ("flag", "double")
            ]
        );
        let values: Vec<(i64, NtValue)> = log
            .records
            .iter()
            .map(|r| (r.timestamp_us, log.value(r).unwrap()))
            .collect();
        assert_eq!(
            values,
            [
                (1_000, NtValue::IntArray(vec![1, 0, 2026, 0, 77, 1])),
                (
                    70_000,
                    NtValue::StringArray(vec!["Left".into(), "Right".into()])
                ),
                (0x1_0000_0000, NtValue::Bool(true)),
                (0x1_0000_0004, NtValue::Double(2.5)),
            ]
        );
    }

    #[test]
    fn every_cut_reads_the_whole_records_before_it() {
        let bytes = small();
        let whole = WpiLog::parse(bytes.clone()).unwrap();
        let mut last = 0;
        for cut in 12..bytes.len() {
            let Ok(log) = WpiLog::parse(bytes[..cut].to_vec()) else {
                assert!(cut < 15, "a cut at {cut} lost the header");
                continue;
            };
            assert!(log.records.len() >= last, "records only grow with the file");
            assert_eq!(log.records[..], whole.records[..log.records.len()]);
            last = log.records.len();
        }
        assert_eq!(last, whole.records.len() - 1);
    }

    #[test]
    fn garbage_never_panics() {
        let bytes = small();
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        for _ in 0..2000 {
            let mut b = bytes.clone();
            for _ in 0..4 {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                let i = 12 + (seed as usize) % (b.len() - 12);
                b[i] = (seed >> 32) as u8;
            }
            if let Ok(log) = WpiLog::parse(b) {
                for r in &log.records {
                    let _ = log.value(r);
                }
            }
        }
    }

    #[test]
    fn refuses_other_files() {
        assert_eq!(
            WpiLog::parse(b"not a log at all".to_vec()).unwrap_err(),
            ReadError::NotAWpilog
        );
        let mut b = small();
        b[7] = 2;
        assert_eq!(
            WpiLog::parse(b).unwrap_err(),
            ReadError::UnsupportedVersion(0x0200)
        );
    }

    #[test]
    fn values_of_each_type() {
        assert_eq!(
            decode("float", &1.5f32.to_le_bytes()),
            Some(NtValue::Double(1.5))
        );
        assert_eq!(decode("int64", &[1, 0, 0]), None);
        assert_eq!(decode("int64[]", &[0; 12]), None);
        assert_eq!(decode("string[]", &[2, 0, 0, 0, 1, 0, 0, 0, b'a']), None);
        assert_eq!(
            decode("struct:DashState", &[3, 1]),
            Some(NtValue::Raw(vec![3, 1]))
        );
        assert_eq!(decode("json", b"{}"), Some(NtValue::String("{}".into())));
        assert_eq!(nt_type("int64[]"), "int[]");
        assert_eq!(nt_type("struct:DashMotion"), "struct:DashMotion");
    }
}
