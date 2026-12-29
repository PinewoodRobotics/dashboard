//! The button's words. One text blurs, rises a little and fades away, and the next rises into its
//! place out of the same blur. A change in the middle of another goes on from what is on screen.

use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use gpui_kit::*;

use super::blur::{Blurred, Glyphs};
use crate::anim::{self, Spring};
use crate::theme::{INTER, WHITE, ZINC_400, weight};
use crate::widgets::dpx;

const TEXT: f32 = 40.0;
const WEIGHT: u16 = 500;
const LINE_HEIGHT: f32 = 60.0;

/// The strongest blur and how far a text moves, in design pixels.
const BLUR: f32 = 8.0;
const RISE: f32 = 12.0;
const BLUR_OUT_S: f32 = 0.34;
const FADE_OUT_S: f32 = 0.28;
const BLUR_IN_S: f32 = 0.44;
const FADE_IN_S: f32 = 0.24;
/// The next text comes in once those that leave are this faint.
const FAINT: f32 = 0.4;
/// It comes in without a blur if the pictures of it take longer than this.
const PATIENCE: Duration = Duration::from_millis(150);
const KEPT: usize = 9;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Text {
    Start,
    Driving,
    Stop,
    NotConnected,
    Reason(SharedString),
}

impl Text {
    pub fn words(&self) -> SharedString {
        match self {
            Self::Start => "Start Self Driving".into(),
            Self::Driving => "Self Driving".into(),
            Self::Stop => "Stop Self Driving".into(),
            Self::NotConnected => "Not connected".into(),
            Self::Reason(why) => why.clone(),
        }
    }

