use dash_core::dnd::{DropResult, Target, Zone, apply_drop};
use dash_core::settings::{LayoutSettings, MAX_PINNED};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TabId {
    Auto,
    Settings,
    Howard,
    Gallery,
}

pub struct TabInfo {
    pub label: &'static str,
    /// Its SVGs in `assets/dock`: `<icon>.svg` and `<icon>-active.svg`.
    pub icon: &'static str,
}

impl TabId {
    pub fn info(self) -> TabInfo {
        let (label, icon) = match self {
            TabId::Auto => ("Auto Select", "auto-select"),
            TabId::Settings => ("Settings", "settings"),
            TabId::Howard => ("Pictures of Howard", "howard"),
            TabId::Gallery => ("Widget Gallery", "settings"),
        };
        TabInfo { label, icon }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "auto" => TabId::Auto,
            "settings" => TabId::Settings,
            "howard" => TabId::Howard,
            "gallery" => TabId::Gallery,
            _ => return None,
        })
    }

    pub fn key(self) -> &'static str {
        match self {
            TabId::Auto => "auto",
            TabId::Settings => "settings",
            TabId::Howard => "howard",
            TabId::Gallery => "gallery",
        }
    }
}

/// The tabs of the Settings app.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SettingsPage {
    #[default]
    Connection,
    Visual,
    Updates,
}

impl SettingsPage {
    pub const ALL: [SettingsPage; 3] = [Self::Connection, Self::Visual, Self::Updates];

    pub fn label(self) -> &'static str {
        match self {
            Self::Connection => "Connection",
            Self::Visual => "Visual",
            Self::Updates => "Updates",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|p| p.label().eq_ignore_ascii_case(s))
    }
}

fn keys(ids: &[TabId]) -> Vec<String> {
    ids.iter().map(|t| t.key().to_string()).collect()
}

fn tabs(keys: &[String]) -> Vec<TabId> {
    keys.iter().filter_map(|s| TabId::parse(s)).collect()
}

/// useTouchscreenLayoutState.ts. `None` active tab is the home screen.
/// Views animate from this state.
#[derive(Clone, Debug)]
pub struct LayoutState {
    pub active_tab: Option<TabId>,
    pub tray_open: bool,
    pub tray_closing: bool,
    /// One-shot: the next dismissal has no exit slide (a swipe animated it).
    pub skip_exit_anim: bool,
    /// The dock's apps.
    pub pinned: Vec<TabId>,
    /// Every app, in tray order.
    pub tray: Vec<TabId>,
    /// Kept while the dashboard runs, the Settings app closed or not.
    pub settings_page: SettingsPage,
}

impl Default for LayoutState {
    fn default() -> Self {
        let layout = LayoutSettings::default();
        Self {
            active_tab: None,
            tray_open: false,
            tray_closing: false,
            skip_exit_anim: false,
            pinned: tabs(&layout.pinned),
            tray: tabs(&layout.tray),
            settings_page: SettingsPage::default(),
        }
    }
}

impl LayoutState {
    pub fn switch_tab(&mut self, id: TabId) {
        self.close_tray();
        self.skip_exit_anim = false;
        self.active_tab = if self.active_tab == Some(id) {
            None
        } else {
            Some(id)
        };
    }

    /// A tap on an app's icon. With the tray up the driver is picking an app,
    /// so the open one stays open.
    pub fn tap_app(&mut self, id: TabId) {
        if self.tray_open && self.active_tab == Some(id) {
            self.close_tray();
        } else {
            self.switch_tab(id);
        }
    }

    pub fn go_home(&mut self) {
        self.close_tray();
        if self.active_tab.is_some() {
            self.active_tab = None;
            self.skip_exit_anim = false;
        }
    }

    pub fn go_home_immediate(&mut self) {
        self.close_tray();
        if self.active_tab.is_some() {
            self.active_tab = None;
            self.skip_exit_anim = true;
        }
    }

    pub fn toggle_tray(&mut self) {
        if self.tray_open {
            self.tray_closing = true;
        } else {
            self.tray_open = true;
        }
    }

    pub fn close_tray(&mut self) {
        if self.tray_open {
            self.tray_closing = true;
        }
    }

