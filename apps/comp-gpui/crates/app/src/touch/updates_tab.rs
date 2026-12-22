use std::time::{Duration, SystemTime, UNIX_EPOCH};

use chrono::{Local, TimeZone};
use dash_core::autos::freshness::{age_text, parse_unix};
use dash_core::update::{BuildInfo, Refused, UpdateState};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::TouchScreen;
use super::settings_tab::{Tone, header, info_box, page};
use crate::icons::lucide;
use crate::mock::MockData;
use crate::theme::{ACCENT, ERROR, HAIRLINE, PANEL, WHITE, YELLOW, ZINC_400, u};
use crate::updates::{self, Blocker};
use crate::widgets::{Button, ButtonStyle, label};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Action {
    #[default]
    Check,
    Download,
    Install,
    Rollback,
}

#[derive(Default)]
pub(super) struct UiState {
    last: Action,
    confirm_rollback: bool,
    refused: Option<String>,
    size: Option<u64>,
}

pub(super) fn ui_state(
    key: u64,
    window: &mut Window,
    cx: &mut Context<TouchScreen>,
) -> Entity<UiState> {
    window.use_keyed_state(("updates-ui", key), cx, |_, _| UiState::default())
}

fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

fn when_text(iso: &str, now: i64) -> String {
    let Some(t) = parse_unix(iso.strip_suffix('Z').unwrap_or(iso)) else {
        return if iso.is_empty() {
            "unknown".into()
        } else {
            iso.to_owned()
        };
    };
    let Some(local) = Local.timestamp_opt(t, 0).single() else {
        return iso.to_owned();
    };
    let at = local.format("%b %-d, %Y, %H:%M").to_string();
    if now + 60 < t {
        at
    } else if now - t < 60 {
        format!("{at} (just now)")
    } else {
        format!("{at} ({} ago)", age_text((now - t) as f64))
    }
}

fn size_text(bytes: u64) -> String {
    if bytes >= 1_000_000 {
        format!("{:.1} MB", bytes as f64 / 1e6)
    } else {
        format!("{} KB", bytes.div_ceil(1000))
    }
}

fn version_text(b: &BuildInfo) -> String {
    if b.is_dev() {
        "unknown (built without git)".into()
    } else if b.dirty {
        format!("{}, with uncommitted changes", b.short_sha())
    } else {
        b.short_sha().to_owned()
    }
}

fn short(sha: &str) -> &str {
    sha.get(..7).unwrap_or(sha)
}

fn sentence(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(first) => first.to_uppercase().chain(c).collect(),
        None => String::new(),
    }
}

fn refused_text(r: &Refused) -> String {
    match r {
        Refused::RobotActive => "Not while the robot is enabled or a match is running".into(),
        other => sentence(&other.to_string()),
    }
}

fn is_dev_reason(reason: &str) -> bool {
    reason == "dev build"
}

fn status(state: &UpdateState) -> (Tone, String) {
    match state {
        UpdateState::Idle => (Tone::Quiet, "Not checked yet".into()),
        UpdateState::Checking => (Tone::Quiet, "Checking for updates".into()),
        UpdateState::UpToDate => (Tone::Good, "Up to date".into()),
        UpdateState::Available { .. } => (Tone::Warn, "Update available".into()),
        UpdateState::Downloading { fraction } => (
            Tone::Quiet,
            format!("Downloading {}%", (fraction * 100.0).floor() as i32),
        ),
        UpdateState::Ready { .. } => (Tone::Good, "Ready to install".into()),
        UpdateState::Installing => (Tone::Quiet, "Restarting".into()),
        UpdateState::Failed { .. } => (Tone::Bad, "Update failed".into()),
        UpdateState::Unsupported { reason } if is_dev_reason(reason) => {
            (Tone::Quiet, "Development build".into())
        }
        UpdateState::Unsupported { .. } => (Tone::Quiet, "Updates unavailable".into()),
    }
}

fn busy(state: &UpdateState) -> bool {
    matches!(
        state,
        UpdateState::Checking | UpdateState::Downloading { .. } | UpdateState::Installing
    )
}

