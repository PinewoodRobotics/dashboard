use gpui_kit::*;

use super::TouchScreen;
use super::settings_tab::{Tone, header, info_box, page};

pub(super) fn render(ts: &TouchScreen, key: u64, cx: &mut Context<TouchScreen>) -> Div {
    page(
        ("updates-page", key),
        ts.data.read(cx).nt_connected(),
        header(Some((Tone::Quiet, "Coming soon".into())), Vec::new()),
        vec![(
            "Updater",
            vec![info_box("Updater", vec![("Status", "Coming soon".into())]).into_any_element()],
        )],
    )
}
