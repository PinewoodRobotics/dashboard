//! Just enough zip to unpack our own release zips (`ditto -c -k` on macOS, bsdtar on Windows):
//! stored and deflated entries, zip64 sizes, Unix modes. Links and encryption are refused.

use std::fs::{self, File};
use std::io::{self, BufReader, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use flate2::Crc;
use flate2::read::DeflateDecoder;

const EOCD: u32 = 0x0605_4b50;
const EOCD64_LOCATOR: u32 = 0x0706_4b50;
const EOCD64: u32 = 0x0606_4b50;
const CENTRAL: u32 = 0x0201_4b50;
const LOCAL: u32 = 0x0403_4b50;
const MAX_TOTAL: u64 = 8 << 30;
const MAX_CENTRAL: u64 = 64 << 20;

struct Entry {
    name: String,
    method: u16,
    flags: u16,
    crc: u32,
    compressed: u64,
    size: u64,
    offset: u64,
    mode: Option<u32>,
}

/// Unpacks `zip` into `dest` and returns how many files it wrote.
pub fn extract(zip: &Path, dest: &Path) -> Result<usize, String> {
    let file = File::open(zip).map_err(|e| format!("cannot open {}: {e}", zip.display()))?;
    let len = file.metadata().map_err(|e| e.to_string())?.len();
    let mut r = BufReader::new(file);
    let (entries, central_at) =
        central_directory(&mut r, len).map_err(|e| format!("the update zip is damaged: {e}"))?;
    fs::create_dir_all(dest).map_err(|e| format!("cannot create {}: {e}", dest.display()))?;
    let mut total = 0u64;
    let mut files = 0;
    for e in &entries {
        let Some(rel) = safe_path(&e.name)? else {
            continue;
        };
        let out = dest.join(&rel);
        let kind = e.mode.map_or(0, |m| m & 0o170_000);
        if kind == 0o120_000 {
            return Err(format!("the update zip holds a link at {}", e.name));
        }
        if e.name.ends_with('/') || kind == 0o040_000 {
            fs::create_dir_all(&out)
                .map_err(|err| format!("cannot create {}: {err}", out.display()))?;
            continue;
        }
        total += e.size;
        if total > MAX_TOTAL {
            return Err("the update zip unpacks to more than 8 GB".into());
        }
        if let Some(dir) = out.parent() {
            fs::create_dir_all(dir)
                .map_err(|err| format!("cannot create {}: {err}", dir.display()))?;
        }
        write_entry(&mut r, e, &out, central_at)
            .map_err(|err| format!("the update zip is damaged at {}: {err}", e.name))?;
        set_mode(&out, e.mode);
        files += 1;
    }
    Ok(files)
}

fn u16_at(b: &[u8], at: usize) -> io::Result<u16> {
    b.get(at..at + 2)
        .map(|s| u16::from_le_bytes([s[0], s[1]]))
        .ok_or_else(short)
}

fn u32_at(b: &[u8], at: usize) -> io::Result<u32> {
    b.get(at..at + 4)
        .map(|s| u32::from_le_bytes(s.try_into().unwrap()))
        .ok_or_else(short)
}

fn u64_at(b: &[u8], at: usize) -> io::Result<u64> {
    b.get(at..at + 8)
        .map(|s| u64::from_le_bytes(s.try_into().unwrap()))
        .ok_or_else(short)
}

fn short() -> io::Error {
    io::Error::new(io::ErrorKind::UnexpectedEof, "it ends early")
}

fn bad(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, what.to_owned())
}

fn read_at(r: &mut (impl Read + Seek), at: u64, len: usize) -> io::Result<Vec<u8>> {
    r.seek(SeekFrom::Start(at))?;
    let mut buf = vec![0; len];
    r.read_exact(&mut buf)?;
    Ok(buf)
}

