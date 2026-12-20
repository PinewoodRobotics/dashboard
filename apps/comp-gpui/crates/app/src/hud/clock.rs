//! The match phase, the match timer and the shift countdown, in the corner of the view.

use dash_core::match_model::time_format::{mm_ss_cc, nn_dd};
use dash_core::match_model::{Header, MatchModel, Phase};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::{INTER_M, MONO_M, aim_icon, baseline_row, run, symbol_runs};
use crate::theme::{
    ACCENT, BLACK, INTER, MONO, OUTLINE, PURPLE, WHITE, YELLOW, ZINC_300, alpha, u, weight,
};

const TIMER_PX: f32 = 76.0;
const TIMER_CS_PX: f32 = 40.0;
const SHIFT_PX: f32 = 44.0;
const SHIFT_CS_PX: f32 = 28.0;
const SHIFT_ICON_PX: f32 = 46.0;
const BUFFER_PX: f32 = 26.0;
const DIM: Rgba = alpha(WHITE, 0.45);

fn phase_text(phase: Phase) -> &'static str {
    match phase {
        Phase::PreMatch => "Pre-match",
        Phase::Autonomous => "Autonomous",
        Phase::Transition => "Transition",
        Phase::Shift1 => "Shift 1",
        Phase::Shift2 => "Shift 2",
        Phase::Shift3 => "Shift 3",
        Phase::Shift4 => "Shift 4",
        Phase::Endgame => "Endgame",
        Phase::PostMatch => "Post-match",
    }
}

pub(super) fn header_colors(header: Header) -> Option<(Rgba, Rgba)> {
    match header {
        Header::Hidden => None,
        Header::Green => Some((ACCENT, BLACK)),
        Header::Yellow => Some((YELLOW, BLACK)),
        Header::Purple => Some((PURPLE, WHITE)),
    }
}

fn phase_pill(m: &MatchModel) -> impl IntoElement {
    let colors = header_colors(m.header).filter(|_| m.link_ok());
    let text = match colors {
        Some((_, text)) => text,
        None if m.link_ok() => ZINC_300,
        None => DIM,
    };
    div()
        .flex_none()
        .h(u(46.))
        .px(u(18.))
        .flex()
        .items_center()
        .rounded_full()
        .border(u(2.))
        .map(|d| match colors {
            Some((fill, _)) => d.bg(fill).border_color(fill),
            None => d.border_color(OUTLINE),
        })
        .font_family(INTER)
        .font_weight(weight(600))
        .text_size(u(26.))
        .text_color(text)
        .whitespace_nowrap()
        .child(phase_text(m.phase))
}

pub(super) fn render(m: &MatchModel, now_us: i64) -> impl IntoElement {
    let color = if m.link_ok() { WHITE } else { DIM };
    let mono = |text: String, size: f32, color: Rgba| run(text, MONO, MONO_M, size, color);
    let (mmss, cc) = mm_ss_cc(m.total_display(now_us));
    let (timer, _) = baseline_row(vec![
        mono(mmss, TIMER_PX, color),
        mono(cc, TIMER_CS_PX, color),
    ]);

    let shift = m.show_shift_indicator.then(|| {
        let shift = m.shift_display(now_us);
        let (icon, icon_color) = aim_icon(m.aim);
        let icon_color = if m.link_ok() { icon_color } else { DIM };
        let (int, dec) = nn_dd(shift.main);
        let mut runs = Vec::from(symbol_runs(icon, SHIFT_ICON_PX, icon_color));
        runs.push(mono(int, SHIFT_PX, color));
        runs.push(mono(dec, SHIFT_CS_PX, color));
        if let Some(buffer) = shift.buffer {
            let (int, dec) = nn_dd(buffer);
            runs.push(mono(format!("  {int}{dec}"), BUFFER_PX, color));
            runs.push(run(" with buffer", INTER, INTER_M, BUFFER_PX, color));
        }
        baseline_row(runs).0
    });

    div()
        .absolute()
        .left(u(28.))
        .top(u(28.))
        .flex()
        .flex_col()
        .items_start()
        .px(u(24.))
        .pt(u(22.))
        .pb(u(14.))
        .rounded(u(24.))
        .bg(alpha(BLACK, 0.6))
        .child(
            div()
                .flex()
                .items_center()
                .gap(u(10.))
                .child(phase_pill(m))
                .children(m.total_is_estimate().then(|| {
                    div()
                        .font_weight(weight(500))
                        .text_size(u(20.))
                        .text_color(YELLOW)
                        .child("Estimated")
                })),
        )
        .child(timer)
        .children(shift)
}
