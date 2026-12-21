use gpui_kit::*;

/// Scales the window's UI so the design size fills it: one rem is one
/// design pixel, and every size in the screens is in rems.
pub fn fit(window: &mut Window, design: Size<f32>) -> f32 {
    let vp = window.viewport_size();
    let scale = (f32::from(vp.width) / design.width)
        .min(f32::from(vp.height) / design.height)
        .max(0.05);
    set_rem(window, scale);
    scale
}

/// Like [`fit`], and returns where the design sits, centred, on whole device pixels so the 3D
/// view over it is never resampled. [`crate::input::to_layout`] counts from its corner.
pub fn letterbox(window: &mut Window, design: Size<f32>) -> Bounds<Pixels> {
    let vp = window.viewport_size().map(f32::from);
    let at = letterbox_in(vp, window.scale_factor(), design);
    set_rem(window, at.size.width / design.width);
    let at = at.map(px);
    crate::input::set_layout_origin(window, at.origin);
    at
}

fn set_rem(window: &mut Window, scale: f32) {
    if (f32::from(window.rem_size()) - scale).abs() > 1e-4 {
        window.set_rem_size(px(scale));
    }
}

fn letterbox_in(viewport: Size<f32>, scale_factor: f32, design: Size<f32>) -> Bounds<f32> {
    let sf = scale_factor.max(0.1);
    let room = viewport.map(|v| (v * sf).round().max(1.0));
    let k = (room.width / design.width).min(room.height / design.height);
    let drawn = size(
        (design.width * k).round().clamp(1.0, room.width),
        (design.height * k).round().clamp(1.0, room.height),
    );
    let at = point(
        ((room.width - drawn.width) / 2.0).floor(),
        ((room.height - drawn.height) / 2.0).floor(),
    );
    Bounds::new(at, drawn).map(|v| v / sf)
}

#[cfg(test)]
mod tests {
    use super::letterbox_in;
    use crate::theme::HUD_DESIGN;
    use gpui_kit::{Bounds, point, size};

    fn device(b: Bounds<f32>, sf: f32) -> [f32; 4] {
        [b.origin.x, b.origin.y, b.size.width, b.size.height].map(|v| v * sf)
    }

    #[test]
    fn the_real_display_is_filled_exactly() {
        for sf in [1.0, 1.25, 1.5, 2.0] {
            let b = letterbox_in(size(1920.0 / sf, 1080.0 / sf), sf, HUD_DESIGN);
            assert_eq!(device(b, sf), [0.0, 0.0, 1920.0, 1080.0], "at {sf}x");
        }
    }

    #[test]
    fn a_4_by_3_ipad_gets_bars_above_and_below() {
        let b = letterbox_in(size(1324.0, 993.0), 2.0, HUD_DESIGN);
        assert_eq!(device(b, 2.0), [0.0, 248.0, 2648.0, 1490.0]);
        let bars = (1986.0 - 1490.0) / 2.0;
        assert_eq!(b.origin.y * 2.0, bars);
    }

    #[test]
    fn a_wide_display_gets_bars_at_the_sides() {
        let b = letterbox_in(size(2560.0, 1080.0), 1.0, HUD_DESIGN);
        assert_eq!(device(b, 1.0), [320.0, 0.0, 1920.0, 1080.0]);
    }

    #[test]
    fn the_design_keeps_its_shape_on_whole_device_pixels() {
        for (w, h, sf) in [
            (1512.0, 949.0, 2.0),
            (1366.0, 768.0, 1.0),
            (1001.0, 777.0, 1.5),
        ] {
            let b = letterbox_in(size(w, h), sf, HUD_DESIGN);
            let [x, y, dw, dh] = device(b, sf);
            for v in [x, y, dw, dh] {
                assert!((v - v.round()).abs() < 1e-3, "{v} on {w}x{h}@{sf}");
            }
            assert!(x >= 0.0 && y >= 0.0 && x + dw <= w * sf + 0.5 && y + dh <= h * sf + 0.5);
            assert!((dw / dh - 16.0 / 9.0).abs() < 2.0 / dh, "{dw}x{dh}");
            assert!(b.origin == point(x / sf, y / sf));
        }
    }
}