    fn color(&self) -> Rgba {
        if *self == Self::NotConnected { ZINC_400 } else { WHITE }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Going {
    /// In, once the others are faint. It may still be on its way out from before.
    Next(Instant),
    In,
    Out,
}

struct Line {
    text: Text,
    going: Going,
    /// In [`RISE`]s below its place.
    below: Spring,
    blur: Spring,
    shown: Spring,
}

impl Line {
    fn still(text: Text) -> Self {
        Self { text, going: Going::In, below: Spring::new(0.0), blur: Spring::new(0.0), shown: Spring::new(1.0) }
    }

    fn next(text: Text) -> Self {
        let going = Going::Next(anim::now());
        Self { text, going, below: Spring::new(1.0), blur: Spring::new(1.0), shown: Spring::new(0.0) }
    }

    fn come(&mut self) {
        if !self.visible() {
            *self = Self::next(self.text.clone());
        }
        self.going = Going::In;
        self.below.pull(0.0, BLUR_IN_S);
        self.blur.pull(0.0, BLUR_IN_S);
        self.shown.pull(1.0, FADE_IN_S);
    }

    fn leave(&mut self) {
        if std::mem::replace(&mut self.going, Going::Out) == Going::In {
            self.below.pull(self.below.value() - 1.0, BLUR_OUT_S);
            self.blur.pull(1.0, BLUR_OUT_S);
            self.shown.pull(0.0, FADE_OUT_S);
        }
    }

    fn visible(&self) -> bool {
        self.shown.running() || self.shown.value() > 0.0
    }

    fn moves(&self) -> bool {
        self.going != Going::In || [&self.below, &self.blur, &self.shown].into_iter().any(Spring::running)
    }
}

/// The pictures of a text, once a background thread has made them.
struct Pictures {
    text: SharedString,
    glyphs: Glyphs,
    blurred: Arc<OnceLock<Blurred>>,
    _making: Task<()>,
}

pub struct Words {
    label: Line,
    leaving: Vec<Line>,
    /// The last used is last.
    pictures: Vec<Pictures>,
}

impl Words {
    pub fn new(text: Text) -> Self {
        Self { label: Line::still(text), leaving: Vec::new(), pictures: Vec::new() }
    }

    pub fn say(&mut self, text: Text) {
        if self.label.text != text {
            self.label.leave();
            let next = match self.leaving.iter().position(|line| line.text == text) {
                Some(back) => Line { going: Going::Next(anim::now()), ..self.leaving.remove(back) },
                None => Line::next(text),
            };
            self.leaving.push(std::mem::replace(&mut self.label, next));
        }
        self.leaving.retain(Line::visible);
        if let Going::Next(since) = self.label.going {
            let clear = self.leaving.iter().all(|line| line.shown.value() <= FAINT);
            if clear && (self.blurred(&self.label.text).is_some() || anim::now() - since >= PATIENCE) {
                self.label.come();
            }
        }
    }

    fn blurred(&self, text: &Text) -> Option<&Blurred> {
        let words = text.words();
        self.pictures.iter().find(|p| p.text == words)?.blurred.get()
    }

    #[cfg(test)]
    pub fn says(&self) -> SharedString {
        self.label.text.words()
    }

    pub fn jump(&mut self, text: Text) {
        self.label = Line::still(text);
        self.leaving.clear();
    }

    pub fn running(&self) -> bool {
        self.label.moves() || !self.leaving.is_empty()
    }

    fn lines(&self) -> impl Iterator<Item = &Line> {
        self.leaving.iter().chain([&self.label]).filter(|line| line.visible())
    }

    pub fn paint(&mut self, on: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        let mut texts = vec![Text::Start, Text::Driving, Text::Stop, Text::NotConnected];
        let lines = self.leaving.iter().chain([&self.label]);
        texts.extend(lines.map(|line| line.text.clone()).filter(|text| matches!(text, Text::Reason(_))));
        for text in &texts {
            self.prepare(text, on, window, cx);
        }
        let pixels = f32::from(dpx(window, 1.0)) * window.scale_factor();
        for line in self.lines() {
            let (color, words) = (Hsla::from(line.text.color()), line.text.words());
            if !line.moves() {
                let (shaped, origin) = shape(words, color, on, window);
                let _ = shaped.paint(origin, dpx(window, LINE_HEIGHT), TextAlign::Left, None, window, cx);
                continue;
            }
            let (below, color) = (line.below.value() * RISE, color.opacity(line.shown.value().clamp(0.0, 1.0)));
            match self.blurred(&line.text) {
                Some(blurred) => blurred.paint(line.blur.value(), below * pixels, color, window),
                None => {
                    let (shaped, origin) = shape(words, color, on, window);
                    let origin = origin + point(px(0.0), dpx(window, below));
                    let _ = shaped.paint(origin, dpx(window, LINE_HEIGHT), TextAlign::Left, None, window, cx);
                }
            }
        }
    }

    /// Has the pictures of a text made for where it is now, unless they are already.
    fn prepare(&mut self, text: &Text, on: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        let (shaped, origin) = shape(text.words(), text.color().into(), on, window);
        let glyphs = Glyphs::of(&shaped, origin, dpx(window, LINE_HEIGHT), window);
        let mut forget = None;
        if let Some(i) = self.pictures.iter().position(|p| p.text == shaped.text) {
            let pictures = self.pictures.remove(i);
            if pictures.glyphs == glyphs {
                self.pictures.push(pictures);
                return;
            }
            forget = Some(pictures);
        } else if self.pictures.len() >= KEPT {
            forget = Some(self.pictures.remove(0));
        }
        if let Some(blurred) = forget.as_ref().and_then(|p| p.blurred.get()) {
            blurred.forget(window);
        }
        let blurred = Arc::new(OnceLock::new());
        let sigma = f32::from(dpx(window, BLUR)) * window.scale_factor();
        let text_system = cx.text_system().clone();
        let _making = cx.background_executor().spawn({
            let (glyphs, blurred) = (glyphs.clone(), blurred.clone());
            async move {
                let _ = blurred.set(Blurred::new(&glyphs, sigma, &text_system));
            }
        });
        self.pictures.push(Pictures { text: shaped.text.clone(), glyphs, blurred, _making });
    }
}

/// The line, and where it is painted to be in the middle.
fn shape(words: SharedString, color: Hsla, on: Bounds<Pixels>, window: &Window) -> (ShapedLine, Point<Pixels>) {
    let run = TextRun {
        len: words.len(),
        font: Font { weight: weight(WEIGHT), ..font(INTER) },
        color,
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let line = window.text_system().shape_line(words, dpx(window, TEXT), &[run], None);
    let free = on.size - size(line.width.ceil(), dpx(window, LINE_HEIGHT));
    let origin = on.origin + point(free.width / 2.0, free.height / 2.0);
    (line, origin)
}

#[cfg(test)]
mod tests {
    use std::borrow::Cow;

    use ::gpui::{
        FontMetrics, FontRun, LineLayout, NoopTextSystem, PlatformTextSystem, TestDispatcher, TextRenderingMode,
    };
    use anyhow::Result;

    use super::*;
    use crate::anim::held;
    use crate::theme::TOUCH_DESIGN;

    const FRAME_MS: u64 = 5;

    fn reason(why: &'static str) -> Text {
        Text::Reason(why.into())
    }

    /// Where every text on screen is, how blurred and how opaque.
    fn seen(words: &Words) -> Vec<(Text, [f32; 3])> {
        words.lines().map(|l| (l.text.clone(), [&l.below, &l.blur, &l.shown].map(Spring::value))).collect()
    }

    /// Says it for so long, and that nothing jumps from one frame to the next meanwhile.
    fn say(words: &mut Words, text: Text, ms: u64) {
        let far = 0.04 + 30.0 * FRAME_MS as f32 / 1000.0;
        for _ in 0..ms.div_ceil(FRAME_MS) {
            let before = seen(words);
            words.say(text.clone());
            assert_eq!(words.says(), text.words(), "at once");
            held::pass(FRAME_MS);
            let now = seen(words);
            for (text, is) in &now {
                let was = before.iter().find(|(t, _)| t == text).map_or([1.0, 1.0, 0.0], |(_, was)| *was);
                let step = is.iter().zip(was).map(|(is, was)| (is - was).abs()).fold(0.0, f32::max);
                assert!(step <= far, "{text:?} jumps from {was:?} to {is:?}");
            }
            for (text, [.., shown]) in before {
                assert!(shown < 0.3 || now.iter().any(|(t, _)| *t == text), "{text:?} vanishes at {shown}");
            }
        }
    }

    fn assert_rests(words: &mut Words, text: Text) {
        say(words, text.clone(), 1200);
        assert!(!words.running());
        assert_eq!(seen(words), [(text, [0.0, 0.0, 1.0])]);
    }

    #[std::prelude::v1::test]
    fn one_text_leaves_up_blurring_and_the_next_rises_into_place() {
        let _held = held::hold();
        let mut words = Words::new(Text::Start);
        assert!(!words.running());
        say(&mut words, Text::NotConnected, 70);
        let [below, blur, shown] = seen(&words)[0].1;
        assert!(below < -0.1 && blur > 0.1 && shown < 0.9, "{below} {blur} {shown}");
        say(&mut words, Text::NotConnected, 180);
        let now = seen(&words);
        let (text, [below, blur, shown]) = now.last().unwrap();
        assert_eq!(*text, Text::NotConnected);
        assert!(*below > 0.0 && *blur > 0.0 && *shown > 0.0 && *shown < 1.0, "{below} {blur} {shown}");
        assert_rests(&mut words, Text::NotConnected);
    }

    #[std::prelude::v1::test]
    fn a_change_in_the_middle_of_another_goes_on_from_what_is_seen_to_the_last_text() {
        let texts = [Text::Start, Text::NotConnected, Text::Stop, reason("Not stopped, use trim wheel"), reason("No")];
        let _held = held::hold();
        for every in [6, 45, 110, 190, 290] {
            let mut words = Words::new(Text::Start);
            for i in 0..12 {
                say(&mut words, texts[(i * 7 + i / 3) % texts.len()].clone(), every);
            }
            assert_rests(&mut words, texts[every as usize % 4].clone());
        }
    }

    #[std::prelude::v1::test]
    fn a_text_that_comes_back_turns_around_where_it_is() {
        let _held = held::hold();
        let mut words = Words::new(Text::Start);
        say(&mut words, Text::NotConnected, 60);
        say(&mut words, Text::Start, 60);
        assert_eq!(seen(&words).iter().filter(|(text, _)| *text == Text::Start).count(), 1);
        assert_rests(&mut words, Text::Start);
    }

    #[std::prelude::v1::test]
    fn two_texts_are_never_both_plain() {
        let _held = held::hold();
        let mut words = Words::new(Text::Start);
        for (text, ms) in [(Text::NotConnected, 350), (Text::Start, 260), (Text::Stop, 130), (Text::Start, 400)] {
            for _ in 0..ms / 10 {
                say(&mut words, text.clone(), 10);
                let mut shown: Vec<f32> = seen(&words).iter().map(|(_, [.., shown])| *shown).collect();
                shown.sort_by(f32::total_cmp);
                assert!(shown.iter().rev().nth(1).is_none_or(|second| *second < 0.55), "{shown:?}");
            }
        }
    }

    const GLYPH: Size<i32> = Size { width: 12, height: 20 };

    /// Every glyph is a full block.
    struct Blocks;

    impl PlatformTextSystem for Blocks {
        fn add_fonts(&self, _: Vec<Cow<'static, [u8]>>) -> Result<()> {
            Ok(())
        }
        fn all_font_names(&self) -> Vec<String> {
            Vec::new()
        }
        fn font_id(&self, font: &Font) -> Result<FontId> {
            NoopTextSystem.font_id(font)
        }
        fn font_metrics(&self, font: FontId) -> FontMetrics {
            NoopTextSystem.font_metrics(font)
        }
        fn typographic_bounds(&self, font: FontId, glyph: GlyphId) -> Result<Bounds<f32>> {
            NoopTextSystem.typographic_bounds(font, glyph)
        }
        fn advance(&self, font: FontId, glyph: GlyphId) -> Result<Size<f32>> {
            NoopTextSystem.advance(font, glyph)
        }
        fn glyph_for_char(&self, font: FontId, ch: char) -> Option<GlyphId> {
            NoopTextSystem.glyph_for_char(font, ch)
        }
        fn glyph_raster_bounds(&self, _: &RenderGlyphParams) -> Result<Bounds<DevicePixels>> {
            Ok(Bounds::new(point(DevicePixels(0), DevicePixels(-GLYPH.height)), GLYPH.map(DevicePixels)))
        }
        fn rasterize_glyph(
            &self,
            _: &RenderGlyphParams,
            bounds: Bounds<DevicePixels>,
        ) -> Result<(Size<DevicePixels>, Vec<u8>)> {
            Ok((bounds.size, vec![255; (GLYPH.width * GLYPH.height) as usize]))
        }
        fn layout_line(&self, text: &str, size: Pixels, runs: &[FontRun]) -> LineLayout {
            NoopTextSystem.layout_line(text, size, runs)
        }
        fn recommended_rendering_mode(&self, _: FontId, _: Pixels) -> TextRenderingMode {
            TextRenderingMode::Grayscale
        }
    }

    struct Label {
        words: Words,
        text: Text,
    }

    impl Render for Label {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            self.words.say(self.text.clone());
            if self.words.running() {
                window.request_animation_frame();
            }
            let label = cx.entity();
            div().size_full().child(
                canvas(|_, _, _| {}, move |at, _, window, cx| label.update(cx, |l, cx| l.words.paint(at, window, cx)))
                    .absolute()
                    .size_full(),
            )
        }
    }

    #[std::prelude::v1::test]
    fn a_moving_text_is_painted_only_out_of_focus_and_a_resting_one_only_sharp() {
        let _held = held::hold();
        let mut cx = TestAppContext::build_with_text_system(TestDispatcher::new(0), None, Arc::new(Blocks));
        let window = cx.open_window(TOUCH_DESIGN.map(px), |window, _| {
            window.set_rem_size(px(1.0));
            Label { words: Words::new(Text::Start), text: Text::Start }
        });
        cx.run_until_parked();
        let painted = |cx: &mut TestAppContext| -> Vec<Size<f32>> {
            let sprites = window.update(cx, |_, window, _| window.painted_monochrome_sprites()).unwrap();
            sprites.iter().map(|sprite| sprite.bounds.size.map(|v| v.0)).collect()
        };
        let glyph = GLYPH.map(|v| v as f32);
        let glyphs = |text: &Text| vec![glyph; text.words().len()];
        assert_eq!(painted(&mut cx), glyphs(&Text::Start));
        for text in [Text::Stop, reason("Not stopped, use trim wheel"), Text::Start, Text::NotConnected] {
            window
                .update(&mut cx, |label, _, cx| {
                    label.text = text.clone();
                    cx.notify();
                })
                .unwrap();
            cx.run_until_parked();
            let (mut frames, mut highest) = (0, 0.0_f32);
            while window.update(&mut cx, |label, _, _| label.words.running()).unwrap() {
                let masks = painted(&mut cx);
                assert!(!masks.contains(&glyph), "{text:?} in frame {frames}");
                highest = masks.iter().map(|mask| mask.height).fold(highest, f32::max);
                frames += 1;
                held::pass(FRAME_MS);
                window.update(&mut cx, |_, window, cx| window.simulate_next_frame(cx)).unwrap();
                cx.run_until_parked();
            }
            assert!(frames > 10 && highest > glyph.height + 4.0 * BLUR, "{frames} {highest}");
            assert_eq!(painted(&mut cx), glyphs(&text));
        }
    }
}
