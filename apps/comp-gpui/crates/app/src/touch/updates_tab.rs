use gpui_kit::*;

use super::TouchScreen;
use super::settings_tab::{header, info_box, page};

pub(super) fn render(ts: &TouchScreen, key: u64, cx: &mut Context<TouchScreen>) -> Div {
    page(
        ("updates-page", key),
        ts.data.read(cx).nt_connected(),
        header("Updates", None, Vec::new()),
        vec![(
            "Updates",
            vec![info_box("Updater", vec![("Status", "Coming soon".into())]).into_any_element()],
        )],
    )
}
