//! The dashboard's own settings file in the per-OS user data dir: visual
//! settings, the app layout (unknown app ids dropped, the tray completed in
//! default order), the chosen auto and the window placement overrides. Ports
//! apps/comp-godot/core/settings/app_settings.gd. Unknown top-level keys
//! (newer builds, `migrations`) survive a round trip.

use std::path::PathBuf;

use serde_json::{Map, Value};

use super::json::{f32_value, num, obj};

pub const RENDER_SCALES: [f32; 4] = [0.25, 0.5, 0.75, 1.0];

/// The web's visualSettings less the Log Depth toggle; Godot's MSAA, frame cap
/// and automatic quality have no GPUI counterpart.
#[derive(Clone, Debug, PartialEq)]
pub struct VisualSettings {
    pub backdrop_blur: bool,
    pub render_scale: f32,
    pub stick_leds: bool,
}

impl Default for VisualSettings {
    fn default() -> Self {
        Self {
            backdrop_blur: true,
            render_scale: 1.0,
            stick_leds: true,
        }
    }
}

/// One of the allowed render scales, else the default.
pub fn normalize_render_scale(v: Option<&Value>) -> f32 {
    num(v)
        .and_then(|f| {
            RENDER_SCALES
                .iter()
                .copied()
                .find(|s| (f64::from(*s) - f).abs() < 1e-5)
        })
        .unwrap_or(VisualSettings::default().render_scale)
}

impl VisualSettings {
    pub fn normalize(raw: Option<&Value>) -> Self {
        let d = Self::default();
        let Some(raw) = obj(raw) else {
            return d;
        };
        Self {
            backdrop_blur: raw
                .get("backdrop_blur")
                .and_then(Value::as_bool)
                .unwrap_or(d.backdrop_blur),
            render_scale: normalize_render_scale(raw.get("render_scale")),
            stick_leds: raw
                .get("stick_leds")
                .and_then(Value::as_bool)
                .unwrap_or(d.stick_leds),
        }
    }

    pub fn normalized(&self) -> Self {
        Self::normalize(Some(&self.to_json()))
    }

    pub fn to_json(&self) -> Value {
        let mut m = Map::new();
        m.insert("render_scale".into(), f32_value(self.render_scale));
        m.insert("backdrop_blur".into(), self.backdrop_blur.into());
        m.insert("stick_leds".into(), self.stick_leds.into());
        Value::Object(m)
    }
}

/// -1 = automatic (the display with the exact size), else a display index.
pub const AUTO_SCREEN: i32 = -1;
pub const MAX_SCREEN_INDEX: i32 = 7;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WindowsSettings {
    pub hud_screen: i32,
    pub touch_screen: i32,
}

impl Default for WindowsSettings {
    fn default() -> Self {
        Self {
            hud_screen: AUTO_SCREEN,
            touch_screen: AUTO_SCREEN,
        }
    }
}

fn screen_index(v: Option<&Value>, default: i32) -> i32 {
    match num(v) {
        Some(f) if f == f.floor() => f.clamp(-1.0, f64::from(MAX_SCREEN_INDEX)) as i32,
        _ => default,
    }
}

impl WindowsSettings {
    pub fn normalize(raw: Option<&Value>) -> Self {
        let d = Self::default();
        let Some(raw) = obj(raw) else {
            return d;
        };
        Self {
            hud_screen: screen_index(raw.get("hud_screen"), d.hud_screen),
            touch_screen: screen_index(raw.get("touch_screen"), d.touch_screen),
        }
    }

    pub fn normalized(&self) -> Self {
        Self::normalize(Some(&self.to_json()))
    }

    pub fn to_json(&self) -> Value {
        let mut m = Map::new();
        m.insert("hud_screen".into(), self.hud_screen.into());
        m.insert("touch_screen".into(), self.touch_screen.into());
        Value::Object(m)
    }
}

/// Which flightstick is which, by USB serial number: the dashboard cannot see the Driver
/// Station's port order. A stick listed nowhere is a driving stick.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StickSettings {
    pub rotation_serial: String,
    pub driving_serial: String,
}

impl StickSettings {
    pub fn normalize(raw: Option<&Value>) -> Self {
        let Some(raw) = obj(raw) else {
            return Self::default();
        };
        let serial = |k: &str| {
            raw.get(k)
                .and_then(Value::as_str)
                .map(|s| s.trim().to_owned())
                .unwrap_or_default()
        };
        Self {
            rotation_serial: serial("rotation_serial"),
            driving_serial: serial("driving_serial"),
        }
    }

