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

/// `state` and `ack` with `all`, so that a quick FSD, HUMAN, FSD and every ack arrive.
pub fn subscription_groups() -> Vec<SubscriptionGroup> {
    vec![
        group(&[wire::STATE, wire::ACK], PERIODIC_FAST, true, false),
        group(&[wire::CLOCK, wire::MOTION], PERIODIC_FAST, false, false),
        group(
            &[wire::HELLO, wire::PATH, wire::AUTO_OPTIONS, wire::AUTO_SELECTED],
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
    fn every_robot_topic_once_at_its_period_and_never_the_command() {
        let groups = subscription_groups();
        let topics: Vec<&str> = groups.iter().flat_map(|g| g.topics.iter().map(String::as_str)).collect();
        for t in [
            wire::HELLO,
            wire::STATE,
            wire::CLOCK,
            wire::MOTION,
            wire::PATH,
            wire::AUTO_OPTIONS,
            wire::AUTO_SELECTED,
            wire::ACK,
        ] {
            assert_eq!(topics.iter().filter(|x| **x == t).count(), 1, "{t}");
        }
        assert!(!topics.contains(&wire::CMD));
        assert!(groups[0].options.all && groups[0].options.periodic == Some(0.02));
        assert!(groups[3].options.prefix);
        assert!(topics.iter().all(|t| t.starts_with("/dash/") || t.starts_with("/.schema/")));
    }
}
