//! Against PWRDrive's `dash_sim` on this machine: `cargo test -p dash-core --test live_sim --
//! --ignored --nocapture`. It reads every dash 1.1 topic, accepts a 1.2 hello, and sends one
//! `fsd.stance` with the stance the robot already has, so nothing in the simulation changes.

use std::time::{Duration, Instant};

use dash_core::dash::command::Commander;
use dash_core::dash::fsd::{CommandStatus, FsdCommandKind, FsdCommands};
use dash_core::dash::{DashModel, Link, wire};
use dash_core::nt::{self, Clock, topics};

const HOST: &str = "127.0.0.1";
const PORT: u16 = 5810;

struct Live {
    clock: Clock,
    nt: nt::NtService,
    model: DashModel,
}

impl Live {
    fn connect() -> Self {
        let clock = Clock::real();
        let nt = nt::spawn(clock.clone(), || {});
        nt.configure(HOST, PORT, 5.0);
        nt.set_subscriptions(topics::subscription_groups());
        nt.start();
        Self {
            clock,
            nt,
            model: DashModel::new(),
        }
    }

    fn pump(&mut self) {
        let now = self.clock.now_us();
        let pumped = self.nt.pump(now);
        self.model.step(now);
        for ready in pumped.connection {
            self.model.set_connected(ready);
        }
        if let Some(t) = pumped.subscribed_server_us {
            self.model.set_subscribed_at(t);
        }
        let offset = self.nt.offset_us();
        for v in pumped
            .values
            .iter()
            .filter(|v| v.name.starts_with("/dash/") || v.name.starts_with("/.schema/"))
        {
            let at = offset.map_or(now, |o| (v.server_ts + o).min(now));
            self.model
                .ingest_at(&v.name, &v.type_str, &v.value, at, v.server_ts);
        }
        for t in &pumped.unpublished {
            self.model.unpublish(&t.topic);
        }
    }

    fn run_until(&mut self, limit: Duration, mut done: impl FnMut(&DashModel) -> bool) -> bool {
        let start = Instant::now();
        while start.elapsed() < limit {
            self.pump();
            if done(&self.model) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        false
    }
}

#[test]
#[ignore = "needs PWRDrive's dash_sim on 127.0.0.1:5810"]
fn reads_dash_1_1_from_the_running_simulator() {
    assert_eq!(HOST, "127.0.0.1", "never anything but this machine");
    let mut live = Live::connect();
    let ready = live.run_until(Duration::from_secs(10), |m| {
        m.is_live() && m.hello().is_some() && m.fsd().is_some() && m.drive_state().is_some()
    });
    assert!(
        ready,
        "no live dash 1.1 robot: link {:?}, notices {:?}",
        live.model.link(),
        live.model.notices()
    );
    let m = &live.model;
    let hello = *m.hello().unwrap();
    println!("hello {hello:?}");
    println!("caps {:?}", m.caps());
    assert_eq!(hello.core_major, 1);
    assert!((1..=2).contains(&hello.core_minor), "{}", hello.core_minor);
    assert!(m.caps().fsd_cmd, "the simulator declares FSD_CMD");

    live.run_until(Duration::from_secs(3), |m| {
        m.robots_value().is_some() && m.path_meta().is_some()
    });
    let m = &live.model;
    println!("drive {:?}, link {:?}", m.drive_state(), m.link());
    println!("robot {:?}", m.robot());
    match m.robots_value() {
        Some(r) => println!("robots value: {} tracked", r.value.len()),
        None => println!("robots value: none published (perception not tracking)"),
    }
    let robots = m.robots();
    println!(
        "robots to draw: {} at opacity {}",
        robots.robots.len(),
        robots.opacity
    );
    for r in &robots.robots {
        println!("  {r:?}");
        assert_eq!(r.heading_rad.is_none(), r.wire.heading_2deg == -128);
        assert_ne!(r.id, 0);
    }
    println!("path meta {:?}", m.path_meta().map(|s| s.value));
    println!("path cues {:?}", m.path_cues());
    let fsd = m.fsd().unwrap();
    println!("fsd {fsd:?}");
    println!("notices {:?}", m.notices());
    assert_eq!(m.link(), Link::Live);

    let mut cmds = FsdCommands::new(Commander::from_time());
    let stance = fsd.stance;
    let avail = cmds.availability(&live.model, FsdCommandKind::Stance);
    println!(
        "stance availability {avail:?}, FSD available now {}",
        cmds.available(&live.model)
    );
    let now = live.clock.now_us();
    let nonce = cmds
        .fsd_stance_release(&mut live.nt, &live.model, stance, now)
        .expect("fsd.stance sent");
    println!(
        "sent fsd.stance {stance} with nonce {nonce} for boot {}",
        hello.boot_id
    );
    let answered = {
        let start = Instant::now();
        loop {
            live.pump();
            let now = live.clock.now_us();
            cmds.update(&live.model, now);
            let status = cmds.status(nonce).unwrap();
            if status != CommandStatus::Pending || start.elapsed() > Duration::from_secs(3) {
                break status;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    println!("fsd.stance answered {answered:?}");
    assert_eq!(answered, CommandStatus::Applied);
    assert_eq!(
        live.model.fsd().unwrap().stance,
        stance,
        "the echo is unchanged"
    );
    assert!(
        live.model
            .acks()
            .any(|a| a.nonce == nonce && a.result == wire::AckResult::Applied)
    );
}
