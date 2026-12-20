//! The app layers above home. Switching apps moves both at once: the new app
//! slides up over the old one while the old one slides down.

use super::TabId;
use crate::anim::Tween;
use crate::theme::{DOCK_TOP, MOTION_APP_S};

/// Where a closed app's top is: just under the part of the screen apps show in.
pub const CLOSED: f32 = DOCK_TOP;

/// An open app, or one on its way out.
pub struct Layer {
    pub id: TabId,
    pub key: u64,
    pub y: Tween,
    pub exit: bool,
}

/// Sends `active` up and every other app down. An app still on its way out
/// turns around where it is, under the layers above it, so nothing jumps.
///
/// All layers restart together: the dock's colors count on their positions
/// adding up to one open app throughout a switch.
pub fn show(layers: &mut Vec<Layer>, active: Option<TabId>, next_key: &mut u64) {
    if let Some(id) = active
        && !layers.iter().any(|l| l.id == id)
    {
        *next_key += 1;
        layers.push(Layer {
            id,
            key: *next_key,
            y: Tween::new(CLOSED),
            exit: false,
        });
    }
    for l in layers {
        l.exit = Some(l.id) != active;
        let to = if l.exit { CLOSED } else { 0.0 };
        l.y.play(l.y.value(), to, MOTION_APP_S);
    }
}

pub fn tops(layers: &[Layer]) -> Vec<(TabId, f32)> {
    layers.iter().map(|l| (l.id, l.y.value())).collect()
}

#[cfg(test)]
mod tests {
    use super::super::fade;
    use super::*;
    use crate::theme::WHITE;
    use TabId::*;

    fn settled(id: TabId) -> (Vec<Layer>, u64) {
        let (mut layers, mut key) = (Vec::new(), 0);
        show(&mut layers, Some(id), &mut key);
        layers[0].y.jump(0.0);
        (layers, key)
    }

    /// Freezes every layer `t` of the way from where it is to its target.
    fn advance(layers: &mut [Layer], t: f32) {
        for l in layers {
            let (y, to) = (l.y.value(), l.y.target());
            l.y.jump(y + (to - y) * t);
        }
    }

    fn targets(layers: &[Layer]) -> Vec<(TabId, f32, bool)> {
        layers
            .iter()
            .map(|l| (l.id, l.y.target(), l.exit))
            .collect()
    }

    fn assert_logo_white(layers: &[Layer]) {
        let (logo, tops) = (fade::logo_color(&tops(layers)), tops(layers));
        for (a, b) in [(logo.r, WHITE.r), (logo.g, WHITE.g), (logo.b, WHITE.b)] {
            assert!((a - b).abs() < 1e-3, "{logo:?} at {tops:?}");
        }
    }

    #[test]
    fn the_old_app_goes_down_while_the_new_one_comes_up_over_it() {
        let (mut layers, mut key) = settled(Auto);
        show(&mut layers, Some(Settings), &mut key);
        assert_eq!(
            targets(&layers),
            [(Auto, CLOSED, true), (Settings, 0.0, false)]
        );
        std::thread::sleep(std::time::Duration::from_secs_f32(MOTION_APP_S * 0.3));
        let [(_, old), (_, new)] = tops(&layers)[..] else {
            panic!("both apps show during a switch");
        };
        assert!(old > 0.0 && new < CLOSED, "old at {old}, new at {new}");
        assert!((old + new - CLOSED).abs() < 10.0, "they mirror each other");
        assert_logo_white(&layers);
    }

    #[test]
    fn three_quick_apps_all_leave_but_the_last() {
        let (mut layers, mut key) = settled(Auto);
        show(&mut layers, Some(Settings), &mut key);
        advance(&mut layers, 0.4);
        let before = tops(&layers);
        show(&mut layers, Some(Howard), &mut key);
        for (a, b) in before.iter().zip(tops(&layers)) {
            assert!((a.1 - b.1).abs() < 10.0, "nothing jumps");
        }
        assert_eq!(
            targets(&layers),
            [
                (Auto, CLOSED, true),
                (Settings, CLOSED, true),
                (Howard, 0.0, false)
            ]
        );
        advance(&mut layers, 0.5);
        assert_logo_white(&layers);
    }

    #[test]
    fn the_old_app_turns_around_when_picked_again() {
        let (mut layers, mut key) = settled(Auto);
        show(&mut layers, Some(Settings), &mut key);
        advance(&mut layers, 0.3);
        let keys: Vec<_> = layers.iter().map(|l| l.key).collect();
        show(&mut layers, Some(Auto), &mut key);
        assert_eq!(
            targets(&layers),
            [(Auto, 0.0, false), (Settings, CLOSED, true)]
        );
        assert!((layers[0].y.value() - CLOSED * 0.3).abs() < 10.0);
        assert_eq!(keys, layers.iter().map(|l| l.key).collect::<Vec<_>>());
        advance(&mut layers, 0.5);
        assert_logo_white(&layers);
    }

    #[test]
    fn tapping_back_and_forth_never_stacks_up_layers() {
        let (mut layers, mut key) = settled(Auto);
        for id in [Settings, Auto, Howard, Settings, Auto, Settings] {
            show(&mut layers, Some(id), &mut key);
            advance(&mut layers, 0.2);
            let open: Vec<_> = layers.iter().filter(|l| !l.exit).map(|l| l.id).collect();
            assert_eq!(open, [id]);
            assert_logo_white(&layers);
        }
        assert_eq!(layers.len(), 3);
    }

    #[test]
    fn home_sends_every_app_down_from_where_it_is() {
        let (mut layers, mut key) = settled(Auto);
        show(&mut layers, Some(Settings), &mut key);
        advance(&mut layers, 0.5);
        show(&mut layers, None, &mut key);
        assert_eq!(
            targets(&layers),
            [(Auto, CLOSED, true), (Settings, CLOSED, true)]
        );
        assert!(layers.iter().all(|l| l.y.value() > 0.0));
    }
}
