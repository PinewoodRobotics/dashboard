//! The match timer, top left: plain m:ss, AI blue through the autonomous period, dim once stale
//! or over.

use dash_core::dash::ClockView;
use dash_core::dash::time_format::m_ss;
use dash_core::dash::wire::Period;
use gpui_kit::*;

use super::{AI_BLUE, DIM, INTER_M, MARGIN, soft_shadow};
use crate::theme::{INTER, WHITE, tabular, u, weight};

const TIMER_PX: f32 = 132.0;
const CAP: f32 = 1490.0 / 2048.0;
const DIGIT_EM: f32 = 1325.0 / 2048.0;
const COLON_EM: f32 = 550.0 / 2048.0;

fn color(clock: &ClockView, live: bool) -> Rgba {
    let over = !clock.running && clock.left_s <= 0.0;
    if !live || over {
        DIM
    } else if clock.period == Period::Auto {
        AI_BLUE
    } else {
        WHITE
    }
}

/// GPUI has no text shadow, so each glyph gets a blurred block behind it.
fn glyph_shadows(text: &str, cap_top: f32, rem: f32) -> Vec<Div> {
    let mut x = 0.0;
    text.chars()
        .map(|c| {
            let (advance, ink) = if c == ':' {
                (COLON_EM, 0.4)
            } else {
                (DIGIT_EM, 0.62)
            };
            let w = advance * TIMER_PX;
            let block = div()
                .absolute()
                .left(u(x + w * (1.0 - ink) / 2.0))
                .top(u(cap_top + 4.0))
                .w(u(w * ink))
                .h(u(CAP * TIMER_PX - 8.0))
                .rounded(u(16.))
                .shadow(vec![soft_shadow(rem, 2.0, 28.0, 0.6)]);
            x += w;
            block
        })
        .collect()
}

pub(super) fn render(clock: Option<ClockView>, live: bool, rem: f32) -> Option<Div> {
    let clock = clock?;
    let text = m_ss(clock.left_s);
    let line = (INTER_M.ascent + INTER_M.descent) * TIMER_PX;
    let cap_top = (INTER_M.ascent - CAP) * TIMER_PX;
    Some(
        div()
            .absolute()
            .left(u(MARGIN))
            .top(u(MARGIN - cap_top))
            .children(glyph_shadows(&text, cap_top, rem))
            .child(
                div()
                    .relative()
                    .font_family(INTER)
                    .font_weight(weight(600))
                    .font_features(tabular())
                    .text_size(u(TIMER_PX))
                    .line_height(u(line))
                    .text_color(color(&clock, live))
                    .whitespace_nowrap()
                    .child(text),
            ),
    )
}

#[cfg(test)]
mod tests {
    use dash_core::dash::ClockView;
    use dash_core::dash::wire::Period;

    use super::{AI_BLUE, DIM, color};
    use crate::theme::WHITE;

    #[test]
    fn the_timer_is_blue_in_auto_and_dim_once_stale_or_over() {
        let view = |period, left_s, running| ClockView {
            period,
            left_s,
            running,
            estimated: false,
        };
        assert_eq!(color(&view(Period::Teleop, 96.0, true), true), WHITE);
        assert_eq!(color(&view(Period::Auto, 8.0, true), true), AI_BLUE);
        assert_eq!(color(&view(Period::Auto, 8.0, true), false), DIM);
        assert_eq!(color(&view(Period::Teleop, 0.0, false), true), DIM);
        assert_eq!(
            color(&view(Period::Teleop, 40.0, false), true),
            WHITE,
            "a paused clock is not over"
        );
    }
}
