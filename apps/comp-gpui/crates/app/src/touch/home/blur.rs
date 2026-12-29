//! A line of text out of focus. The display's own glyphs are blurred at many strengths ahead of
//! time, off the main thread, so that a frame only picks a picture.

use gpui_kit::*;

const LEVELS: usize = 32;
/// Above one, the strengths are closest together where the text is almost sharp.
const SPACING: f32 = 1.6;
/// A blur this many pixels strong is kept at half the resolution.
const HALVED: f32 = 4.0;
const MAX_STEP: usize = 4;

/// The glyphs of a line where they are on the display.
#[derive(Clone, PartialEq)]
pub struct Glyphs(Vec<(Point<ScaledPixels>, RenderGlyphParams)>);

impl Glyphs {
    /// Of the line as [`ShapedLine::paint`] paints it.
    pub fn of(line: &ShapedLine, origin: Point<Pixels>, line_height: Pixels, window: &Window) -> Self {
        let baseline = (line_height - line.ascent - line.descent) / 2.0 + line.ascent;
        let origin = origin + point(px(0.0), baseline);
        let glyphs = line.runs.iter().flat_map(|run| run.glyphs.iter().map(|glyph| (run.font_id, glyph)));
        Self(
            glyphs
                .map(|(font, glyph)| {
                    window.glyph_placement(origin + glyph.position, font, glyph.id, line.font_size, white())
                })
                .collect(),
        )
    }

    fn coverage(&self, text_system: &TextSystem) -> anyhow::Result<Coverage> {
        let mut glyphs = Vec::new();
        for (origin, params) in &self.0 {
            let bounds = text_system.raster_bounds(params)?;
            if !bounds.is_zero() {
                let at = point(origin.x.0 as i32 + bounds.origin.x.0, origin.y.0 as i32 + bounds.origin.y.0);
                let (size, bytes) = text_system.rasterize_glyph(params)?;
                glyphs.push((at, size.map(|v| v.0), bytes));
            }
        }
        let left = glyphs.iter().map(|(at, ..)| at.x).min().unwrap_or(0);
        let top = glyphs.iter().map(|(at, ..)| at.y).min().unwrap_or(0);
        let right = glyphs.iter().map(|(at, size, _)| at.x + size.width).max().unwrap_or(0);
        let bottom = glyphs.iter().map(|(at, size, _)| at.y + size.height).max().unwrap_or(0);
        let channels = if self.0.iter().any(|(_, params)| params.subpixel_rendering) { 4 } else { 1 };
        let mut all = Coverage::empty(point(left, top), (right - left) as usize, (bottom - top) as usize, channels);
        for (at, size, bytes) in glyphs {
            let row = size.width as usize * channels;
            for (y, line) in bytes.chunks_exact(row).enumerate() {
                let start = all.index((at.x - left) as usize, (at.y - top) as usize + y);
                for (to, from) in all.values[start..start + row].iter_mut().zip(line) {
                    let from = f32::from(*from) / 255.0;
                    *to += from * (1.0 - *to);
                }
            }
        }
        Ok(all)
    }
}

struct Coverage {
    /// In pixels of the display.
    origin: Point<i32>,
    width: usize,
    height: usize,
    /// How many pixels of the display one of its own is wide and high.
    step: usize,
    channels: usize,
    values: Vec<f32>,
}

impl Coverage {
    fn empty(origin: Point<i32>, width: usize, height: usize, channels: usize) -> Self {
        Self { origin, width, height, step: 1, channels, values: vec![0.0; width * height * channels] }
    }

    fn index(&self, x: usize, y: usize) -> usize {
        (y * self.width + x) * self.channels
    }

    /// The mean of every `step` pixels each way, with `margin` empty pixels around.
    fn shrunk(&self, step: usize, margin: usize) -> Self {
        let small = |pixels: usize| (pixels + 2 * margin).div_ceil(step);
        let at = self.origin - point(margin as i32, margin as i32);
        let mut out = Self::empty(at, small(self.width), small(self.height), self.channels);
        out.step = step;
        let part = 1.0 / (step * step) as f32;
        for y in 0..self.height {
            for x in 0..self.width {
                let (from, to) = (self.index(x, y), out.index((x + margin) / step, (y + margin) / step));
                for channel in 0..self.channels {
                    out.values[to + channel] += self.values[from + channel] * part;
                }
            }
        }
        out
    }

    /// `sigma` is in its own pixels.
    fn convolved(&self, sigma: f32) -> Self {
        let reach = (sigma * 3.0).ceil() as usize;
        let weight = |i: usize| (-0.5 * (i as f32 / sigma).powi(2)).exp();
        let sum = 1.0 + 2.0 * (1..=reach).map(weight).sum::<f32>();
        let mut values = self.values.clone();
        for stride in [self.channels, self.width * self.channels] {
            let from = values;
            values = from.iter().map(|v| v / sum).collect();
            let line = if stride == self.channels { self.width * self.channels } else { from.len() };
            for (to, from) in values.chunks_exact_mut(line).zip(from.chunks_exact(line)) {
                for i in (1..=reach).take_while(|i| i * stride < line) {
                    let (weight, away) = (weight(i) / sum, i * stride);
                    to[away..].iter_mut().zip(from).for_each(|(to, from)| *to += from * weight);
                    to.iter_mut().zip(&from[away..]).for_each(|(to, from)| *to += from * weight);
                }
            }
        }
        Self { values, ..*self }
    }