fn central_directory(r: &mut (impl Read + Seek), len: u64) -> io::Result<(Vec<Entry>, u64)> {
    let tail_len = len.min(22 + 0xffff);
    let tail_at = len - tail_len;
    let tail = read_at(r, tail_at, tail_len as usize)?;
    let at = (0..tail.len().saturating_sub(21))
        .rev()
        .find(|&i| u32_at(&tail, i).ok() == Some(EOCD))
        .ok_or_else(|| bad("it has no end record, so it is cut off or not a zip"))?;
    let eocd_at = tail_at + at as u64;
    let eocd = &tail[at..];
    let mut count = u64::from(u16_at(eocd, 10)?);
    let mut size = u64::from(u32_at(eocd, 12)?);
    let mut offset = u64::from(u32_at(eocd, 16)?);
    if count == 0xffff || size == 0xffff_ffff || offset == 0xffff_ffff {
        let locator = read_at(r, eocd_at.checked_sub(20).ok_or_else(short)?, 20)?;
        if u32_at(&locator, 0)? != EOCD64_LOCATOR {
            return Err(bad("its zip64 end record is missing"));
        }
        let record = read_at(r, u64_at(&locator, 8)?, 56)?;
        if u32_at(&record, 0)? != EOCD64 {
            return Err(bad("its zip64 end record is damaged"));
        }
        count = u64_at(&record, 32)?;
        size = u64_at(&record, 40)?;
        offset = u64_at(&record, 48)?;
    }
    if size > MAX_CENTRAL || offset.checked_add(size).is_none_or(|end| end > eocd_at) {
        return Err(bad("its directory is out of bounds"));
    }
    let dir = read_at(r, offset, size as usize)?;
    let mut entries = Vec::with_capacity(count.min(100_000) as usize);
    let mut at = 0usize;
    for _ in 0..count {
        if u32_at(&dir, at)? != CENTRAL {
            return Err(bad("its directory is damaged"));
        }
        let made_by = u16_at(&dir, at + 4)?;
        let name_len = usize::from(u16_at(&dir, at + 28)?);
        let extra_len = usize::from(u16_at(&dir, at + 30)?);
        let comment_len = usize::from(u16_at(&dir, at + 32)?);
        let external = u32_at(&dir, at + 38)?;
        let name = dir.get(at + 46..at + 46 + name_len).ok_or_else(short)?;
        let extra = dir
            .get(at + 46 + name_len..at + 46 + name_len + extra_len)
            .ok_or_else(short)?;
        let mut e = Entry {
            name: String::from_utf8_lossy(name).into_owned(),
            method: u16_at(&dir, at + 10)?,
            flags: u16_at(&dir, at + 8)?,
            crc: u32_at(&dir, at + 16)?,
            compressed: u64::from(u32_at(&dir, at + 20)?),
            size: u64::from(u32_at(&dir, at + 24)?),
            offset: u64::from(u32_at(&dir, at + 42)?),
            mode: (made_by >> 8 == 3 && external >> 16 != 0).then_some(external >> 16),
        };
        zip64_sizes(&mut e, extra)?;
        entries.push(e);
        at += 46 + name_len + extra_len + comment_len;
    }
    Ok((entries, offset))
}

fn zip64_sizes(e: &mut Entry, mut extra: &[u8]) -> io::Result<()> {
    while extra.len() >= 4 {
        let id = u16_at(extra, 0)?;
        let len = usize::from(u16_at(extra, 2)?);
        let data = extra.get(4..4 + len).ok_or_else(short)?;
        if id == 1 {
            let mut at = 0;
            for field in [&mut e.size, &mut e.compressed, &mut e.offset] {
                if *field == 0xffff_ffff {
                    *field = u64_at(data, at)?;
                    at += 8;
                }
            }
        }
        extra = &extra[4 + len..];
    }
    Ok(())
}

/// `None` for entries to skip: macOS resource forks and the root itself.
fn safe_path(name: &str) -> Result<Option<PathBuf>, String> {
    if name.starts_with("__MACOSX/") {
        return Ok(None);
    }
    let refuse = || Err(format!("the update zip holds an unsafe path {name:?}"));
    if name.starts_with('/') || name.contains('\\') || name.contains('\0') {
        return refuse();
    }
    let mut path = PathBuf::new();
    for part in name.split('/') {
        match part {
            "" | "." => {}
            ".." => return refuse(),
            p if p.contains(':') => return refuse(),
            p => path.push(p),
        }
    }
    Ok((!path.as_os_str().is_empty()).then_some(path))
}

fn write_entry(r: &mut (impl Read + Seek), e: &Entry, out: &Path, data_end: u64) -> io::Result<()> {
    if e.flags & 1 != 0 {
        return Err(bad("it is encrypted"));
    }
    let local = read_at(r, e.offset, 30)?;
    if u32_at(&local, 0)? != LOCAL {
        return Err(bad("its file header is missing"));
    }
    let start = e.offset + 30 + u64::from(u16_at(&local, 26)?) + u64::from(u16_at(&local, 28)?);
    if start
        .checked_add(e.compressed)
        .is_none_or(|end| end > data_end)
    {
        return Err(bad("its data is out of bounds"));
    }
    r.seek(SeekFrom::Start(start))?;
    let raw = r.take(e.compressed);
    let mut data: Box<dyn Read + '_> = match e.method {
        0 => Box::new(raw),
        8 => Box::new(DeflateDecoder::new(raw)),
        m => return Err(bad(&format!("it uses compression method {m}"))),
    };
    let mut file = File::create(out)?;
    let mut crc = Crc::new();
    let mut buf = vec![0u8; 64 * 1024];
    let mut got = 0u64;
    loop {
        let n = data.read(&mut buf)?;
        if n == 0 {
            break;
        }
        got += n as u64;
        if got > e.size {
            return Err(bad("it is longer than its header says"));
        }
        crc.update(&buf[..n]);
        file.write_all(&buf[..n])?;
    }
    if got != e.size {
        return Err(short());
    }
    if crc.sum() != e.crc {
        return Err(bad("its checksum does not match"));
    }
    Ok(())
}