    pub fn is_rotation(&self, serial: &str) -> bool {
        !serial.is_empty() && serial == self.rotation_serial && serial != self.driving_serial
    }

    pub fn to_json(&self) -> Value {
        let mut m = Map::new();
        m.insert("rotation_serial".into(), self.rotation_serial.clone().into());
        m.insert("driving_serial".into(), self.driving_serial.clone().into());
        Value::Object(m)
    }
}

pub const APPS: [&str; 3] = ["auto", "settings", "howard"];
/// Apps merged into another: Visual Settings is a tab of Settings now.
const MERGED_APPS: [(&str, &str); 1] = [("visual", "settings")];
pub const DEFAULT_PINNED: [&str; 2] = ["auto", "settings"];
pub const MAX_PINNED: usize = 5;

/// `pinned` is the dock, `tray` the order of every app in the app tray.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LayoutSettings {
    pub pinned: Vec<String>,
    pub tray: Vec<String>,
}

impl Default for LayoutSettings {
    fn default() -> Self {
        Self {
            pinned: DEFAULT_PINNED.map(String::from).to_vec(),
            tray: APPS.map(String::from).to_vec(),
        }
    }
}

fn merged_into(id: &str) -> &str {
    MERGED_APPS
        .iter()
        .find(|(from, _)| *from == id)
        .map_or(id, |(_, to)| to)
}

/// Ids in `known` only, merged apps renamed, first occurrence kept, at most `max`.
fn sanitize_ids(raw: Option<&Value>, known: &[&str], max: usize) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for id in raw.and_then(Value::as_array).into_iter().flatten() {
        if let Some(id) = id.as_str().map(merged_into).filter(|id| known.contains(id))
            && out.len() < max
            && !out.iter().any(|o| o == id)
        {
            out.push(id.to_owned());
        }
    }
    out
}

impl LayoutSettings {
    /// Files from before the bottom dock call the pinned apps `rail` and the
    /// tray order `dock`.
    pub fn normalize(raw: Option<&Value>) -> Self {
        let Some(raw) = obj(raw) else {
            return Self::default();
        };
        let pinned = match raw.get("pinned").or_else(|| raw.get("rail")) {
            Some(ids) => sanitize_ids(Some(ids), &APPS, MAX_PINNED),
            None => Self::default().pinned,
        };
        let mut tray = sanitize_ids(
            raw.get("tray").or_else(|| raw.get("dock")),
            &APPS,
            APPS.len(),
        );
        for id in APPS {
            if !tray.iter().any(|t| t == id) {
                tray.push(id.to_owned());
            }
        }
        Self { pinned, tray }
    }

    pub fn normalized(&self) -> Self {
        Self::normalize(Some(&self.to_json()))
    }

