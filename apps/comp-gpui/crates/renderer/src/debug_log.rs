//! What the Direct3D 12 debug layer said, kept short enough to read: a bad call repeats its
//! message every frame.

use std::collections::HashMap;

const PRINTED_PER_ID: u32 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    Error,
    Warning,
    Other,
}

#[derive(Default)]
pub struct DebugLog {
    seen: HashMap<i32, u32>,
    errors: u32,
    warnings: u32,
}

impl DebugLog {
    /// Counts a message and returns the line to print for it, if it is not a repeat.
    pub fn record(&mut self, severity: Severity, id: i32, text: &str) -> Option<String> {
        let label = match severity {
            Severity::Error => {
                self.errors += 1;
                "ERROR"
            }
            Severity::Warning => {
                self.warnings += 1;
                "WARNING"
            }
            Severity::Other => return None,
        };
        let seen = self.seen.entry(id).or_default();
        *seen += 1;
        let more = match *seen {
            PRINTED_PER_ID => " (further ones like it are only counted)",
            n if n > PRINTED_PER_ID => return None,
            _ => "",
        };
        Some(format!("d3d12 {label} #{id}: {}{more}", text.trim_end()))
    }

    pub fn summary(&self, frames: u64) -> String {
        format!(
            "d3d12 debug layer: {frames} frames, {} errors, {} warnings",
            self.errors, self.warnings
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prints_a_repeated_message_three_times_and_counts_the_rest() {
        let mut log = DebugLog::default();
        let lines: Vec<_> = (0..10)
            .filter_map(|_| log.record(Severity::Error, 527, "RESOURCE_BARRIER mismatch\n"))
            .collect();
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[0], "d3d12 ERROR #527: RESOURCE_BARRIER mismatch");
        assert!(lines[2].ends_with("(further ones like it are only counted)"));
        assert!(log.record(Severity::Warning, 820, "clear value").is_some());
        assert_eq!(
            log.summary(1000),
            "d3d12 debug layer: 1000 frames, 10 errors, 1 warnings"
        );
    }

    #[test]
    fn leaves_out_chatter() {
        let mut log = DebugLog::default();
        assert_eq!(log.record(Severity::Other, 1, "Create ID3D12Fence"), None);
        assert_eq!(
            log.summary(0),
            "d3d12 debug layer: 0 frames, 0 errors, 0 warnings"
        );
    }
}
