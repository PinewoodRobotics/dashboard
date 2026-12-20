use dash_core::dnd::{DropResult, Target, Zone, apply_drop};
use dash_core::settings::{LayoutSettings, MAX_PINNED};

use crate::icons::sf;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TabId {
    Auto,
    Settings,
    Howard,
    Visual,
    Gallery,
}

pub struct TabInfo {
    pub label: &'static str,
    pub symbol: u32,
    pub active_symbol: u32,
}

impl TabId {
    pub fn info(self) -> TabInfo {
        let (label, symbol, active_symbol) = match self {
            TabId::Auto => ("Auto Select", sf::AUTO, sf::AUTO_FILL),
            TabId::Settings => ("Connection Settings", sf::SETTINGS, sf::SETTINGS_FILL),
            TabId::Howard => ("Pictures of Howard", sf::HOWARD, sf::HOWARD_FILL),
            TabId::Visual => ("Visual Settings", sf::VISUAL, sf::VISUAL_FILL),
            TabId::Gallery => ("Widget Gallery", sf::VISUAL, sf::VISUAL_FILL),
        };
        TabInfo {
            label,
            symbol,
            active_symbol,
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "auto" => TabId::Auto,
            "settings" => TabId::Settings,
            "howard" => TabId::Howard,
            "visual" => TabId::Visual,
            "gallery" => TabId::Gallery,
            _ => return None,
        })
    }

    pub fn key(self) -> &'static str {
        match self {
            TabId::Auto => "auto",
            TabId::Settings => "settings",
            TabId::Howard => "howard",
            TabId::Visual => "visual",
            TabId::Gallery => "gallery",
        }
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
            [Auto, Settings, Howard, Visual],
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
        assert!(s.set_layout(&layout(&[Visual, Gallery, Visual], &[Howard, Gallery])));
        assert_eq!(s.pinned, [Visual]);
        assert_eq!(s.tray, [Howard, Auto, Settings, Visual]);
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
        s.switch_tab(Visual);
        assert_eq!(s.active_tab, Some(Visual));
        s.switch_tab(Visual);
        assert_eq!(s.active_tab, None);
    }
}
