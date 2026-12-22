use serde::{Deserialize, Serialize};

/// Which commit a binary was built from. `sha` is "dev" when the build saw no git.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BuildInfo {
    pub sha: String,
    #[serde(default)]
    pub dirty: bool,
    #[serde(default)]
    pub built_at: String,
}

impl BuildInfo {
    pub const DEV: &'static str = "dev";

    pub fn new(sha: &str, dirty: bool, built_at: &str) -> Self {
        Self {
            sha: sha.to_owned(),
            dirty,
            built_at: built_at.to_owned(),
        }
    }

    pub fn short_sha(&self) -> &str {
        self.sha.get(..7).unwrap_or(&self.sha)
    }

    pub fn is_dev(&self) -> bool {
        self.sha == Self::DEV
    }

    /// `abc1234`, or `abc1234-dirty` for a build with uncommitted changes.
    pub fn label(&self) -> String {
        if self.dirty {
            format!("{}-dirty", self.short_sha())
        } else {
            self.short_sha().to_owned()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels() {
        let b = BuildInfo::new("0123456789abcdef", false, "2026-12-21T10:00:00Z");
        assert_eq!(b.short_sha(), "0123456");
        assert_eq!(b.label(), "0123456");
        assert_eq!(
            BuildInfo::new("0123456789", true, "").label(),
            "0123456-dirty"
        );
        assert_eq!(BuildInfo::new("dev", false, "").label(), "dev");
        assert!(BuildInfo::new("dev", false, "").is_dev());
    }
}
