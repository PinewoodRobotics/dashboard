//! Reader for WPILib DataLog files (`.wpilog`, allwpilib `wpiutil/doc/datalog.adoc`, version 1.0).
//! A file cut off mid-record, as when a robot loses power, reads up to the last whole record.

use std::collections::HashMap;
use std::io::Read;
use std::ops::Range;

use crate::nt::NtValue;

const MAGIC: &[u8] = b"WPILOG";
const CONTROL_START: u8 = 0;
const CONTROL_FINISH: u8 = 1;
const CONTROL_SET_METADATA: u8 = 2;
const READ_CHUNK: usize = 256 * 1024;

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
        let mut records = Vec::new();
        let scanned = scan(&bytes[..], |_, r| {
            let start = r.offset as usize;
            records.push(Record {
                entry: r.entry,
                timestamp_us: r.timestamp_us,
                payload: start..start + r.payload.len(),
            });
        });
        let Summary {
            version,
            header,
            entries,
            truncated,
            skipped,
        } = scanned.map_err(|e| match e {
            ScanError::Read(e) => e,
            ScanError::Io(_) => unreachable!("reading from memory"),
        })?;
        Ok(Self {
            bytes,
            version,
            header,
            entries,
            records,
            truncated,
            skipped,
        })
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

#[derive(Debug)]
pub enum ScanError {
    Io(std::io::Error),
    Read(ReadError),
}

impl From<std::io::Error> for ScanError {
    fn from(e: std::io::Error) -> Self {
        ScanError::Io(e)
    }
}

impl From<ReadError> for ScanError {
    fn from(e: ReadError) -> Self {
        ScanError::Read(e)
    }
}

impl From<ScanError> for std::io::Error {
    fn from(e: ScanError) -> Self {
        match e {
            ScanError::Io(e) => e,
            ScanError::Read(e) => std::io::Error::new(std::io::ErrorKind::InvalidData, e),
        }
    }
}

/// A data record while its bytes are in memory.
#[derive(Clone, Copy, Debug)]
pub struct Scanned<'a> {
    pub entry: usize,
    pub timestamp_us: i64,
    pub payload: &'a [u8],
    /// Where the payload starts in the file.
    pub offset: u64,
}

/// All of a log but its data records, as in [`WpiLog`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Summary {
    pub version: u16,
    pub header: String,
    pub entries: Vec<Entry>,
    pub truncated: bool,
    pub skipped: usize,
}

/// Hands over each data record in file order, with the entries started so far, holding only a
/// part of the file in memory.
pub fn scan(
    reader: impl Read,
    on_record: impl FnMut(&[Entry], Scanned),
) -> Result<Summary, ScanError> {
    scan_in(reader, READ_CHUNK, on_record)
}

fn scan_in(
    reader: impl Read,
    chunk: usize,
    mut on_record: impl FnMut(&[Entry], Scanned),
) -> Result<Summary, ScanError> {
    let mut w = Window {
        reader,
        chunk,
        buf: Vec::new(),
        at: 0,
        dropped: 0,
        ended: false,
    };
    let version = w
        .next(|c| {
            let r = c.take(12)?;
            Some(<[u8; 12]>::try_from(&c.b[r]).expect("12 bytes"))
        })?
        .filter(|b| &b[..6] == MAGIC)
        .map(|b| u16::from_le_bytes([b[6], b[7]]))
        .ok_or(ReadError::NotAWpilog)?;
    if version >> 8 != 1 {
        return Err(ReadError::UnsupportedVersion(version).into());
    }
    w.at = 8;
    let header = w.next(|c| c.string())?.ok_or(ReadError::NotAWpilog)?;
    let mut entries = Entries::default();
    let mut skipped = 0;
    while let Some((id, timestamp_us, payload)) = w.next(next_record)? {
        if id == 0 {
            if entries.control(&w.buf, payload).is_none() {
                skipped += 1;
            }
            continue;
        }
        match entries.open.get(&id) {
            Some(&entry) => on_record(
                &entries.list,
                Scanned {
                    entry,
                    timestamp_us,
                    offset: w.dropped + payload.start as u64,
                    payload: &w.buf[payload],
                },
            ),
            None => skipped += 1,
        }
    }
    Ok(Summary {
        version,
        header,
        entries: entries.list,
        truncated: w.at < w.buf.len(),
        skipped,
    })
}