    pub fn finish_tray_close(&mut self) {
        if self.tray_closing {
            self.tray_closing = false;
            self.tray_open = false;
        }
    }

    pub fn take_skip_exit_anim(&mut self) -> bool {
        std::mem::take(&mut self.skip_exit_anim)
    }

    /// Icons drag while the tray is mounted, closing included.
    pub fn can_drag(&self) -> bool {
        self.tray_open
    }

    pub fn after_drop(&self, zone: Zone, tab: TabId, target: &Target<TabId>) -> DropResult<TabId> {
        apply_drop(&self.pinned, &self.tray, zone, &tab, target, MAX_PINNED)
    }

    pub fn layout(&self) -> LayoutSettings {
        LayoutSettings {
            pinned: keys(&self.pinned),
            tray: keys(&self.tray),
        }
    }

    /// Normalized as the settings section is; false when nothing changed.
    pub fn set_layout(&mut self, layout: &LayoutSettings) -> bool {
        let layout = layout.normalized();
        let (pinned, tray) = (tabs(&layout.pinned), tabs(&layout.tray));
        if pinned == self.pinned && tray == self.tray {
            return false;
        }
        self.pinned = pinned;
        self.tray = tray;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use TabId::*;

    #[test]
    fn defaults_cover_every_app() {
        let s = LayoutState::default();
        assert_eq!(s.pinned, [Auto, Settings]);
        assert_eq!(
            s.tray,
            [Auto, Settings, Howard],
            "the settings file knows the same apps"
        );
    }

    #[test]
    fn set_layout_sanitizes() {
        let mut s = LayoutState::default();
        let layout = |pinned: &[TabId], tray: &[TabId]| LayoutSettings {
            pinned: keys(pinned),
            tray: keys(tray),
        };
        assert!(s.set_layout(&layout(&[Howard, Gallery, Howard], &[Howard, Gallery])));
        assert_eq!(s.pinned, [Howard]);
        assert_eq!(s.tray, [Howard, Auto, Settings]);
        assert!(
            !s.set_layout(&s.layout()),
            "an unchanged layout reports no change"
        );
    }

    #[test]
    fn icons_drag_while_the_tray_is_mounted() {
        let mut s = LayoutState::default();
        assert!(!s.can_drag());
        s.toggle_tray();
        assert!(s.can_drag());
        s.close_tray();
        assert!(s.can_drag(), "closing still counts");
        s.finish_tray_close();
        assert!(!s.can_drag());
    }

    #[test]
    fn the_active_app_toggles_home() {
        let mut s = LayoutState::default();
        s.switch_tab(Auto);
        s.switch_tab(Howard);
        assert_eq!(s.active_tab, Some(Howard));
        s.switch_tab(Howard);
        assert_eq!(s.active_tab, None);
    }

    #[test]
    fn picking_the_open_app_from_the_tray_keeps_it_open() {
        let mut s = LayoutState::default();
        s.tap_app(Auto);
        s.toggle_tray();
        s.tap_app(Auto);
        assert_eq!(s.active_tab, Some(Auto));
        assert!(s.tray_closing);
        s.finish_tray_close();
        s.tap_app(Auto);
        assert_eq!(s.active_tab, None, "its dock icon still goes home");
        s.toggle_tray();
        s.tap_app(Howard);
        assert_eq!(s.active_tab, Some(Howard));
    }

    #[test]
    fn a_saved_visual_settings_app_opens_settings() {
        let mut s = LayoutState::default();
        let layout = LayoutSettings {
            pinned: vec!["howard".into(), "visual".into()],
            tray: vec!["visual".into(), "auto".into()],
        };
        assert!(s.set_layout(&layout));
        assert_eq!(s.pinned, [Howard, Settings]);
        assert_eq!(s.tray, [Settings, Auto, Howard]);
    }

    #[test]
    fn the_settings_tab_outlives_the_app() {
        let mut s = LayoutState::default();
        s.switch_tab(Settings);
        s.settings_page = SettingsPage::Visual;
        s.go_home();
        s.switch_tab(Settings);
        assert_eq!(s.settings_page, SettingsPage::Visual);
        assert_eq!(SettingsPage::parse("updates"), Some(SettingsPage::Updates));
        assert_eq!(SettingsPage::parse("gallery"), None);
    }
}
