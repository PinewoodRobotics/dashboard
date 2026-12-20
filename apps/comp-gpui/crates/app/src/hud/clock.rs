//! The match period and the match timer, in the corner of the view.

use dash_core::dash::ClockView;
use dash_core::dash::time_format::mm_ss_cc;
use dash_core::dash::wire::Period;
use gpui_kit::*;

use super::{MONO_M, baseline_row, run};
use crate::theme::{BLACK, INTER, MONO, OUTLINE, WHITE, YELLOW, ZINC_300, alpha, u, weight};

const TIMER_PX: f32 = 76.0;
const TIMER_CS_PX: f32 = 40.0;
const DIM: Rgba = alpha(WHITE, 0.45);

fn period_text(clock: Option<&ClockView>) -> &'static str {
    match clock.map(|c| c.period) {
        Some(Period::Auto) => "Autonomous",
        Some(Period::Teleop) => "Teleop",
        Some(Period::None) | None => "No match clock",
    }
}

fn period_pill(clock: Option<&ClockView>, live: bool) -> impl IntoElement {
    div()
        .flex_none()
        .h(u(46.))
        .px(u(18.))
        .flex()
        .items_center()
        .rounded_full()
        .border(u(2.))
        .border_color(OUTLINE)
        .font_family(INTER)
        .font_weight(weight(600))
        .text_size(u(26.))
        .text_color(if live { ZINC_300 } else { DIM })
        .whitespace_nowrap()
        .child(period_text(clock))
}

pub(super) fn render(clock: Option<ClockView>, live: bool) -> impl IntoElement {
    let color = if live { WHITE } else { DIM };
    let timer = clock.as_ref().map(|c| {
        let (mmss, cc) = mm_ss_cc(c.left_s);
        baseline_row(vec![
            run(mmss, MONO, MONO_M, TIMER_PX, color),
            run(cc, MONO, MONO_M, TIMER_CS_PX, color),
        ])
        .0
    });
    let estimated = clock.as_ref().is_some_and(|c| c.estimated);
    div()
        .absolute()
        .left(u(28.))
        .top(u(28.))
        .flex()
        .flex_col()
        .items_start()
        .px(u(24.))
        .pt(u(22.))
        .pb(u(if timer.is_some() { 14. } else { 22. }))
        .rounded(u(24.))
        .bg(alpha(BLACK, 0.6))
        .child(
            div()
                .flex()
                .items_center()
                .gap(u(10.))
                .child(period_pill(clock.as_ref(), live))
                .children(estimated.then(|| {
                    div()
                        .font_weight(weight(500))
                        .text_size(u(20.))
                        .text_color(YELLOW)
                        .child("Estimated")
                })),
        )
        .children(timer)
}

#[cfg(test)]
mod tests {
    use dash_core::dash::ClockView;
    use dash_core::dash::wire::Period;

    use super::period_text;

    #[test]
    fn the_pill_names_the_period_or_says_there_is_no_clock() {
        let view = |period| ClockView {
            period,
            left_s: 12.0,
            running: true,
            estimated: false,
        };
        assert_eq!(period_text(Some(&view(Period::Auto))), "Autonomous");
        assert_eq!(period_text(Some(&view(Period::Teleop))), "Teleop");
        assert_eq!(period_text(None), "No match clock");
    }
}
