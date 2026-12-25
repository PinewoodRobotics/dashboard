use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// `manifest.json` on the rolling release, written by the workflow's release job.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Manifest {
    pub sha: String,
    #[serde(default)]
    pub short_sha: String,
    #[serde(default)]
    pub built_at: String,
    pub platforms: BTreeMap<String, Asset>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Asset {
    pub asset: String,
    pub size: u64,
    pub sha256: String,
}

impl Manifest {
    pub fn parse(text: &str) -> Result<Self, String> {
        let mut m: Manifest =
            serde_json::from_str(text).map_err(|e| format!("the update feed is not valid: {e}"))?;
        if m.sha.len() < 7 || !is_hex(&m.sha) {
            return Err(format!("the update feed has a bad commit {:?}", m.sha));
        }
        m.sha.make_ascii_lowercase();
        for (platform, a) in &mut m.platforms {
            a.sha256.make_ascii_lowercase();
            if a.sha256.len() != 64 || !is_hex(&a.sha256) {
                return Err(format!("the update feed has a bad checksum for {platform}"));
            }
            if !is_plain_file_name(&a.asset) {
                return Err(format!(
                    "the update feed has a bad file name for {platform}"
                ));
            }
            if a.size == 0 {
                return Err(format!(
                    "the update feed lists an empty file for {platform}"
                ));
            }
        }
        Ok(m)
    }

    pub fn asset_for(&self, platform: &str) -> Option<&Asset> {
        self.platforms.get(platform)
    }

    pub fn short(&self) -> &str {
        if self.short_sha.is_empty() {
            self.sha.get(..7).unwrap_or(&self.sha)
        } else {
            &self.short_sha
        }
    }
}

/// Assets sit next to the manifest on the release.
pub fn asset_url(feed_url: &str, asset: &str) -> String {
    match feed_url.rfind('/') {
        Some(slash) => format!("{}/{asset}", &feed_url[..slash]),
        None => asset.to_owned(),
    }
}

fn is_hex(s: &str) -> bool {
    s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn is_plain_file_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('.')
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.+".contains(&b))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"{
        "schema": 1,
        "sha": "0123456789ABCDEF0123456789abcdef01234567",
        "short_sha": "0123456",
        "built_at": "2026-12-21T10:00:00Z",
        "branch": "gpui-comp-dashboard",
        "platforms": {
            "macos-arm64": {"asset": "pwrup-dashboard-0.1.0-macos-arm64.zip", "size": 1234,
                "sha256": "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"},
            "windows-x64": {"asset": "pwrup-dashboard-0.1.0-windows-x64.zip", "size": 99,
                "sha256": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"}
        }
    }"#;

    #[test]
    fn parses_the_release_manifest() {
        let m = Manifest::parse(SAMPLE).unwrap();
        assert_eq!(m.sha, "0123456789abcdef0123456789abcdef01234567");
        assert_eq!(m.short(), "0123456");
        assert_eq!(m.built_at, "2026-12-21T10:00:00Z");
        let mac = m.asset_for("macos-arm64").unwrap();
        assert_eq!(mac.size, 1234);
        assert_eq!(mac.sha256, "a".repeat(64));
        assert_eq!(
            m.asset_for("windows-x64").unwrap().asset,
            "pwrup-dashboard-0.1.0-windows-x64.zip"
        );
        assert!(m.asset_for("windows-arm64").is_none());
    }

    #[test]
    fn picks_the_platform_of_the_build() {
        use super::super::{Os, platform_key};
        assert_eq!(platform_key(Os::MacOs, "aarch64"), Some("macos-arm64"));
        assert_eq!(platform_key(Os::Windows, "x86_64"), Some("windows-x64"));
        assert_eq!(platform_key(Os::Windows, "aarch64"), Some("windows-arm64"));
        assert_eq!(platform_key(Os::Other, "x86_64"), None);
        assert_eq!(platform_key(Os::Windows, "x86"), None);
    }

    #[test]
    fn refuses_a_bad_manifest() {
        let bad = |from: &str, to: &str| Manifest::parse(&SAMPLE.replace(from, to)).unwrap_err();
        assert!(bad("0123456789ABCDEF0123456789abcdef01234567", "nothex!").contains("commit"));
        assert!(bad(&"b".repeat(64), "bb").contains("checksum"));
        assert!(bad("pwrup-dashboard-0.1.0-windows-x64.zip", "../evil.zip").contains("file name"));
        assert!(bad("pwrup-dashboard-0.1.0-windows-x64.zip", "a/b.zip").contains("file name"));
        assert!(bad("\"size\": 99", "\"size\": 0").contains("empty"));
        assert!(Manifest::parse("not json").is_err());
        assert!(Manifest::parse("{\"sha\": \"0123456789\"}").is_err());
    }

    #[test]
    fn assets_are_beside_the_manifest() {
        assert_eq!(
            asset_url(crate::update::FEED_URL, "a.zip"),
            "https://github.com/PinewoodRobotics/dashboard/releases/download/comp-gpui-latest/a.zip"
        );
        assert_eq!(
            asset_url("http://127.0.0.1:9/feed/manifest.json", "b.zip"),
            "http://127.0.0.1:9/feed/b.zip"
        );
    }
}