enum Mark {
    Icon(&'static str, Rgba),
    Spinner,
}

fn mark(id: impl Into<ElementId>, m: Mark) -> AnyElement {
    match m {
        Mark::Icon(name, color) => lucide(name, 32., color).into_any_element(),
        Mark::Spinner => lucide("loader-circle", 32., ZINC_400)
            .with_animation(
                id,
                Animation::new(Duration::from_millis(900)).repeat(),
                |svg, t| svg.with_transformation(Transformation::rotate(percentage(t))),
            )
            .into_any_element(),
    }
}

fn note(text: impl Into<SharedString>, color: Rgba) -> Div {
    label(text, 16., 400, color).line_height(u(24.))
}

fn headline(id: impl Into<ElementId>, m: Mark, title: &str, detail: Option<String>) -> Div {
    div()
        .flex()
        .items_start()
        .gap(u(20.))
        .child(div().flex_none().pt(u(2.)).child(mark(id, m)))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(u(4.))
                .child(label(title.to_owned(), 24., 600, WHITE).line_height(u(36.)))
                .when_some(detail, |d, t| d.child(note(t, ZINC_400))),
        )
}

fn blocked_text(b: Blocker, verb: &str) -> String {
    let until = match b {
        Blocker::RobotEnabled => "it is disabled",
        Blocker::MatchInProgress => "the match is over",
    };
    format!("{}. You can {verb} once {until}.", b.text())
}

fn blocked_note(b: Blocker, verb: &str) -> Div {
    div()
        .flex()
        .items_center()
        .gap(u(12.))
        .px(u(20.))
        .py(u(16.))
        .border(u(2.))
        .border_color(YELLOW)
        .child(lucide("lock", 24., YELLOW))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(note(blocked_text(b, verb), YELLOW)),
        )
}

fn progress(fraction: f32, size: Option<u64>) -> Div {
    let f = fraction.clamp(0.0, 1.0);
    let pct = (f * 100.0).floor() as i32;
    let text = match size {
        Some(total) => format!(
            "{pct}%, {} of {}",
            size_text((total as f64 * f as f64) as u64),
            size_text(total)
        ),
        None => format!("{pct}%"),
    };
    div()
        .flex()
        .flex_col()
        .gap(u(12.))
        .child(
            div()
                .h(u(16.))
                .w_full()
                .bg(PANEL)
                .child(div().h_full().w(relative(f)).bg(ACCENT)),
        )
        .child(note(text, ZINC_400))
}

fn refused_note(text: String) -> Div {
    div()
        .flex()
        .items_center()
        .gap(u(12.))
        .child(lucide("triangle-alert", 24., ERROR))
        .child(div().flex_1().min_w_0().child(note(text, ERROR)))
}

struct Tap {
    ui: Entity<UiState>,
    data: Entity<MockData>,
}

impl Tap {
    fn run(&self, action: Action, cx: &mut App) {
        let can_install = updates::install_blocker(self.data.read(cx)).is_none();
        let result = match action {
            Action::Check => updates::check(cx),
            Action::Download => updates::download(cx),
            Action::Install => updates::install_and_restart(can_install, cx),
            Action::Rollback => updates::rollback(can_install, cx),
        };
        self.ui.update(cx, |s, cx| {
            s.last = action;
            s.confirm_rollback = false;
            s.refused = result.err().map(|r| refused_text(&r));
            cx.notify();
        });
    }