    /// `sigma` is in pixels of the display.
    fn blurred(&self, sigma: f32) -> Self {
        let mut step = 1;
        while step < MAX_STEP && sigma >= HALVED * step as f32 {
            step *= 2;
        }
        let small = self.shrunk(step, (sigma * 3.0).ceil() as usize + 2 * step);
        // Shrinking, and stretching it again on the display, blur a little by themselves.
        let already = (step * step - 1) as f32 / 4.0;
        let rest = (sigma * sigma - already).max(0.0).sqrt() / step as f32;
        if rest > 0.0 { small.convolved(rest) } else { small }
    }
}

struct Level {
    origin: Point<i32>,
    size: Size<f32>,
    mask: Mask,
}

impl From<Coverage> for Level {
    fn from(coverage: Coverage) -> Self {
        let Coverage { origin, width, height, step, channels, values } = coverage;
        let bytes = values.iter().map(|v| (v * 255.0).round() as u8).collect();
        Self {
            origin,
            size: size((width * step) as f32, (height * step) as f32),
            mask: Mask::new(size(width as i32, height as i32).map(DevicePixels), channels > 1, bytes),
        }
    }
}

pub struct Blurred(Vec<Level>);

impl Blurred {
    /// Up to `sigma` pixels of the display.
    pub fn new(glyphs: &Glyphs, sigma: f32, text_system: &TextSystem) -> Self {
        let sharp = match glyphs.coverage(text_system) {
            Ok(sharp) if !sharp.values.is_empty() => sharp,
            _ => return Self(Vec::new()),
        };
        let level = |i: usize| sigma * (i as f32 / LEVELS as f32).powf(SPACING);
        Self((0..=LEVELS).map(|i| sharp.blurred(level(i)).into()).collect())
    }

    /// `blur` is from 0, sharp, to 1, and `y` in pixels of the display from where the text belongs.
    pub fn paint(&self, blur: f32, y: f32, color: Hsla, window: &mut Window) {
        let level = (blur.clamp(0.0, 1.0).powf(1.0 / SPACING) * LEVELS as f32).round() as usize;
        if let Some(level) = self.0.get(level) {
            let at = point(ScaledPixels(level.origin.x as f32), ScaledPixels(level.origin.y as f32 + y));
            let _ = window.paint_mask(Bounds::new(at, level.size.map(ScaledPixels)), &level.mask, color);
        }
    }

    pub fn forget(&self, window: &mut Window) {
        self.0.iter().for_each(|level| window.drop_mask(&level.mask));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dot() -> Coverage {
        let mut dot = Coverage::empty(point(300, -20), 5, 3, 1);
        let middle = dot.index(2, 1);
        dot.values[middle] = 1.0;
        dot
    }

    /// All of its coverage, the middle of it, and how far it is spread, in pixels of the display.
    fn spread(level: &Coverage) -> (f32, Point<f32>, f32) {
        let (all, step) = (level.values.iter().sum::<f32>(), level.step as f32);
        let mean = |of: &dyn Fn(f32, f32) -> f32| {
            let at = |i: usize| (((i % level.width) as f32 + 0.5) * step, ((i / level.width) as f32 + 0.5) * step);
            level.values.iter().enumerate().map(|(i, v)| v * of(at(i).0, at(i).1)).sum::<f32>() / all
        };
        let middle = point(mean(&|x, _| x), mean(&|_, y| y));
        let stretched = (step * step - 1.0) / 6.0;
        let wide = mean(&|x, _| (x - middle.x).powi(2)) + stretched;
        (all * step * step, middle, wide.sqrt())
    }

    #[std::prelude::v1::test]
    fn a_blur_is_as_strong_as_asked_and_moves_and_loses_nothing_at_any_resolution() {
        let (dot, mut steps) = (dot(), Vec::new());
        for sigma in [1.0, 2.5, 3.9, 4.0, 7.9, 8.0, 16.0] {
            let level = dot.blurred(sigma);
            let (all, middle, wide) = spread(&level);
            let half = level.step as f32 / 2.0;
            let at = middle + level.origin.map(|v| v as f32);
            assert!((all - 1.0).abs() < 0.01, "{sigma}: {all}");
            assert!((at.x - 302.5).abs() <= half && (at.y + 18.5).abs() <= half, "{sigma}: {at:?}");
            assert!((wide - sigma).abs() < 0.05 * sigma, "{sigma}: {wide}");
            steps.push(level.step);
        }
        assert_eq!(steps, [1, 1, 1, 2, 2, 4, 4]);
    }
}
