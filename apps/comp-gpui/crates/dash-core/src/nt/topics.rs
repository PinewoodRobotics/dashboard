//! What the dashboard subscribes to: the `/dash` topics at the periods of section 4 and the
//! schemas of their structs.

use super::protocol::SubOptions;
use crate::dash::wire;

pub const PERIODIC_FAST: f64 = 0.02;
pub const PERIODIC_DEFAULT: f64 = 0.1;

#[derive(Clone, Debug, PartialEq)]
pub struct SubscriptionGroup {
    pub topics: Vec<String>,
    pub options: SubOptions,
}

fn group(topics: &[&str], periodic: f64, all: bool, prefix: bool) -> SubscriptionGroup {
    SubscriptionGroup {
        topics: topics.iter().map(|t| t.to_string()).collect(),
        options: SubOptions {
            periodic: Some(periodic),
            all,
            prefix,
            ..Default::default()
        },
    }
}

/// `state`, `fsd`, `fsd/refusal` and `ack` with `all`, so that a quick FSD, HUMAN, FSD, every FSD
/// transition, every refusal and every ack arrive. `cmd`, the commands of every dashboard, only for
/// their timestamps ([`super::service::NtService::newest_cmd_us`]). `path` and its meta with `all` in one group, so
/// that a latched safety code in a meta overtaken within one window is still seen and both halves
/// of a pair come together.
pub fn subscription_groups() -> Vec<SubscriptionGroup> {
    vec![
        group(
            &[wire::STATE, wire::FSD, wire::FSD_REFUSAL, wire::ACK, wire::CMD],
            PERIODIC_FAST,
            true,
            false,
        ),
        group(&[wire::CLOCK, wire::MOTION], PERIODIC_FAST, false, false),
        group(
            &[wire::PATH, wire::PATH_META],
            PERIODIC_DEFAULT,
            true,
            false,
        ),
        group(
            &[
                wire::HELLO,
                wire::ROBOTS,
                wire::FUEL,
                wire::AUTO_OPTIONS,
                wire::AUTO_SELECTED,
            ],
            PERIODIC_DEFAULT,
            false,
            false,
        ),
        group(&[wire::SCHEMA_PREFIX], PERIODIC_DEFAULT, false, true),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_topic_once_at_its_period() {
        let groups = subscription_groups();
        let topics: Vec<&str> = groups
            .iter()
            .flat_map(|g| g.topics.iter().map(String::as_str))
            .collect();
        for t in [
            wire::HELLO,
            wire::STATE,
            wire::CLOCK,
            wire::MOTION,
            wire::PATH,
            wire::PATH_META,
            wire::ROBOTS,
            wire::FUEL,
            wire::FSD,
            wire::FSD_REFUSAL,
            wire::AUTO_OPTIONS,
            wire::AUTO_SELECTED,
            wire::ACK,
            wire::CMD,
        ] {
            assert_eq!(topics.iter().filter(|x| **x == t).count(), 1, "{t}");
        }
        assert!(groups[0].options.all && groups[0].options.periodic == Some(0.02));
        assert!(groups[0].topics.contains(&wire::FSD.to_owned()));
        assert!(groups[0].topics.contains(&wire::FSD_REFUSAL.to_owned()));
        assert!(groups[2].options.all && groups[2].options.periodic == Some(0.1));
        assert_eq!(groups[2].topics, [wire::PATH, wire::PATH_META]);
        assert!(
            !groups[3].options.all,
            "robots and fuel keep only the newest per window"
        );
        assert!(groups[4].options.prefix);
        assert!(
            topics
                .iter()
                .all(|t| t.starts_with("/dash/") || t.starts_with("/.schema/"))
        );
    }
}