    pub fn to_json(&self) -> Value {
        let mut m = Map::new();
        m.insert("pinned".into(), self.pinned.clone().into());
        m.insert("tray".into(), self.tray.clone().into());
        Value::Object(m)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct AppSettings {
    pub visual: VisualSettings,
    pub layout: LayoutSettings,
    pub windows: WindowsSettings,
    pub sticks: StickSettings,
    /// Every other top-level key, in file order (`migrations` among them).
    pub extra: Map<String, Value>,
}

const SECTIONS: [&str; 4] = ["visual", "layout", "windows", "sticks"];
/// Sections of removed features, dropped on load so they cannot linger.
const RETIRED: [&str; 2] = ["map", "controls"];
const MIGRATIONS: &str = "migrations";

impl AppSettings {
    pub fn normalize(raw: Option<&Value>) -> Self {
        let Some(raw) = obj(raw) else {
            return Self::default();
        };
        Self {
            visual: VisualSettings::normalize(raw.get("visual")),
            layout: LayoutSettings::normalize(raw.get("layout")),
            windows: WindowsSettings::normalize(raw.get("windows")),
            sticks: StickSettings::normalize(raw.get("sticks")),
            extra: raw
                .iter()
                .filter(|(k, _)| {
                    !SECTIONS.contains(&k.as_str()) && !RETIRED.contains(&k.as_str())
                })
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect(),
        }
    }

    pub fn to_json(&self) -> Value {
        let mut m = Map::new();
        m.insert("visual".into(), self.visual.to_json());
        m.insert("layout".into(), self.layout.to_json());
        m.insert("windows".into(), self.windows.to_json());
        m.insert("sticks".into(), self.sticks.to_json());
        for (k, v) in &self.extra {
            m.insert(k.clone(), v.clone());
        }
        Value::Object(m)
    }

    pub fn has_migration(&self, name: &str) -> bool {
        self.extra
            .get(MIGRATIONS)
            .and_then(Value::as_array)
            .is_some_and(|a| a.iter().any(|m| m.as_str() == Some(name)))
    }

    pub fn add_migration(&mut self, name: &str) {
        let mut done = match self.extra.get(MIGRATIONS) {
            Some(Value::Array(a)) => a.clone(),
            _ => Vec::new(),
        };
        done.push(name.into());
        self.extra.insert(MIGRATIONS.into(), Value::Array(done));
    }
}

const APP_DIR: [&str; 2] = ["PWRUP", "CompGpui"];
pub const FILE_NAME: &str = "settings.json";

/// The per-OS user data dir (as Godot's custom user dir `PWRUP/CompDashboard`,
/// in a sibling folder so the two ports never fight over one file):
/// `%APPDATA%` on Windows, `~/Library/Application Support` on macOS,
/// `$XDG_DATA_HOME` or `~/.local/share` elsewhere.
pub fn default_app_settings_path() -> Option<PathBuf> {
    app_settings_path_for(current_os(), |k| std::env::var_os(k).map(PathBuf::from))
}

fn current_os() -> &'static str {
    if cfg!(windows) {
        "windows"
    } else if cfg!(target_os = "macos") {
        "macos"
    } else {
        "linux"
    }
}

pub fn app_settings_path_for(os: &str, env: impl Fn(&str) -> Option<PathBuf>) -> Option<PathBuf> {
    let nonempty = |k: &str| env(k).filter(|p| !p.as_os_str().is_empty());
    let base = match os {
        "windows" => nonempty("APPDATA"),
        "macos" => nonempty("HOME").map(|h| h.join("Library").join("Application Support")),
        _ => nonempty("XDG_DATA_HOME").or_else(|| nonempty("HOME").map(|h| h.join(".local").join("share"))),
    }?;
    Some(base.join(APP_DIR[0]).join(APP_DIR[1]).join(FILE_NAME))
}

/// Where earlier builds kept the layout on its own, before the
/// layout became a section of the settings file: `comp-gpui/layout.json`
/// under `%APPDATA%`, `~/Library/Application Support`, or `$XDG_CONFIG_HOME`
/// (`~/.config`).
pub fn legacy_layout_path() -> Option<PathBuf> {
    legacy_layout_path_for(current_os(), |k| std::env::var_os(k).map(PathBuf::from))
}

pub fn legacy_layout_path_for(os: &str, env: impl Fn(&str) -> Option<PathBuf>) -> Option<PathBuf> {
    let nonempty = |k: &str| env(k).filter(|p| !p.as_os_str().is_empty());
    let base = match os {
        "windows" => nonempty("APPDATA"),
        "macos" => nonempty("HOME").map(|h| h.join("Library").join("Application Support")),
        _ => nonempty("XDG_CONFIG_HOME").or_else(|| nonempty("HOME").map(|h| h.join(".config"))),
    }?;
    Some(base.join("comp-gpui").join("layout.json"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn n<T>(f: fn(Option<&Value>) -> T, v: Value) -> T {
        f(Some(&v))
    }

    #[test]
    fn visual_normalization() {
        assert_eq!(VisualSettings::normalize(None), VisualSettings { backdrop_blur: true, render_scale: 1.0, stick_leds: true });
        assert_eq!(
            n(VisualSettings::normalize, json!({"render_scale": 0.5, "msaa": 4, "backdrop_blur": false, "stick_leds": false})),
            VisualSettings { backdrop_blur: false, render_scale: 0.5, stick_leds: false }
        );
        assert_eq!(
            n(VisualSettings::normalize, json!({"render_scale": 0.6, "backdrop_blur": "no"})),
            VisualSettings::default(),
            "only the listed values"
        );
        assert_eq!(n(normalize_render_scale, json!(0.25)), 0.25);
        assert_eq!(n(normalize_render_scale, json!("0.25")), 1.0);
    }

    #[test]
    fn layout_normalization() {
        let l = n(LayoutSettings::normalize, json!({"pinned": ["howard", "howard", "auto"], "tray": ["howard", "auto"]}));
        assert_eq!(l.pinned, ["howard", "auto"]);
        assert_eq!(l.tray, ["howard", "auto", "settings"], "tray completed");
        let l = n(LayoutSettings::normalize, json!({"pinned": [], "tray": "junk"}));
        assert!(l.pinned.is_empty(), "an empty dock is allowed");
        assert_eq!(l.tray, APPS);
        assert_eq!(n(LayoutSettings::normalize, json!("junk")), LayoutSettings::default());
        assert_eq!(n(LayoutSettings::normalize, json!({"tray": []})).pinned, ["auto", "settings"], "missing dock is the default");
        assert_eq!(l.normalized(), l, "round trip");
    }

    #[test]
    fn old_layouts_lose_deleted_apps() {
        let l = n(LayoutSettings::normalize, json!({
            "rail": ["robot3d", "effects", "howard", "auto", "record", "settings", "visual"],
            "dock": ["robot3d", "visual", "effects", "howard", "auto", "settings"],
        }));
        assert_eq!(l.pinned, ["howard", "auto", "settings"], "more than five pinned, three of them gone, one merged");
        assert_eq!(l.tray, ["settings", "howard", "auto"]);
        let l = n(LayoutSettings::normalize, json!({"rail": ["robot3d", "effects"]}));
        assert!(l.pinned.is_empty());
        assert_eq!(l.to_json(), json!({"pinned": [], "tray": APPS}), "saved under the new names");
    }

    #[test]
    fn visual_settings_becomes_a_tab_of_settings() {
        let layout = |pinned: Value, tray: Value| n(LayoutSettings::normalize, json!({"pinned": pinned, "tray": tray}));
        let l = layout(json!(["howard", "visual"]), json!(["auto", "settings", "howard", "visual"]));
        assert_eq!(l.pinned, ["howard", "settings"], "Settings takes the dock slot Visual had");
        assert_eq!(l.tray, ["auto", "settings", "howard"]);

        let l = layout(json!(["visual", "auto", "settings"]), json!(["auto", "settings", "howard", "visual"]));
        assert_eq!(l.pinned, ["settings", "auto"], "both pinned: one Settings, in the first of their slots");

        let l = layout(json!(["auto", "settings", "visual"]), json!([]));
        assert_eq!(l.pinned, ["auto", "settings"]);

        let l = layout(json!(["auto"]), json!(["visual", "howard", "auto", "settings"]));
        assert_eq!(l.pinned, ["auto"], "unpinned stays unpinned");
        assert_eq!(l.tray, ["settings", "howard", "auto"], "Settings takes the tray place Visual had");

        let l = layout(json!(["howard", "auto"]), json!(["howard", "settings", "auto"]));
        assert_eq!(l.pinned, ["howard", "auto"], "neither: nothing moves");
        assert_eq!(l.tray, ["howard", "settings", "auto"]);

        let old = n(LayoutSettings::normalize, json!({"rail": ["visual"], "dock": ["visual", "auto"]}));
        assert_eq!(old.pinned, ["settings"]);
        assert_eq!(old.tray, ["settings", "auto", "howard"]);

        for raw in [
            json!({"pinned": ["visual"], "tray": ["howard", "visual"]}),
            json!({"pinned": ["settings", "visual"], "tray": []}),
            json!({"pinned": [], "tray": ["visual"]}),
            json!({"pinned": ["auto", "howard"], "tray": ["auto", "settings", "howard"]}),
        ] {
            let once = n(LayoutSettings::normalize, raw);
            assert_eq!(once.normalized(), once, "idempotent");
            let file = AppSettings::normalize(Some(&json!({"layout": once.to_json()})));
            assert_eq!(file.layout, once, "and it saves without the old id");
            assert!(!once.to_json().to_string().contains("visual"));
        }
    }

    #[test]
    fn pinned_apps_stop_at_the_limit() {
        let known = ["a", "b", "c", "d", "e", "f", "g"];
        let raw = json!(["g", "a", "x", "a", "b", "c", "d", "e"]);
        assert_eq!(sanitize_ids(Some(&raw), &known, MAX_PINNED), ["g", "a", "b", "c", "d"]);
    }

    #[test]
    fn settings_of_removed_features_are_dropped() {
        let s = AppSettings::normalize(Some(&json!({
            "map": {"mode": "driver", "angle": 0.9, "zoom": 0.0},
            "controls": {"selected_auto": "A", "intake_speed": 0.42},
        })));
        let out = s.to_json();
        assert!(out.get("map").is_none(), "a saved driver camera is gone");
        assert!(out.get("controls").is_none(), "and so is the auto once kept here");
    }

    #[test]
    fn sticks_map_serials_to_roles() {
        let s = n(StickSettings::normalize, json!({"rotation_serial": " A1 ", "driving_serial": "B2"}));
        assert_eq!(s, StickSettings { rotation_serial: "A1".into(), driving_serial: "B2".into() });
        assert!(s.is_rotation("A1"));
        assert!(!s.is_rotation("B2") && !s.is_rotation("C3") && !s.is_rotation(""));
        let both = n(StickSettings::normalize, json!({"rotation_serial": "A1", "driving_serial": "A1"}));
        assert!(!both.is_rotation("A1"), "a serial on both lists drives");
        assert_eq!(n(StickSettings::normalize, json!({"rotation_serial": 5})), StickSettings::default());
        assert_eq!(StickSettings::normalize(Some(&s.to_json())), s);
    }

    #[test]
    fn windows_section_normalizes() {
        assert_eq!(WindowsSettings::normalize(None), WindowsSettings { hud_screen: -1, touch_screen: -1 });
        assert_eq!(n(WindowsSettings::normalize, json!({"hud_screen": 1, "touch_screen": 0})), WindowsSettings { hud_screen: 1, touch_screen: 0 });
        assert_eq!(n(WindowsSettings::normalize, json!({"hud_screen": 1.5, "touch_screen": "2"})), WindowsSettings::default());
        assert_eq!(n(WindowsSettings::normalize, json!({"hud_screen": 99, "touch_screen": -9})), WindowsSettings { hud_screen: 7, touch_screen: -1 });
        assert_eq!(n(WindowsSettings::normalize, json!({"hud_screen": 2.0})).hud_screen, 2);
    }

    #[test]
    fn unknown_sections_survive_and_order_is_stable() {
        let raw = json!({"zzz": {"a": 1}, "visual": {"render_scale": 0.5}, "migrations": ["m1"]});
        let s = AppSettings::normalize(Some(&raw));
        assert!(s.has_migration("m1") && !s.has_migration("m2"));
        let out = s.to_json();
        let keys: Vec<&String> = out.as_object().unwrap().keys().collect();
        assert_eq!(keys, ["visual", "layout", "windows", "sticks", "zzz", "migrations"]);
        assert_eq!(out["zzz"], json!({"a": 1}));
        assert_eq!(AppSettings::normalize(Some(&out)), s, "round trip");
        assert_eq!(AppSettings::normalize(Some(&json!([1]))), AppSettings::default());
    }

    #[test]
    fn user_data_dir_per_os() {
        let env = |k: &str| match k {
            "APPDATA" => Some(PathBuf::from("C:/Users/d/AppData/Roaming")),
            "HOME" => Some(PathBuf::from("/home/d")),
            _ => None,
        };
        assert_eq!(app_settings_path_for("windows", env), Some(PathBuf::from("C:/Users/d/AppData/Roaming/PWRUP/CompGpui/settings.json")));
        assert_eq!(app_settings_path_for("macos", env), Some(PathBuf::from("/home/d/Library/Application Support/PWRUP/CompGpui/settings.json")));
        assert_eq!(app_settings_path_for("linux", env), Some(PathBuf::from("/home/d/.local/share/PWRUP/CompGpui/settings.json")));
        assert_eq!(app_settings_path_for("windows", |_| None), None);
        assert_eq!(legacy_layout_path_for("macos", env), Some(PathBuf::from("/home/d/Library/Application Support/comp-gpui/layout.json")));
        assert_eq!(legacy_layout_path_for("linux", env), Some(PathBuf::from("/home/d/.config/comp-gpui/layout.json")));
        assert_eq!(legacy_layout_path_for("windows", env), Some(PathBuf::from("C:/Users/d/AppData/Roaming/comp-gpui/layout.json")));
    }
}
