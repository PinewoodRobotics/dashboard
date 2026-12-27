//! The button's words. "Start Self Driving" and "Self Driving" share theirs, so those stay put on
//! the screen while "Start" comes and goes. Any other change fades one text out, then the next in.

use gpui_kit::*;

use crate::anim::Tween;
use crate::theme::{INTER, WHITE, ZINC_400, ease_tailwind, weight};
use crate::widgets::{dpx, label};

const TEXT: f32 = 40.0;
const WEIGHT: u16 = 500;
const LEAD: &str = "Start ";
const DRIVING: &str = "Self Driving";
const STOP: &str = "Stop Self Driving";
const NOT_CONNECTED: &str = "Not connected";
const LEAD_S: f32 = 0.3;
const OUT_S: f32 = 0.09;
const IN_S: f32 = 0.16;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Text {
    Start,
    Driving,
    Stop,
    NotConnected,
    Reason(SharedString),
}

impl Text {
    fn body(&self) -> SharedString {
        match self {
            Self::Start | Self::Driving => DRIVING.into(),
            Self::Stop => STOP.into(),
            Self::NotConnected => NOT_CONNECTED.into(),
            Self::Reason(why) => why.clone(),
        }
    }

    fn color(&self) -> Rgba {
        if *self == Self::NotConnected { ZINC_400 } else { WHITE }
    }

    fn lead(&self) -> f32 {
        if *self == Self::Start { 1.0 } else { 0.0 }
    }
}

pub struct Words {
    shown: Text,
    next: Text,
    opacity: Tween,
    lead: Tween,
}

impl Words {
    pub fn new(text: Text) -> Self {
        Self {
            lead: Tween::new(text.lead()).with_easing(ease_tailwind),
            opacity: Tween::new(1.0).with_easing(|t| t),
            next: text.clone(),
            shown: text,
        }
    }

    #[cfg(test)]
    pub fn says(&self) -> SharedString {
        match &self.next {
            Text::Start => format!("{LEAD}{DRIVING}").into(),
            next => next.body(),
        }
    }

    pub fn say(&mut self, text: Text) {
        self.next = text;
        if self.shown.body() == self.next.body() {
            self.shown = self.next.clone();
            head(&mut self.lead, self.shown.lead(), LEAD_S);
            head(&mut self.opacity, 1.0, IN_S);
        } else if self.opacity.value() <= 0.0 {
            self.shown = self.next.clone();
            self.lead.jump(self.shown.lead());
            head(&mut self.opacity, 1.0, IN_S);
        } else {
            head(&mut self.opacity, 0.0, OUT_S);
        }
    }

    pub fn jump(&mut self, text: Text) {
        *self = Self::new(text);
    }

    pub fn running(&self) -> bool {
        self.shown != self.next || self.lead.running() || self.opacity.running()
    }

    pub fn render(&self, window: &Window) -> Div {
        let lead = self.lead.value();
        let color = self.shown.color();
        let width = if lead > 0.0 { lead_width(window) } else { px(0.0) };
        let word = |text: SharedString| label(text, TEXT, 400, color).font_weight(weight(WEIGHT)).whitespace_nowrap();
        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .opacity(self.opacity.value())
            .child(
                word(self.shown.body())
                    .relative()
                    .left(width * 0.5 * lead)
                    .child(word(LEAD.into()).absolute().top_0().left(-width).opacity(((lead - 0.4) / 0.6).max(0.0))),
            )
    }
}

fn head(tween: &mut Tween, to: f32, seconds: f32) {
    if tween.target() != to {
        tween.retarget(to, seconds);
    }
}

fn lead_width(window: &Window) -> Pixels {
    let width = |text: &str| {
        let run = TextRun {
            len: text.len(),
            font: Font { weight: weight(WEIGHT), ..font(INTER) },
            color: WHITE.into(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        window.text_system().shape_line(text.to_owned().into(), dpx(window, TEXT), &[run], None).width
    };
    width(&format!("{LEAD}{DRIVING}")) - width(DRIVING)
}
