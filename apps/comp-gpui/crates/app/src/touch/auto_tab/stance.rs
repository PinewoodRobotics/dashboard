//! The FSD stance slider: dragging sends `fsd.stance` at most 5 Hz and the final value on release,
//! and it shows the robot's echo. Only for a robot with FSD commands.

use dash_core::dash::Trip;
use gpui_kit::*;

use crate::theme::{ZINC_400, u};
use crate::widgets::{Slider, label};

pub fn stance_text(stance: i8) -> String {
    match stance {
        0 => "Balanced".into(),
        s if s > 0 => format!("Offense {s}"),
        s => format!("Defense {}", -i16::from(s)),
    }
}

fn caption(trip: Trip, live: bool, enabled: bool) -> &'static str {
    if !live {
        "Last known, the robot is not connected"
    } else if !enabled {
        "Not in this drive state"
    } else {
        match trip {
            Trip::Errand => "Applies after the errand",
            Trip::GotoThenStop => "Stored for the next engage",
            _ => "Defense to offense",
        }
    }
}

fn to_stance(v: f32) -> i8 {
    v.round().clamp(-100.0, 100.0) as i8
}

pub fn render(key: u64, cx: &mut App) -> Option<impl IntoElement> {
    let fsd = crate::fsd::try_service(cx)?;
    let svc = fsd.read(cx);
    let view = svc.view(cx)?;
    let enabled = svc.stance_enabled(cx);
    let shown = svc.shown_stance(view.stance);
    let (drag, release) = (fsd.clone(), fsd);
    Some(
        div()
            .flex_none()
            .w_full()
            .flex()
            .flex_col()
            .gap(u(6.))
            .child(
                Slider::new(("fsd-stance", key), f32::from(shown))
                    .range(-100.0, 100.0)
                    .step(1.0)
                    .label("FSD stance")
                    .value_label(stance_text(shown))
                    .disabled(!enabled)
                    .on_change(move |v, _, cx| {
                        drag.update(cx, |s, cx| s.drag_stance(to_stance(v), cx));
                    })
                    .on_release(move |v, _, cx| {
                        release.update(cx, |s, cx| s.release_stance(to_stance(v), cx));
                    }),
            )
            .child(label(
                caption(view.trip, view.live, enabled),
                16.,
                400,
                ZINC_400,
            )),
    )
}

#[cfg(test)]
mod tests {
    use dash_core::dash::Trip;

    use super::{caption, stance_text, to_stance};

    #[test]
    fn the_stance_reads_as_a_side_and_a_strength() {
        assert_eq!(stance_text(0), "Balanced");
        assert_eq!(stance_text(60), "Offense 60");
        assert_eq!(stance_text(-100), "Defense 100");
        assert_eq!(to_stance(-100.4), -100);
        assert_eq!(to_stance(37.6), 38);
        assert_eq!(to_stance(250.0), 100);
    }

    #[test]
    fn the_caption_says_when_the_stance_applies() {
        assert_eq!(
            caption(Trip::Errand, true, true),
            "Applies after the errand"
        );
        assert_eq!(
            caption(Trip::GotoThenStop, true, true),
            "Stored for the next engage"
        );
        assert_eq!(
            caption(Trip::None, false, false),
            "Last known, the robot is not connected"
        );
        assert_eq!(caption(Trip::None, true, false), "Not in this drive state");
    }
}