#[cfg(unix)]
fn set_mode(path: &Path, mode: Option<u32>) {
    use std::os::unix::fs::PermissionsExt as _;
    if let Some(mode) = mode.map(|m| m & 0o777).filter(|m| *m != 0) {
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(mode));
    }
}

#[cfg(not(unix))]
fn set_mode(_: &Path, _: Option<u32>) {}

#[cfg(test)]
pub(crate) mod testing {
    use std::io::Write as _;

    use flate2::Crc;
    use flate2::write::DeflateEncoder;

    pub struct File<'a> {
        pub name: &'a str,
        pub data: &'a [u8],
        pub mode: u32,
        pub deflate: bool,
    }

    pub fn file<'a>(name: &'a str, data: &'a [u8]) -> File<'a> {
        File {
            name,
            data,
            mode: 0o100_644,
            deflate: true,
        }
    }

    pub fn exe<'a>(name: &'a str, data: &'a [u8]) -> File<'a> {
        File {
            mode: 0o100_755,
            ..file(name, data)
        }
    }

    pub fn write(files: &[File]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut central = Vec::new();
        for f in files {
            let mut crc = Crc::new();
            crc.update(f.data);
            let body = if f.deflate {
                let mut enc = DeflateEncoder::new(Vec::new(), flate2::Compression::fast());
                enc.write_all(f.data).unwrap();
                enc.finish().unwrap()
            } else {
                f.data.to_vec()
            };
            let method: u16 = if f.deflate { 8 } else { 0 };
            let offset = out.len() as u32;
            let common = |v: &mut Vec<u8>| {
                v.extend(20u16.to_le_bytes());
                v.extend(0u16.to_le_bytes());
                v.extend(method.to_le_bytes());
                v.extend([0u8; 4]);
                v.extend(crc.sum().to_le_bytes());
                v.extend((body.len() as u32).to_le_bytes());
                v.extend((f.data.len() as u32).to_le_bytes());
                v.extend((f.name.len() as u16).to_le_bytes());
                v.extend(0u16.to_le_bytes());
            };
            out.extend(super::LOCAL.to_le_bytes());
            common(&mut out);
            out.extend(f.name.as_bytes());
            out.extend(&body);
            central.extend(super::CENTRAL.to_le_bytes());
            central.extend(((3u16 << 8) | 20).to_le_bytes());
            common(&mut central);
            central.extend([0u8; 6]);
            central.extend((f.mode << 16).to_le_bytes());
            central.extend(offset.to_le_bytes());
            central.extend(f.name.as_bytes());
        }
        let at = out.len() as u32;
        out.extend(&central);
        out.extend(super::EOCD.to_le_bytes());
        out.extend([0u8; 4]);
        out.extend((files.len() as u16).to_le_bytes());
        out.extend((files.len() as u16).to_le_bytes());
        out.extend((central.len() as u32).to_le_bytes());
        out.extend(at.to_le_bytes());
        out.extend(0u16.to_le_bytes());
        out
    }
}

#[cfg(test)]
mod tests {
    use super::testing::{self, File, exe, file};
    use super::*;
    use crate::settings::test_dir::TestDir;

    fn unzip(dir: &TestDir, bytes: &[u8]) -> Result<usize, String> {
        let zip = dir.path().join("in.zip");
        fs::write(&zip, bytes).unwrap();
        extract(&zip, &dir.path().join("out"))
    }

