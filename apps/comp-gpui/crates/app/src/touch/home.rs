//! The home screen: the field from above and the button that starts self-driving. Both are views
//! of their own, so that one moving does not draw the other again.

mod blur;
pub(super) mod button;
pub(super) mod dither;
pub(super) mod field;
mod fill;
mod fuel;
mod picture;
mod words;

use gpui_kit::*;

use self::button::EngageButton;
use self::field::FieldView;
use crate::mock::MockData;
use crate::theme::u;

const PAD: f32 = 40.0;
const PANEL: Size<f32> = Size { width: 640.0, height: 1238.0 };
const BUTTON: Size<f32> = Size { width: PANEL.width, height: 104.0 };
const BUTTON_AT: Point<f32> = Point { x: PAD, y: PAD + PANEL.height + PAD };

pub struct Home {
    field: Entity<FieldView>,
    button: Entity<EngageButton>,
    visible: bool,
}

impl Home {
    pub fn new(data: &Entity<MockData>, cx: &mut App) -> Self {
        let field = cx.new(|cx| FieldView::new(data.clone(), cx));
        let button = cx.new(|cx| EngageButton::new(data, field.clone(), cx));
        Self { field, button, visible: true }
    }

    /// Nothing here moves or is drawn while an app covers it.
    pub fn show(&mut self, visible: bool, cx: &mut App) {
        if std::mem::replace(&mut self.visible, visible) != visible {
            self.field.update(cx, |f, cx| f.set_visible(visible, cx));
            self.button.update(cx, |b, cx| b.set_visible(visible, cx));
        }
    }

    pub fn render(&self) -> Option<impl IntoElement + use<>> {
        let place = |at: Point<f32>, size: Size<f32>| {
            let style = StyleRefinement::default();
            style.absolute().left(u(at.x)).top(u(at.y)).w(u(size.width)).h(u(size.height))
        };
        self.visible.then(|| {
            div()
                .absolute()
                .inset_0()
                .child(self.field.clone().cached(place(point(PAD, PAD), PANEL)))
                .child(self.button.clone().cached(place(BUTTON_AT, BUTTON)))
        })
    }

    #[cfg(test)]
    pub fn field(&self) -> &Entity<FieldView> {
        &self.field
    }

    #[cfg(test)]
    pub fn button(&self) -> &Entity<EngageButton> {
        &self.button
    }
}
