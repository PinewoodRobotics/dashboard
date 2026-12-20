//! Dock colors from where the app layers are: each app's icon is as green as
//! the share of the screen its app covers, the logo as green as what is left
//! of home.

use gpui_kit::Rgba;

use super::TabId;
use crate::theme::{ACCENT, DOCK_TOP, WHITE, lerp_rgba};

/// How fast the part both shapes share turns solid as a fade starts.
const SHARED_RAMP: f32 = 16.0;

/// The share of the screen each layer shows, given their tops in design
/// pixels, bottom layer first; what is left shows home.
fn shown(layers: &[(TabId, f32)]) -> (Vec<(TabId, f32)>, f32) {
    let mut covered = 0.0f32;
    let mut apps = Vec::with_capacity(layers.len());
    for (tab, top) in layers.iter().rev() {
        let open = (1.0 - top / DOCK_TOP).clamp(0.0, 1.0);
        apps.push((*tab, (open - covered).max(0.0)));
        covered = covered.max(open);
    }
    (apps, 1.0 - covered)
}

pub fn app_open(layers: &[(TabId, f32)], tab: TabId) -> f32 {
    let (apps, _) = shown(layers);
    apps.iter().filter(|(t, _)| *t == tab).map(|(_, s)| s).sum()
}

pub fn logo_color(layers: &[(TabId, f32)]) -> Rgba {
    lerp_rgba(WHITE, ACCENT, shown(layers).1)
}

/// The opacities of an icon's three drawings, stacked in this order.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct IconFade {
    pub color: Rgba,
    pub outline: f32,
    /// Where the outline and the filled icon overlap. Two half-opaque shapes
    /// stacked are only 75% opaque; this keeps the common part solid.
    pub shared: f32,
    pub filled: f32,
}

pub fn icon_fade(open: f32) -> IconFade {
    IconFade {
        color: lerp_rgba(WHITE, ACCENT, open),
        outline: 1.0 - open,
        shared: (SHARED_RAMP * open * (1.0 - open)).min(1.0),
        filled: open,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use TabId::*;

    const HALF: f32 = DOCK_TOP * 0.5;
    const BELOW: f32 = DOCK_TOP + 104.0;

    fn opens(layers: &[(TabId, f32)]) -> [f32; 2] {
        [app_open(layers, Auto), app_open(layers, Howard)]
    }

    #[test]
    fn home_and_a_full_app_are_the_ends() {
        assert_eq!(opens(&[]), [0.0, 0.0]);
        assert_eq!(logo_color(&[]), ACCENT);
        assert_eq!(opens(&[(Auto, 0.0)]), [1.0, 0.0]);
        assert_eq!(logo_color(&[(Auto, 0.0)]), WHITE);
        assert_eq!(opens(&[(Auto, BELOW)]), [0.0, 0.0]);
        assert_eq!(logo_color(&[(Auto, BELOW)]), ACCENT);
    }

    #[test]
    fn half_dragged_is_half_green_both_ways() {
        let layers = [(Auto, HALF)];
        let half = lerp_rgba(WHITE, ACCENT, 0.5);
        assert_eq!(icon_fade(app_open(&layers, Auto)).color, half);
        assert_eq!(logo_color(&layers), half);
    }

    #[test]
    fn switching_apps_keeps_the_logo_white() {
        for top in [DOCK_TOP, HALF, 100.0, 0.0] {
            let layers = [(Auto, 0.0), (Howard, top)];
            let [old, new] = opens(&layers);
            assert!((old + new - 1.0).abs() < 1e-6);
            assert!((new - (1.0 - top / DOCK_TOP)).abs() < 1e-6);
            assert_eq!(logo_color(&layers), WHITE);
        }
    }

    #[test]
    fn a_new_app_over_one_stopped_halfway() {
        assert_eq!(opens(&[(Auto, HALF), (Howard, DOCK_TOP)]), [0.5, 0.0]);
        assert_eq!(opens(&[(Auto, HALF), (Howard, HALF)]), [0.0, 0.5]);
        assert_eq!(opens(&[(Auto, HALF), (Howard, 0.0)]), [0.0, 1.0]);
    }

    #[test]
    fn reopening_a_closing_app_counts_it_once() {
        let layers = [(Auto, HALF), (Auto, DOCK_TOP * 0.75)];
        assert_eq!(opens(&layers), [0.5, 0.0]);
    }

    #[test]
    fn the_icon_fade_ends_on_one_drawing() {
        let opacities = |f: IconFade| [f.outline, f.shared, f.filled];
        assert_eq!(opacities(icon_fade(0.0)), [1.0, 0.0, 0.0]);
        assert_eq!(opacities(icon_fade(1.0)), [0.0, 0.0, 1.0]);
    }

    #[test]
    fn the_icon_fade_never_dims_what_both_drawings_share() {
        for i in 0..=1000 {
            let f = icon_fade(i as f32 / 1000.0);
            let through = (1.0 - f.outline) * (1.0 - f.shared) * (1.0 - f.filled);
            assert!(through < 0.017, "{through} at {i}");
        }
    }
}