    fn button(
        &self,
        id: (&'static str, u64),
        text: impl Into<SharedString>,
        style: ButtonStyle,
        action: Option<Action>,
    ) -> Button {
        let (ui, data) = (self.ui.clone(), self.data.clone());
        Button::new(id, text, style)
            .disabled(action.is_none())
            .on_tap(move |_, cx| {
                if let Some(action) = action {
                    Tap {
                        ui: ui.clone(),
                        data: data.clone(),
                    }
                    .run(action, cx);
                }
            })
    }

    fn confirm(&self, id: (&'static str, u64), text: &str, open: bool) -> Button {
        let ui = self.ui.clone();
        Button::new(id, text.to_owned(), ButtonStyle::Outline).on_tap(move |_, cx| {
            ui.update(cx, |s, cx| {
                s.confirm_rollback = open;
                s.refused = None;
                cx.notify();
            })
        })
    }
}

/// The primary action for each state, with what Retry repeats after a failure.
fn primary(
    state: &UpdateState,
    last: Action,
    blocked: bool,
) -> Option<(&'static str, Option<Action>)> {
    match state {
        UpdateState::Idle | UpdateState::UpToDate => Some(("Check now", Some(Action::Check))),
        UpdateState::Checking => Some(("Checking", None)),
        UpdateState::Available { .. } => Some(("Download", Some(Action::Download))),
        UpdateState::Downloading { .. } => Some(("Downloading", None)),
        UpdateState::Ready { .. } => {
            Some(("Install and restart", (!blocked).then_some(Action::Install)))
        }
        UpdateState::Installing => Some(("Restarting", None)),
        UpdateState::Failed { .. } => {
            let again = match last {
                Action::Install if blocked => None,
                Action::Rollback => Some(Action::Check),
                other => Some(other),
            };
            Some(("Retry", again))
        }
        UpdateState::Unsupported { .. } => None,
    }
}

fn latest_section(
    key: u64,
    state: &UpdateState,
    ui: &UiState,
    blocked: Option<Blocker>,
    tap: &Tap,
    now: i64,
) -> Vec<AnyElement> {
    let id = ("updates-mark", key);
    let mut out: Vec<AnyElement> = Vec::new();
    let head = match state {
        UpdateState::Idle => headline(
            id,
            Mark::Icon("refresh-cw", ZINC_400),
            "Not checked yet",
            Some("The dashboard only looks for updates when you tap Check now.".into()),
        ),
        UpdateState::Checking => headline(
            id,
            Mark::Spinner,
            "Checking for updates",
            Some("Reading the latest release.".into()),
        ),
        UpdateState::UpToDate => headline(
            id,
            Mark::Icon("circle-check", ACCENT),
            "Up to date",
            Some("This is the latest build.".into()),
        ),
        UpdateState::Available { .. } => headline(
            id,
            Mark::Icon("download", ACCENT),
            "Update available",
            Some("Downloading is safe at any time. Installing restarts the app.".into()),
        ),
        UpdateState::Downloading { .. } => headline(
            id,
            Mark::Spinner,
            "Downloading the update",
            Some("You can keep driving: nothing changes until you install.".into()),
        ),
        UpdateState::Ready { .. } => headline(
            id,
            Mark::Icon("circle-check", ACCENT),
            "Ready to install",
            Some("The app restarts into the new version. Settings are kept.".into()),
        ),
        UpdateState::Installing => headline(
            id,
            Mark::Spinner,
            "Installing",
            Some("The app restarts in a moment.".into()),
        ),
        UpdateState::Failed { message } => headline(
            id,
            Mark::Icon("circle-x", ERROR),
            "Update failed",
            Some(sentence(message)),
        ),
        UpdateState::Unsupported { reason } if is_dev_reason(reason) => headline(
            id,
            Mark::Icon("wrench", ZINC_400),
            "Updates are off in development builds",
            Some(
                "This copy was built on this computer. Only an installed release from CI \
                 checks for and installs updates."
                    .into(),
            ),
        ),
        UpdateState::Unsupported { reason } => headline(
            id,
            Mark::Icon("triangle-alert", YELLOW),
            "Updates are not available",
            Some(sentence(reason)),
        ),
    };
    out.push(head.into_any_element());

    match state {
        UpdateState::Available {
            sha,
            built_at,
            size,
        } => out.push(
            info_box(
                "New version",
                vec![
                    ("Version", short(sha).to_owned()),
                    ("Built", when_text(built_at, now)),
                    ("Download size", size_text(*size)),
                ],
            )
            .into_any_element(),
        ),
        UpdateState::Downloading { fraction } => {
            out.push(progress(*fraction, ui.size).into_any_element())
        }
        UpdateState::Ready { sha, built_at } => out.push(
            info_box(
                "New version",
                vec![
                    ("Version", short(sha).to_owned()),
                    ("Built", when_text(built_at, now)),
                ],
            )
            .into_any_element(),
        ),
        _ => {}
    }

    let installs = matches!(state, UpdateState::Ready { .. })
        || (matches!(state, UpdateState::Failed { .. }) && ui.last == Action::Install);
    if let (true, Some(b)) = (installs, blocked) {
        out.push(blocked_note(b, "install").into_any_element());
    }
    if let Some(text) = &ui.refused {
        out.push(refused_note(text.clone()).into_any_element());
    }
    if let Some((text, action)) = primary(state, ui.last, blocked.is_some()) {
        out.push(
            tap.button(("updates-primary", key), text, ButtonStyle::Primary, action)
                .into_any_element(),
        );
    }
    out
}

fn previous_section(
    key: u64,
    state: &UpdateState,
    ui: &UiState,
    blocked: Option<Blocker>,
    tap: &Tap,
    now: i64,
    cx: &App,
) -> Vec<AnyElement> {
    let previous = updates::previous_build(cx);
    let name = previous
        .as_ref()
        .map_or("the previous version".to_owned(), |b| b.label());
    let mut out: Vec<AnyElement> = Vec::new();
    let detail = match &previous {
        Some(b) if !b.built_at.is_empty() => format!(
            "The version that ran before the last update, built {}. Rolling back restarts the app.",
            when_text(&b.built_at, now)
        ),
        _ => "The version that ran before the last update. Rolling back restarts the app.".into(),
    };
    out.push(
        headline(
            ("updates-previous-mark", key),
            Mark::Icon("history", ZINC_400),
            &format!("Roll back to {name}"),
            Some(detail),
        )
        .into_any_element(),
    );
    if let Some(b) = blocked {
        out.push(blocked_note(b, "roll back").into_any_element());
    }
    let free = !busy(state) && blocked.is_none();
    if ui.confirm_rollback {
        out.push(
            div()
                .flex()
                .flex_col()
                .gap(u(16.))
                .p(u(20.))
                .border(u(2.))
                .border_color(HAIRLINE)
                .child(note(
                    format!("Restart the dashboard into {name} now?"),
                    WHITE,
                ))
                .child(
                    div()
                        .flex()
                        .gap(u(12.))
                        .child(div().flex_1().flex().flex_col().child(tap.confirm(
                            ("updates-rollback-cancel", key),
                            "Cancel",
                            false,
                        )))
                        .child(div().flex_1().flex().flex_col().child(tap.button(
                            ("updates-rollback-go", key),
                            "Roll back and restart",
                            ButtonStyle::Primary,
                            free.then_some(Action::Rollback),
                        ))),
                )
                .into_any_element(),
        );
    } else {
        let open = tap.confirm(
            ("updates-rollback", key),
            &format!("Roll back to {name}"),
            true,
        );
        out.push(open.disabled(!free).into_any_element());
    }
    out
}

pub(super) fn render(
    ts: &TouchScreen,
    key: u64,
    ui: Entity<UiState>,
    cx: &mut Context<TouchScreen>,
) -> Div {
    let data = ts.data.read(cx);
    let connected = data.nt_connected();
    let blocked = updates::install_blocker(data);
    let state = updates::state(cx);
    let has_previous = updates::has_previous(cx);
    ui.update(cx, |s, _| {
        if let UpdateState::Available { size, .. } = &state {
            s.size = Some(*size);
        }
        if !has_previous {
            s.confirm_rollback = false;
        }
    });
    let tap = Tap {
        ui: ui.clone(),
        data: ts.data.clone(),
    };
    let now = now_unix();
    let ui_now = ui.read(cx);
    let current = updates::current_build();

    let mut buttons: Vec<AnyElement> = Vec::new();
    let check_again = match state {
        UpdateState::Available { .. } | UpdateState::Ready { .. } => true,
        UpdateState::Failed { .. } => ui_now.last != Action::Check,
        _ => false,
    };
    if check_again {
        buttons.push(
            tap.button(
                ("updates-check", key),
                "Check now",
                ButtonStyle::Outline,
                Some(Action::Check),
            )
            .into_any_element(),
        );
    }

    let mut sections = vec![
        (
            "This version",
            vec![
                info_box(
                    "Running",
                    vec![
                        ("Version", version_text(&current)),
                        ("Built", when_text(&current.built_at, now)),
                        ("Channel", "Latest build, replaced on every push".into()),
                    ],
                )
                .into_any_element(),
            ],
        ),
        (
            "Latest version",
            latest_section(key, &state, ui_now, blocked, &tap, now),
        ),
    ];
    if has_previous {
        sections.push((
            "Previous version",
            previous_section(key, &state, ui_now, blocked, &tap, now, cx),
        ));
    }

    let (tone, text) = status(&state);
    page(
        ("updates-page", key),
        connected,
        header(Some((tone, text.into())), buttons),
        sections,
    )
}

#[cfg(test)]
mod tests {
    use chrono::{Local, TimeZone};
    use dash_core::autos::freshness::parse_unix;
    use dash_core::update::{BuildInfo, UpdateState};

    use super::{Action, blocked_text, primary, size_text, version_text, when_text};
    use crate::updates::Blocker;

    #[test]
    fn times_read_as_local_dates_with_their_age() {
        let iso = "2026-12-21T17:33:05Z";
        let at = parse_unix("2026-12-21T17:33:05").unwrap();
        let local = Local
            .timestamp_opt(at, 0)
            .unwrap()
            .format("%b %-d, %Y, %H:%M")
            .to_string();
        assert!(local.starts_with("Dec 2"), "{local}");
        assert_eq!(
            when_text(iso, at + 2 * 3600 + 5),
            format!("{local} (2 h ago)")
        );
        assert_eq!(when_text(iso, at + 10), format!("{local} (just now)"));
        assert_eq!(when_text(iso, at - 3600), local);
        assert_eq!(when_text("", at), "unknown");
        assert_eq!(when_text("soon", at), "soon");
    }

    #[test]
    fn blocked_installs_say_why() {
        assert_eq!(
            blocked_text(Blocker::RobotEnabled, "install"),
            "Robot is enabled. You can install once it is disabled."
        );
        assert_eq!(
            blocked_text(Blocker::MatchInProgress, "roll back"),
            "Match in progress. You can roll back once the match is over."
        );
    }

    #[test]
    fn sizes_and_versions() {
        assert_eq!(size_text(84_213_000), "84.2 MB");
        assert_eq!(size_text(1_500), "2 KB");
        assert_eq!(
            version_text(&BuildInfo::new("0123456789", false, "")),
            "0123456"
        );
        assert_eq!(
            version_text(&BuildInfo::new("0123456789", true, "")),
            "0123456, with uncommitted changes"
        );
    }

    #[test]
    fn one_primary_action_per_state() {
        let ready = UpdateState::Ready {
            sha: "abc".into(),
            built_at: String::new(),
        };
        assert_eq!(
            primary(&UpdateState::Idle, Action::Check, false),
            Some(("Check now", Some(Action::Check)))
        );
        assert_eq!(
            primary(&ready, Action::Download, false),
            Some(("Install and restart", Some(Action::Install)))
        );
        assert_eq!(
            primary(&ready, Action::Download, true),
            Some(("Install and restart", None))
        );
        let failed = UpdateState::Failed {
            message: "x".into(),
        };
        assert_eq!(
            primary(&failed, Action::Download, false),
            Some(("Retry", Some(Action::Download)))
        );
        assert_eq!(
            primary(&failed, Action::Rollback, false),
            Some(("Retry", Some(Action::Check)))
        );
        assert_eq!(
            primary(&failed, Action::Install, true),
            Some(("Retry", None))
        );
        assert_eq!(
            primary(
                &UpdateState::Unsupported {
                    reason: "dev build".into()
                },
                Action::Check,
                false
            ),
            None
        );
    }
}