struct Window<R> {
    reader: R,
    chunk: usize,
    buf: Vec<u8>,
    at: usize,
    /// Bytes of the file before `buf`.
    dropped: u64,
    ended: bool,
}

impl<R: Read> Window<R> {
    /// Reads on until `f` has all it needs. `None` when the file ends first.
    fn next<T>(&mut self, f: impl Fn(&mut Cursor) -> Option<T>) -> std::io::Result<Option<T>> {
        loop {
            let mut c = Cursor {
                b: &self.buf,
                at: self.at,
            };
            if let Some(v) = f(&mut c) {
                self.at = c.at;
                return Ok(Some(v));
            }
            if self.ended {
                return Ok(None);
            }
            self.buf.drain(..self.at);
            self.dropped += self.at as u64;
            self.at = 0;
            let more = self
                .reader
                .by_ref()
                .take(self.chunk as u64)
                .read_to_end(&mut self.buf)?;
            self.ended = more == 0;
        }
    }
}

#[derive(Default)]
struct Entries {
    list: Vec<Entry>,
    open: HashMap<u32, usize>,
}

impl Entries {
    fn control(&mut self, bytes: &[u8], payload: Range<usize>) -> Option<()> {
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
                self.open.insert(id, self.list.len());
                self.list.push(Entry {
                    id,
                    name,
                    type_str,
                    metadata,
                });
            }
            CONTROL_FINISH => {
                if c.at != payload.end {
                    return None;
                }
                self.open.remove(&id)?;
            }
            CONTROL_SET_METADATA => {
                let metadata = c.string()?;
                self.list[*self.open.get(&id)?].metadata = metadata;
            }
            _ => return None,
        }
        Some(())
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
    (c.at == b.len()).then_some(out)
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
    fn small_reads_find_the_same_records() {
        let bytes = small();
        for cut in 0..=bytes.len() {
            let cut = &bytes[..cut];
            let whole = WpiLog::parse(cut.to_vec());
            for chunk in [1, 2, 7, 64] {
                let mut records = Vec::new();
                let scanned = scan_in(cut, chunk, |entries, r| {
                    assert!(r.entry < entries.len());
                    let start = r.offset as usize;
                    assert_eq!(r.payload, &cut[start..start + r.payload.len()]);
                    records.push(Record {
                        entry: r.entry,
                        timestamp_us: r.timestamp_us,
                        payload: start..start + r.payload.len(),
                    });
                });
                match (&whole, scanned) {
                    (Ok(log), Ok(s)) => {
                        assert_eq!(records, log.records);
                        assert_eq!(s.entries, log.entries);
                        assert_eq!((s.version, &s.header), (log.version, &log.header));
                        assert_eq!((s.truncated, s.skipped), (log.truncated, log.skipped));
                    }
                    (Err(a), Err(ScanError::Read(b))) => assert_eq!(*a, b),
                    (a, b) => panic!("{a:?} but {b:?} in reads of {chunk}"),
                }
            }
        }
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

    fn hex(s: &str) -> Vec<u8> {
        s.split_whitespace()
            .map(|b| u8::from_str_radix(b, 16).unwrap())
            .collect()
    }

    #[test]
    fn the_specs_example_bytes() {
        let bytes = [
            "57 50 49 4c 4f 47 00 01 00 00 00 00",
            "20 00 1a 40 42 0f 00 01 00 00 00 04 00 00 00 74 65 73 74 05 00 00 00 69 6e 74 36 34 00 00 00 00",
            "20 01 08 40 42 0f 03 00 00 00 00 00 00 00",
            "20 00 18 40 42 0f 02 01 00 00 00 0f 00 00 00 7b 22 73 6f 75 72 63 65 22 3a 22 4e 54 22 7d",
            "20 00 05 40 42 0f 01 01 00 00 00",
            "20 01 08 40 42 0f 04 00 00 00 00 00 00 00",
        ]
        .map(hex)
        .concat();
        let log = WpiLog::parse(bytes).unwrap();
        assert_eq!(log.header, "");
        assert_eq!(
            log.entries,
            [Entry {
                id: 1,
                name: "test".into(),
                type_str: "int64".into(),
                metadata: r#"{"source":"NT"}"#.into(),
            }]
        );
        let values: Vec<(i64, NtValue)> = log
            .records
            .iter()
            .map(|r| (r.timestamp_us, log.value(r).unwrap()))
            .collect();
        assert_eq!(values, [(1_000_000, NtValue::Int(3))]);
        assert_eq!(log.skipped, 1, "the value after the finish");
    }

    #[test]
    fn malformed_like_wpilibs_reader() {
        assert_eq!(
            decode("string[]", &[1, 0, 0, 0, 1, 0, 0, 0, b'a', 0]),
            None,
            "bytes past the last string"
        );
        assert_eq!(decode("string[]", &[]), None);
        assert_eq!(
            decode("string[]", &[0, 0, 0, 0]),
            Some(NtValue::StringArray(vec![]))
        );
        assert_eq!(decode("boolean", &[]), None);
        assert_eq!(decode("raw", &[]), Some(NtValue::Raw(vec![])));
        assert_eq!(decode("boolean[]", &[]), Some(NtValue::BoolArray(vec![])));

        let mut w = Writer::new("");
        let id = w.start("x", "boolean", "", 1);
        w.record(0, 2, &[CONTROL_FINISH, id as u8, 0, 0, 0, 0]);
        w.record(id, 3, &[1]);
        let log = WpiLog::parse(w.into_bytes()).unwrap();
        assert_eq!(log.skipped, 1, "a finish longer than 5 bytes");
        assert_eq!(log.records.len(), 1);
    }

    fn canonical(v: &NtValue) -> String {
        let f = |v: f64| format!("f{:016x}", v.to_bits());
        let s = |v: &str| format!("s{}", hex_of(v.as_bytes()));
        let list = |items: Vec<String>| format!("[{}]", items.join(","));
        match v {
            NtValue::Bool(b) => b.to_string(),
            NtValue::Int(i) => i.to_string(),
            NtValue::Double(d) => f(*d),
            NtValue::String(v) => s(v),
            NtValue::Raw(b) => format!("r{}", hex_of(b)),
            NtValue::BoolArray(v) => list(v.iter().map(bool::to_string).collect()),
            NtValue::IntArray(v) => list(v.iter().map(i64::to_string).collect()),
            NtValue::DoubleArray(v) => list(v.iter().map(|&d| f(d)).collect()),
            NtValue::StringArray(v) => list(v.iter().map(|v| s(v)).collect()),
        }
    }

    fn hex_of(b: &[u8]) -> String {
        b.iter().map(|b| format!("{b:02x}")).collect()
    }

    fn unhex(s: &str) -> String {
        let b = (0..s.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
            .collect();
        String::from_utf8(b).unwrap()
    }

    /// `tests/fixtures/make_pyntcore_wpilog.py` wrote the log with pyntcore's `DataLogWriter`
    /// and dumped it with WPILib's own `DataLogReader`.
    #[test]
    fn agrees_with_wpilibs_reader_on_a_pyntcore_log() {
        let log =
            WpiLog::parse(include_bytes!("../tests/fixtures/pyntcore.wpilog").to_vec()).unwrap();
        let mut entries: Vec<Entry> = Vec::new();
        let mut values = Vec::new();
        let mut header = String::new();
        for line in include_str!("../tests/fixtures/pyntcore.expected").lines() {
            let f: Vec<&str> = line.split(' ').collect();
            let id = || f[1].parse::<u32>().unwrap();
            match f[0] {
                "header" => header = unhex(f[1]),
                "start" => entries.push(Entry {
                    id: id(),
                    name: unhex(f[2]),
                    type_str: unhex(f[3]),
                    metadata: unhex(f[4]),
                }),
                "meta" => {
                    let e = entries.iter_mut().rev().find(|e| e.id == id()).unwrap();
                    e.metadata = unhex(f[2]);
                }
                "finish" => {}
                "value" => values.push((id(), f[2].parse::<i64>().unwrap(), f[3].to_owned())),
                other => panic!("{other}"),
            }
        }
        assert_eq!(log.header, header);
        assert!(!log.truncated);
        assert_eq!(log.skipped, 0);
        assert_eq!(log.entries, entries);
        let ours: Vec<(u32, i64, String)> = log
            .records
            .iter()
            .map(|r| {
                (
                    log.entry(r).id,
                    r.timestamp_us,
                    canonical(&log.value(r).unwrap()),
                )
            })
            .collect();
        assert_eq!(ours, values);
        assert!(
            log.entries
                .iter()
                .any(|e| e.name == "NT:/.schema/struct:Translation2d"
                    && e.type_str == "structschema")
        );
        assert!(
            log.entries
                .iter()
                .any(|e| e.type_str == "struct:Translation2d[]")
        );
    }
}
