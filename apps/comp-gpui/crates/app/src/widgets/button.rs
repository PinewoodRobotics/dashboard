use std::rc::Rc;

use gpui_kit::*;

use super::OnTap;
use super::tap::{press_state, tappable};
use crate::theme::{self, ACCENT, BLACK, OUTLINE, WHITE, ZINC_400, alpha, u};

/// The web touchscreen's inline Tailwind buttons.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ButtonStyle {
    /// Header Reset / Reconnect (SettingsHeader.tsx, VisualTab.tsx).
    Outline,
    Primary,
}

#[derive(IntoElement)]
pub struct Button {
    id: ElementId,
    text: SharedString,
    style: ButtonStyle,
    disabled: bool,
    on_tap: Option<OnTap>,
}

impl Button {
    pub fn new(
        id: impl Into<ElementId>,
        text: impl Into<SharedString>,
        style: ButtonStyle,
    ) -> Self {
        Self {
            id: id.into(),
            text: text.into(),
            style,
            disabled: false,
            on_tap: None,
        }
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn on_tap(mut self, f: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_tap = Some(Rc::new(f));
        self
    }
}

impl RenderOnce for Button {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = press_state(self.id.clone(), window, cx);
        let pressed = state.read(cx).pressed && !self.disabled;
        let disabled = self.disabled;

        let mut el = div()
            .id(self.id.clone())
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .font_family(theme::INTER)
            .whitespace_nowrap();

        el = match self.style {
            ButtonStyle::Outline => {
                let bg = if pressed {
                    alpha(WHITE, 0.1)
                } else {
                    alpha(WHITE, 0.0)
                };
                let mut e = el
                    .h(u(48.))
                    .px(u(24.))
                    .border(u(2.))
                    .border_color(OUTLINE)
                    .bg(bg)
                    .text_color(ZINC_400)
                    .font_weight(theme::touch_weight(600))
                    .text_size(u(14.))
                    .line_height(u(20.));
                if !disabled && !pressed {
                    e = e.hover(|s| s.bg(alpha(WHITE, 0.05)));
                }
                if disabled {
                    e = e.opacity(0.5);
                }
                e
            }
            ButtonStyle::Primary => el
                .h(u(48.))
                .px(u(32.))
                .bg(ACCENT)
                .text_color(BLACK)
                .text_size(u(14.))
                .line_height(u(20.))
                .font_weight(theme::touch_weight(600))
                .opacity(if disabled {
                    0.3
                } else if pressed {
                    0.7
                } else {
                    1.0
                }),
        };

        tappable(el.child(self.text), state, disabled, self.on_tap)
    }
}
