//! The button's color. A new one grows over whatever is on screen, also over one still growing.

use gpui_kit::Point;

use super::dither::{Front, UNSEEN};
use crate::anim::Tween;
use crate::theme::ease_css;

const BLUE_S: f32 = 0.8;
const GRAY_S: f32 = 0.5;
/// With this many on their way, the next one waits until one has covered the button.
const MOST: usize = 4;

struct Growing {
    blue: bool,
    from: Point<f32>,
    spread: Tween,
}

pub struct Fill {
    /// Under all that grow.
    blue: bool,
    /// Each over the ones before it, and never the color of the one before.
    growing: Vec<Growing>,
    waiting: Option<(bool, Point<f32>)>,
}

impl Fill {
    pub fn new(blue: bool) -> Self {
        Self { blue, growing: Vec::new(), waiting: None }
    }

    pub fn jump(&mut self, blue: bool) {
        *self = Self::new(blue);
    }

    pub fn grow(&mut self, blue: bool, from: Point<f32>) {
        self.settle();
        self.waiting = None;
        if self.growing.last().map_or(self.blue, |top| top.blue) == blue {
            return;
        }
        if self.growing.pop_if(|top| top.spread.value() <= UNSEEN).is_some() {
            return;
        }
        if self.growing.len() == MOST {
            self.waiting = Some((blue, from));
            return;
        }
        let mut spread = Tween::new(0.0).with_easing(ease_css);
        spread.play(0.0, 1.0, if blue { BLUE_S } else { GRAY_S });
        self.growing.push(Growing { blue, from, spread });
    }

    /// Forgets what is covered.
    pub fn settle(&mut self) {
        if let Some(i) = self.growing.iter().rposition(|g| !g.spread.running()) {
            self.blue = self.growing[i].blue;
            self.growing.drain(..=i);
            if let Some((blue, from)) = self.waiting.take() {
                self.grow(blue, from);
            }
        }
    }

    pub fn running(&self) -> bool {
        !self.growing.is_empty()
    }

    pub fn blue(&self) -> bool {
        self.blue
    }

    pub fn fronts(&self) -> Vec<Front> {
        self.growing.iter().map(|g| Front { blue: g.blue, from: g.from, spread: g.spread.value() }).collect()
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    const A: Point<f32> = Point { x: 100.0, y: 30.0 };
    const B: Point<f32> = Point { x: 480.0, y: 70.0 };

    fn wait(ms: u64) {
        std::thread::sleep(Duration::from_millis(ms));
    }

    #[test]
    fn a_change_that_was_never_seen_is_taken_back() {
        let mut fill = Fill::new(true);
        fill.grow(false, A);
        fill.grow(true, B);
        assert!(!fill.running() && fill.blue());
    }

    #[test]
    fn many_quick_changes_stay_few_and_end_on_the_last() {
        for last in [true, false] {
            let mut fill = Fill::new(!last);
            for i in 0..11 {
                fill.grow((i % 2 == 0) == last, if i == 10 { B } else { A });
                assert!(fill.growing.len() <= MOST);
                assert!(fill.growing.windows(2).all(|two| two[0].blue != two[1].blue));
                wait(120);
            }
            for _ in 0..40 {
                wait(50);
                fill.settle();
            }
            assert!(!fill.running() && fill.waiting.is_none());
            assert_eq!(fill.blue(), last);
        }
    }

    #[test]
    fn one_too_many_waits_and_then_grows_from_its_own_origin() {
        let mut fill = Fill::new(false);
        for i in 0..MOST {
            let spread = Tween::new(0.5);
            fill.growing.push(Growing { blue: i % 2 == 0, from: A, spread });
        }
        fill.growing.iter_mut().for_each(|g| g.spread.play(0.5, 1.0, 0.2));
        fill.grow(true, B);
        assert_eq!((fill.growing.len(), fill.waiting), (MOST, Some((true, B))));
        wait(210);
        fill.settle();
        let fronts = fill.fronts();
        assert_eq!((fill.blue(), fronts.len(), fronts[0].blue, fronts[0].from), (false, 1, true, B));
    }
}
