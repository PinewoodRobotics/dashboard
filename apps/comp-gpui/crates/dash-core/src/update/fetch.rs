use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use sha2::{Digest, Sha256};

use super::USER_AGENT;
use super::manifest::{Asset, Manifest};

const MANIFEST_LIMIT: u64 = 1 << 20;

/// A blocking HTTPS client; call it off the UI thread.
pub struct Http {
    agent: ureq::Agent,
}

impl Default for Http {
    fn default() -> Self {
        Self::new()
    }
}

impl Http {
    pub fn new() -> Self {
        // ring, not ureq's default aws-lc-rs, which needs cmake and a C toolchain on every
        // CI runner; post-quantum key exchange does not matter for a public download.
        #[allow(deprecated)]
        let ring = Arc::new(rustls::crypto::ring::default_provider());
        let tls = ureq::tls::TlsConfig::builder()
            .unversioned_rustls_crypto_provider(ring)
            .build();
        let agent = ureq::Agent::config_builder()
            .tls_config(tls)
            .user_agent(USER_AGENT)
            .timeout_connect(Some(Duration::from_secs(10)))
            .timeout_recv_response(Some(Duration::from_secs(20)))
            .build()
            .new_agent();
        Self { agent }
    }

    pub fn manifest(&self, url: &str) -> Result<Manifest, String> {
        let mut response = self
            .agent
            .get(url)
            .config()
            .timeout_global(Some(Duration::from_secs(30)))
            .build()
            .call()
            .map_err(|e| http_error(url, e))?;
        let text = response
            .body_mut()
            .with_config()
            .limit(MANIFEST_LIMIT)
            .read_to_string()
            .map_err(|e| http_error(url, e))?;
        Manifest::parse(&text)
    }

    /// Downloads `asset` to `dest`, which is left only if its size and sha256 match.
    pub fn download(
        &self,
        url: &str,
        asset: &Asset,
        dest: &Path,
        progress: &mut dyn FnMut(u64, u64),
    ) -> Result<(), String> {
        let mut response = self.agent.get(url).call().map_err(|e| http_error(url, e))?;
        if let Some(len) = response.body().content_length()
            && len != asset.size
        {
            return Err(format!(
                "the server offers {len} bytes, the update feed says {}",
                asset.size
            ));
        }
        let reader = response
            .body_mut()
            .with_config()
            .limit(asset.size + 1)
            .reader();
        write_verified(reader, asset, dest, progress)
    }
}

fn http_error(url: &str, e: ureq::Error) -> String {
    match e {
        ureq::Error::StatusCode(code) => format!("{url} answered HTTP {code}"),
        ureq::Error::Io(e) => format!("network error: {e}"),
        e => format!("network error: {e}"),
    }
}

/// Streams `body` into `dest`, checking the size as it goes and the sha256 at the end. A
/// failed file is removed.
pub fn write_verified(
    body: impl Read,
    asset: &Asset,
    dest: &Path,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<(), String> {
    let result = stream(body, asset, dest, progress);
    if result.is_err() {
        let _ = fs::remove_file(dest);
    }
    result
}

fn stream(
    mut body: impl Read,
    asset: &Asset,
    dest: &Path,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<(), String> {
    if let Some(dir) = dest.parent() {
        fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    }
    let mut file =
        File::create(dest).map_err(|e| format!("cannot write {}: {e}", dest.display()))?;
    let mut hash = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    let mut got = 0u64;
    progress(0, asset.size);
    loop {
        let n = match body.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => {
                return Err(format!(
                    "the download stopped after {got} of {} bytes: {e}",
                    asset.size
                ));
            }
        };
        got += n as u64;
        if got > asset.size {
            return Err(format!(
                "the download is larger than the {} bytes the update feed lists",
                asset.size
            ));
        }
        hash.update(&buf[..n]);
        file.write_all(&buf[..n])
            .map_err(|e| format!("cannot write {}: {e}", dest.display()))?;
        progress(got, asset.size);
    }
    if got != asset.size {
        return Err(format!(
            "the download stopped after {got} of {} bytes",
            asset.size
        ));
    }
    file.sync_all()
        .map_err(|e| format!("cannot write {}: {e}", dest.display()))?;
    let digest = hex(&hash.finalize());
    if digest != asset.sha256 {
        return Err(format!(
            "the download is damaged: its sha256 is {digest}, the update feed says {}",
            asset.sha256
        ));
    }
    Ok(())
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes
        .iter()
        .fold(String::with_capacity(bytes.len() * 2), |mut s, b| {
            let _ = write!(s, "{b:02x}");
            s
        })
}

#[cfg(test)]
pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::test_dir::TestDir;

    fn asset(bytes: &[u8]) -> Asset {
        Asset {
            asset: "a.zip".into(),
            size: bytes.len() as u64,
            sha256: sha256_hex(bytes),
        }
    }

    #[test]
    fn keeps_a_matching_download() {
        let dir = TestDir::new("update-fetch-ok");
        let body = b"hello zip".repeat(10_000);
        let dest = dir.path().join("a.zip");
        let mut seen = Vec::new();
        write_verified(&body[..], &asset(&body), &dest, &mut |got, of| {
            seen.push((got, of))
        })
        .unwrap();
        assert_eq!(fs::read(&dest).unwrap(), body);
        assert_eq!(seen.first(), Some(&(0, body.len() as u64)));
        assert_eq!(seen.last(), Some(&(body.len() as u64, body.len() as u64)));
    }

    #[test]
    fn refuses_a_short_download() {
        let dir = TestDir::new("update-fetch-short");
        let body = b"0123456789";
        let dest = dir.path().join("a.zip");
        let err = write_verified(&body[..6], &asset(body), &dest, &mut |_, _| {}).unwrap_err();
        assert!(err.contains("stopped after 6 of 10"), "{err}");
        assert!(!dest.exists());
    }

    #[test]
    fn refuses_a_long_download() {
        let dir = TestDir::new("update-fetch-long");
        let dest = dir.path().join("a.zip");
        let err = write_verified(
            &b"0123456789xx"[..],
            &asset(b"0123456789"),
            &dest,
            &mut |_, _| {},
        )
        .unwrap_err();
        assert!(err.contains("larger"), "{err}");
        assert!(!dest.exists());
    }

    #[test]
    fn refuses_a_wrong_hash() {
        let dir = TestDir::new("update-fetch-hash");
        let dest = dir.path().join("a.zip");
        let mut a = asset(b"0123456789");
        a.sha256 = "0".repeat(64);
        let err = write_verified(&b"0123456789"[..], &a, &dest, &mut |_, _| {}).unwrap_err();
        assert!(err.contains("damaged"), "{err}");
        assert!(!dest.exists());
    }
}