    #[test]
    fn unpacks_files_dirs_and_modes() {
        let dir = TestDir::new("unzip-ok");
        let big = b"model bytes ".repeat(50_000);
        let mut stored = file("A/README.txt", b"read me");
        stored.deflate = false;
        let zip = testing::write(&[
            exe("A/Contents/MacOS/comp-gpui", b"#!binary"),
            File {
                mode: 0o040_755,
                ..file("A/empty/", b"")
            },
            file("A/models/field.glb", &big),
            stored,
            file("__MACOSX/A/._comp-gpui", b"fork"),
        ]);
        assert_eq!(unzip(&dir, &zip).unwrap(), 3);
        let out = dir.path().join("out/A");
        assert_eq!(fs::read(out.join("models/field.glb")).unwrap(), big);
        assert_eq!(fs::read(out.join("README.txt")).unwrap(), b"read me");
        assert!(out.join("empty").is_dir());
        assert!(!dir.path().join("out/__MACOSX").exists());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = |p: &str| fs::metadata(out.join(p)).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode("Contents/MacOS/comp-gpui"), 0o755);
            assert_eq!(mode("models/field.glb"), 0o644);
        }
    }

    #[test]
    fn refuses_a_truncated_zip() {
        let dir = TestDir::new("unzip-truncated");
        let data = b"x".repeat(10_000);
        let zip = testing::write(&[file("a.bin", &data), file("b.bin", &data)]);
        for cut in [zip.len() - 1, zip.len() / 2, 10] {
            let err = unzip(&dir, &zip[..cut]).unwrap_err();
            assert!(err.contains("damaged"), "{cut}: {err}");
        }
        assert!(unzip(&dir, b"").is_err());
    }

    #[test]
    fn refuses_damaged_data() {
        let dir = TestDir::new("unzip-crc");
        let mut f = file("a.bin", b"payload payload payload");
        f.deflate = false;
        let mut zip = testing::write(&[f]);
        zip[30 + 5 + 3] ^= 0xff;
        let err = unzip(&dir, &zip).unwrap_err();
        assert!(err.contains("checksum"), "{err}");
    }

    #[test]
    fn refuses_unsafe_paths_and_links() {
        let dir = TestDir::new("unzip-unsafe");
        for name in ["../evil", "a/../../evil", "/abs", "c:/x", "a\\b"] {
            let err = unzip(&dir, &testing::write(&[file(name, b"x")])).unwrap_err();
            assert!(err.contains("unsafe"), "{name}: {err}");
        }
        let link = File {
            mode: 0o120_777,
            ..file("a/link", b"/etc/passwd")
        };
        assert!(
            unzip(&dir, &testing::write(&[link]))
                .unwrap_err()
                .contains("link")
        );
        assert!(!dir.path().join("evil").exists());
    }

    #[cfg(any(target_os = "macos", windows))]
    #[test]
    fn reads_zips_from_the_release_packers() {
        use std::process::Command;
        let dir = TestDir::new("unzip-packers");
        let src = dir.path().join("src");
        let app = src.join("PWRUP Dashboard");
        fs::create_dir_all(app.join("models")).unwrap();
        let big: Vec<u8> = (0..3_000_000u32).map(|i| (i * 7 % 251) as u8).collect();
        fs::write(app.join("models/field.glb"), &big).unwrap();
        fs::write(app.join("comp-gpui"), b"exe").unwrap();
        let zip = dir.path().join("packed.zip");
        let mut packers: Vec<Command> = Vec::new();
        #[cfg(target_os = "macos")]
        {
            let mut ditto = Command::new("ditto");
            ditto
                .args(["-c", "-k", "--sequesterRsrc"])
                .arg(&src)
                .arg(&zip);
            packers.push(ditto);
            let mut tar = Command::new("/usr/bin/tar");
            tar.args(["--format", "zip", "-c", "-f"])
                .arg(&zip)
                .arg("-C")
                .arg(&src)
                .arg("PWRUP Dashboard");
            packers.push(tar);
        }
        #[cfg(windows)]
        {
            let root = std::env::var_os("SystemRoot").unwrap();
            let mut tar = Command::new(Path::new(&root).join("System32/tar.exe"));
            tar.args(["--format", "zip", "-c", "-f"])
                .arg(&zip)
                .arg("-C")
                .arg(&src)
                .arg("PWRUP Dashboard");
            packers.push(tar);
        }
        for mut packer in packers {
            let _ = fs::remove_file(&zip);
            assert!(packer.status().unwrap().success(), "{packer:?}");
            let out = dir.path().join("out");
            let _ = fs::remove_dir_all(&out);
            assert_eq!(extract(&zip, &out).unwrap(), 2, "{packer:?}");
            assert_eq!(
                fs::read(out.join("PWRUP Dashboard/models/field.glb")).unwrap(),
                big
            );
            assert_eq!(
                fs::read(out.join("PWRUP Dashboard/comp-gpui")).unwrap(),
                b"exe"
            );
        }
    }
}
