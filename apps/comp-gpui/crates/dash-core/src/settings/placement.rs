//! Where each window goes, as a pure function of the display list
//! (apps/comp-godot/app/window_placement.gd):
//! - an override display index from the settings wins when it exists;
//! - otherwise each window takes the display of exactly its design size,
//!   [`HUD_SIZE`] or [`TOUCH_SIZE`], fullscreen. The portrait touchscreen
//!   matches only once the OS rotates it: a window cannot rotate itself;
//! - two windows sharing a single display both stay windowed (a dev laptop);
//! - a display is never given to two windows: the first claim wins (HUD first);
//! - when displays come and go, a window that lost its display becomes an
//!   ordinary one on another display and returns once its own is back.
//!
//! Display sizes are logical, so a scaled display matches when its logical
//! size times a common Windows scale factor is the design size.

use super::app::WindowsSettings;

pub const HUD_SIZE: (f32, f32) = (1920.0, 1080.0);
/// The touchscreen's resolution. Its window, layout and display matching all
/// follow this one value.
pub const TOUCH_SIZE: (f32, f32) = (720.0, 1920.0);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowKey {
    Hud,
    Touch,
}

impl WindowKey {
    pub const ORDER: [WindowKey; 2] = [WindowKey::Hud, WindowKey::Touch];

    pub fn design(self) -> (f32, f32) {
        match self {
            WindowKey::Hud => HUD_SIZE,
            WindowKey::Touch => TOUCH_SIZE,
        }
    }

    fn override_index(self, o: &WindowsSettings) -> i32 {
        match self {
            WindowKey::Hud => o.hud_screen,
            WindowKey::Touch => o.touch_screen,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Plan {
    Fullscreen { screen: usize, reason: String },
    Windowed { reason: String },
}

impl Plan {
    pub fn reason(&self) -> &str {
        match self {
            Plan::Fullscreen { reason, .. } | Plan::Windowed { reason } => reason,
        }
    }
}

const SCALES: [f32; 5] = [1.0, 1.25, 1.5, 1.75, 2.0];

pub fn fits_design(logical: (f32, f32), key: WindowKey) -> bool {
    let (w, h) = key.design();
    SCALES
        .iter()
        .any(|k| (logical.0 * k - w).abs() < 1.0 && (logical.1 * k - h).abs() < 1.0)
}

/// In desktop coordinates: y grows downwards and the primary display starts at (0, 0).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// Windows counts an invisible resize border into a window's frame, so a snapped or maximized
/// window reaches past its display.
const SLACK: f32 = 16.0;

impl Rect {
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    fn holds(&self, o: &Rect) -> bool {
        o.x >= self.x - SLACK
            && o.y >= self.y - SLACK
            && o.x + o.w <= self.x + self.w + SLACK
            && o.y + o.h <= self.y + self.h + SLACK
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Screen {
    /// Survives a replug where the OS allows it, unlike the display's index.
    pub id: u128,
    /// Logical.
    pub size: (f32, f32),
    pub frame: Rect,
    /// `frame` without the menu bar, Dock or taskbar.
    pub work: Rect,
}

/// The display a window first covered. The window leaves when that display goes and returns when
/// it is back, even if the remaining displays were renumbered in between.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Home {
    id: u128,
    size: (f32, f32),
    /// The override the display was chosen by; changing the setting voids this home.
    index: i32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Window {
    pub key: WindowKey,
    pub home: Option<Home>,
    /// Where it is now, if it is an ordinary window.
    pub windowed_at: Option<Rect>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Arranged {
    pub key: WindowKey,
    pub plan: Plan,
    /// The display it covers or belongs on.
    pub screen: Option<usize>,
    /// Already an ordinary window in full view, so it can be left alone.
    pub stay: bool,
    pub home: Option<Home>,
}

/// Decides for every open window whether it covers a display and which display it goes on. The
/// result follows [`WindowKey::ORDER`]. With `windowed_only` no window covers a display.
pub fn arrange(
    screens: &[Screen],
    windows: &[Window],
    overrides: &WindowsSettings,
    windowed_only: bool,
) -> Vec<Arranged> {
    let windows: Vec<Window> = WindowKey::ORDER
        .into_iter()
        .filter_map(|k| windows.iter().find(|w| w.key == k).copied())
        .collect();
    let index = |w: usize| windows[w].key.override_index(overrides);
    let homes: Vec<Option<Home>> = (0..windows.len())
        .map(|w| windows[w].home.filter(|h| h.index == index(w)))
        .collect();
    let mut covers = if windowed_only {
        vec![None; windows.len()]
    } else {
        claim(screens, &windows, &homes, overrides)
    };

    let primary = screens
        .iter()
        .position(|s| (s.frame.x, s.frame.y) == (0.0, 0.0))
        .unwrap_or(0);
    let mut shares = None;
    let displaced = (0..windows.len()).any(|w| covers[w].is_none() && homes[w].is_some());
    if displaced && (0..screens.len()).all(|i| covers.contains(&Some(i))) {
        // A window that lost its display would be hidden under the fullscreen one.
        shares = covers.iter().position(|c| *c == Some(primary));
        if let Some(w) = shares {
            covers[w] = None;
        }
    }
    let covered = |i: usize| covers.contains(&Some(i));
    let free = std::iter::once(primary)
        .chain(0..screens.len())
        .find(|&i| i < screens.len() && !covered(i))
        .or((!screens.is_empty()).then_some(primary));

    (0..windows.len())
        .map(|w| {
            let key = windows[w].key;
            if let Some(screen) = covers[w] {
                let chosen = index(w) >= 0 && (homes[w].is_some() || index(w) as usize == screen);
                let reason = if chosen { "override" } else { "exact size" };
                return Arranged {
                    key,
                    plan: Plan::Fullscreen {
                        screen,
                        reason: reason.into(),
                    },
                    screen: Some(screen),
                    stay: false,
                    home: homes[w].or(Some(Home {
                        id: screens[screen].id,
                        size: screens[screen].size,
                        index: index(w),
                    })),
                };
            }
            let in_view = windows[w].windowed_at.and_then(|at| {
                (0..screens.len()).find(|&i| !covered(i) && screens[i].work.holds(&at))
            });
            let (dw, dh) = key.design();
            let reason = if windowed_only {
                "--windowed".into()
            } else if shares == Some(w) || (screens.len() <= 1 && windows.len() > 1) {
                "single screen".into()
            } else {
                format!("no {dw}x{dh} display")
            };
            Arranged {
                key,
                plan: Plan::Windowed { reason },
                screen: in_view.or(free),
                stay: in_view.is_some(),
                home: homes[w],
            }
        })
        .collect()
}

fn claim(
    screens: &[Screen],
    windows: &[Window],
    homes: &[Option<Home>],
    overrides: &WindowsSettings,
) -> Vec<Option<usize>> {
    let mut covers: Vec<Option<usize>> = vec![None; windows.len()];
    let find = |covers: &[Option<usize>], ok: &dyn Fn(usize, &Screen) -> bool| {
        (0..screens.len()).find(|&i| !covers.contains(&Some(i)) && ok(i, &screens[i]))
    };
    let index = |w: usize| windows[w].key.override_index(overrides);
    let overridden: Vec<usize> = (0..windows.len()).filter(|&w| index(w) >= 0).collect();

    // Windows can hand a lost display's name to another one, so an id counts for more together
    // with the size. Alone it still means a display that changed resolution.
    for pass in 0..3 {
        for &w in &overridden {
            let Some(home) = homes[w].filter(|_| covers[w].is_none()) else {
                continue;
            };
            let others_home = |s: &Screen| {
                (0..homes.len()).any(|o| o != w && homes[o].is_some_and(|h| h.id == s.id))
            };
            covers[w] = find(&covers, &|_, s| match pass {
                0 => s.id == home.id && s.size == home.size,
                1 => s.size == home.size && !others_home(s),
                _ => s.id == home.id,
            });
        }
    }
    for &w in overridden.iter().filter(|&&w| homes[w].is_none()) {
        covers[w] = find(&covers, &|i, _| i == index(w) as usize);
    }

    if screens.len() <= 1 && windows.len() > 1 {
        return covers;
    }
    for w in 0..windows.len() {
        if covers[w].is_some() {
            continue;
        }
        let fits = |s: &Screen| fits_design(s.size, windows[w].key);
        covers[w] = find(&covers, &|_, s| fits(s) && homes[w].is_some_and(|h| h.id == s.id))
            .or_else(|| find(&covers, &|_, s| fits(s)));
    }
    covers
}

#[cfg(test)]
mod tests {
    use super::*;
    use WindowKey::{Hud, Touch};

    const LAPTOP: (f32, f32) = (1366.0, 768.0);
    const HUD: (f32, f32) = HUD_SIZE;
    const TOUCH: (f32, f32) = TOUCH_SIZE;
    const BOTH: [WindowKey; 2] = [Hud, Touch];

    fn auto() -> WindowsSettings {
        WindowsSettings::default()
    }

    fn ov(hud: i32, touch: i32) -> WindowsSettings {
        WindowsSettings {
            hud_screen: hud,
            touch_screen: touch,
        }
    }

    fn plan(sizes: &[(f32, f32)], keys: &[WindowKey], o: &WindowsSettings) -> Vec<(WindowKey, Plan)> {
        let mut x = 0.0;
        let screens: Vec<Screen> = sizes
            .iter()
            .enumerate()
            .map(|(i, &size)| {
                x += size.0;
                screen_at(i as u128, x - size.0, size)
            })
            .collect();
        let windows: Vec<Window> = keys.iter().map(|k| opened(*k)).collect();
        arrange(&screens, &windows, o, false)
            .into_iter()
            .map(|a| (a.key, a.plan))
            .collect()
    }

    fn opened(key: WindowKey) -> Window {
        Window { key, home: None, windowed_at: None }
    }

    fn screen_at(id: u128, x: f32, (w, h): (f32, f32)) -> Screen {
        Screen {
            id,
            size: (w, h),
            frame: Rect::new(x, 0.0, w, h),
            work: Rect::new(x, 30.0, w, h - 30.0),
        }
    }

    /// The app between display changes: what `arrange` decided is what it is fed next.
    struct Desk {
        windows: Vec<Window>,
        overrides: WindowsSettings,
    }

    impl Desk {
        fn new(overrides: WindowsSettings) -> Self {
            Self { windows: BOTH.map(opened).to_vec(), overrides }
        }

        /// Returns the display each window covers, after checking that every window is in view.
        fn show(&mut self, screens: &[Screen]) -> [Option<u128>; 2] {
            let out = arrange(screens, &self.windows, &self.overrides, false);
            let covered: Vec<usize> = out.iter().filter_map(|a| screen(&a.plan)).collect();
            for (a, w) in out.iter().zip(&mut self.windows) {
                w.home = a.home;
                if screen(&a.plan).is_some() {
                    w.windowed_at = None;
                    continue;
                }
                let on = a.screen.expect("a display for every window");
                assert!(!covered.contains(&on), "{:?} is hidden under a fullscreen window", a.key);
                let work = screens[on].work;
                if !a.stay {
                    w.windowed_at = Some(Rect::new(work.x + 24.0, work.y + 24.0, 200.0, 400.0));
                }
                assert!(work.holds(&w.windowed_at.unwrap()));
            }
            [0, 1].map(|i| screen(&out[i].plan).map(|s| screens[s].id))
        }
    }

    const HUD_ID: u128 = 10;
    const TOUCH_ID: u128 = 20;
    const LAPTOP_ID: u128 = 30;

    fn laptop() -> Screen {
        screen_at(LAPTOP_ID, 0.0, LAPTOP)
    }

    fn touch() -> Screen {
        screen_at(TOUCH_ID, LAPTOP.0, TOUCH)
    }

    fn hud() -> Screen {
        screen_at(HUD_ID, LAPTOP.0 + TOUCH.0, HUD)
    }

    fn get(p: &[(WindowKey, Plan)], k: WindowKey) -> &Plan {
        &p.iter().find(|(key, _)| *key == k).unwrap().1
    }

    fn screen(p: &Plan) -> Option<usize> {
        match p {
            Plan::Fullscreen { screen, .. } => Some(*screen),
            Plan::Windowed { .. } => None,
        }
    }

    #[test]
    fn exact_sizes_pick_the_displays() {
        let p = plan(&[HUD, TOUCH], &BOTH, &auto());
        assert_eq!(*get(&p, Hud), Plan::Fullscreen { screen: 0, reason: "exact size".into() });
        assert_eq!(screen(get(&p, Touch)), Some(1));
    }

    #[test]
    fn reversed_order_follows_the_sizes() {
        let p = plan(&[TOUCH, HUD], &BOTH, &auto());
        assert_eq!(screen(get(&p, Hud)), Some(1));
        assert_eq!(screen(get(&p, Touch)), Some(0));
    }

    #[test]
    fn driver_station_with_laptop_panel() {
        let p = plan(&[LAPTOP, TOUCH, HUD], &BOTH, &auto());
        assert_eq!(screen(get(&p, Hud)), Some(2));
        assert_eq!(screen(get(&p, Touch)), Some(1));
    }

    #[test]
    fn single_screen_gives_two_windowed_windows() {
        for s in [LAPTOP, HUD] {
            let p = plan(&[s], &BOTH, &auto());
            assert_eq!(*get(&p, Hud), Plan::Windowed { reason: "single screen".into() });
            assert_eq!(screen(get(&p, Touch)), None);
        }
        assert_eq!(screen(get(&plan(&[], &BOTH, &auto()), Hud)), None, "no screens at all");
    }

    #[test]
    fn one_window_per_process_still_tiles_on_a_single_screen() {
        assert_eq!(screen(get(&plan(&[HUD], &[Hud], &auto()), Hud)), Some(0), "--screen=hud on a 1080p display");
        assert_eq!(screen(get(&plan(&[LAPTOP], &[Hud], &auto()), Hud)), None, "--screen=hud on a laptop panel");
        let t = plan(&[HUD, TOUCH], &[Touch], &auto());
        assert_eq!(t.len(), 1);
        assert_eq!(screen(get(&t, Touch)), Some(1));
    }

    #[test]
    fn missing_display_leaves_that_window_windowed() {
        let p = plan(&[LAPTOP, HUD], &BOTH, &auto());
        assert_eq!(screen(get(&p, Hud)), Some(1));
        assert_eq!(*get(&p, Touch), Plan::Windowed { reason: "no 720x1920 display".into() });
    }

    #[test]
    fn settings_overrides_win() {
        let p = plan(&[HUD, TOUCH, LAPTOP], &BOTH, &ov(2, -1));
        assert_eq!(*get(&p, Hud), Plan::Fullscreen { screen: 2, reason: "override".into() });
        assert_eq!(screen(get(&p, Touch)), Some(1), "the other window still matches by size");
        let swapped = plan(&[HUD, TOUCH], &BOTH, &ov(1, 0));
        assert_eq!(screen(get(&swapped, Hud)), Some(1));
        assert_eq!(screen(get(&swapped, Touch)), Some(0));
        let single = plan(&[LAPTOP], &BOTH, &ov(-1, 0));
        assert_eq!(screen(get(&single, Touch)), Some(0), "an explicit override is honored on a single screen");
        assert_eq!(screen(get(&single, Hud)), None);
    }

    #[test]
    fn a_screen_is_never_given_twice() {
        let p = plan(&[HUD, TOUCH], &BOTH, &ov(1, 1));
        assert_eq!(screen(get(&p, Hud)), Some(1), "first claim wins");
        assert_eq!(screen(get(&p, Touch)), None, "touch's own display is taken");
        let q = plan(&[HUD, HUD, TOUCH], &BOTH, &ov(-1, 0));
        assert_eq!(screen(get(&q, Touch)), Some(0));
        assert_eq!(screen(get(&q, Hud)), Some(1), "HUD takes the next exact match");
    }

    #[test]
    fn out_of_range_override_falls_back_to_auto() {
        let p = plan(&[HUD, TOUCH], &BOTH, &ov(5, -1));
        assert_eq!(*get(&p, Hud), Plan::Fullscreen { screen: 0, reason: "exact size".into() });
    }

    #[test]
    fn scaled_displays_match_by_logical_size() {
        assert!(fits_design((1536.0, 864.0), Hud), "1920x1080 at 125%");
        assert!(fits_design((480.0, 1280.0), Touch), "720x1920 at 150%");
        assert!(!fits_design(LAPTOP, Hud));
    }

    #[test]
    fn the_touchscreen_matches_in_portrait_only() {
        let sideways = (TOUCH.1, TOUCH.0);
        assert!(!fits_design(sideways, Touch), "not rotated in the OS yet");
        let p = plan(&[HUD, sideways], &BOTH, &auto());
        assert_eq!(screen(get(&p, Hud)), Some(0));
        assert_eq!(screen(get(&p, Touch)), None);
        let strip = (1920.0, 515.0);
        assert_eq!(screen(get(&plan(&[HUD, strip], &BOTH, &auto()), Touch)), None, "the old landscape strip");
    }

    #[test]
    fn an_unplugged_touchscreen_window_parks_and_returns() {
        let mut d = Desk::new(auto());
        assert_eq!(d.show(&[laptop(), touch()]), [None, Some(TOUCH_ID)]);
        let hud_at = d.windows[0].windowed_at;
        assert_eq!(d.show(&[laptop()]), [None, None]);
        assert_eq!(d.windows[0].windowed_at, hud_at, "the other window is not moved");
        assert_eq!(d.show(&[laptop(), touch()]), [None, Some(TOUCH_ID)]);
    }

    #[test]
    fn each_window_parks_on_the_laptop_panel_and_returns() {
        let mut d = Desk::new(auto());
        let all = [laptop(), touch(), hud()];
        let both = [Some(HUD_ID), Some(TOUCH_ID)];
        assert_eq!(d.show(&all), both);
        assert_eq!(d.show(&[laptop(), hud()]), [Some(HUD_ID), None]);
        assert_eq!(d.show(&all), both);
        assert_eq!(d.show(&[laptop(), touch()]), [None, Some(TOUCH_ID)]);
        assert_eq!(d.show(&all), both);
        assert_eq!(d.show(&[laptop()]), [None, None]);
        assert_eq!(d.show(&all), both);
        assert_eq!(d.show(&all), both, "a replug too quick to be seen changes nothing");
    }

    #[test]
    fn the_last_display_is_shared_by_two_ordinary_windows() {
        for o in [auto(), ov(0, -1), ov(0, 1)] {
            let mut d = Desk::new(o);
            let both_screens = [
                screen_at(HUD_ID, 0.0, HUD),
                screen_at(TOUCH_ID, HUD.0, TOUCH),
            ];
            let both = [Some(HUD_ID), Some(TOUCH_ID)];
            assert_eq!(d.show(&both_screens), both);
            assert_eq!(d.show(&both_screens[..1]), [None, None]);
            assert_eq!(d.show(&both_screens), both);
            assert_eq!(d.show(&[screen_at(TOUCH_ID, 0.0, TOUCH)]), [None, None]);
            assert_eq!(d.show(&both_screens), both);
        }
    }

    #[test]
    fn an_override_does_not_slide_to_the_display_that_took_its_index() {
        let mut d = Desk::new(ov(-1, 1));
        let both = [Some(HUD_ID), Some(TOUCH_ID)];
        assert_eq!(d.show(&[laptop(), touch(), hud()]), both);
        assert_eq!(d.show(&[laptop(), hud()]), [Some(HUD_ID), None]);
        assert_eq!(d.show(&[laptop(), hud(), touch()]), both, "replugged as the last display");
        let renamed = Screen { id: 99, ..touch() };
        assert_eq!(d.show(&[laptop(), hud(), renamed]), [Some(HUD_ID), Some(99)]);
        d.overrides = ov(-1, 0);
        assert_eq!(
            d.show(&[laptop(), hud(), touch()]),
            [Some(HUD_ID), Some(LAPTOP_ID)],
            "a new setting wins"
        );
    }

    #[test]
    fn a_resolution_change_is_followed() {
        let sideways = screen_at(TOUCH_ID, LAPTOP.0, (TOUCH.1, TOUCH.0));
        let mut d = Desk::new(auto());
        d.show(&[laptop(), touch(), hud()]);
        assert_eq!(d.show(&[laptop(), sideways, hud()]), [Some(HUD_ID), None]);
        assert_eq!(d.show(&[laptop(), touch(), hud()]), [Some(HUD_ID), Some(TOUCH_ID)]);
        let mut d = Desk::new(ov(-1, 1));
        d.show(&[laptop(), touch(), hud()]);
        assert_eq!(
            d.show(&[laptop(), sideways, hud()]),
            [Some(HUD_ID), Some(TOUCH_ID)],
            "an override ignores the size"
        );
    }

    #[test]
    fn a_window_returns_to_its_own_display_among_equals() {
        let spare = screen_at(40, 5000.0, HUD);
        let mut d = Desk::new(auto());
        d.show(&[laptop(), touch(), hud()]);
        assert_eq!(d.show(&[laptop(), touch(), spare])[0], Some(40));
        assert_eq!(d.show(&[laptop(), touch(), spare, hud()])[0], Some(HUD_ID));
    }

    #[test]
    fn ordinary_windows_move_only_when_out_of_view() {
        let at = |x: f32, y: f32| Window {
            windowed_at: Some(Rect::new(x, y, 400.0, 300.0)),
            ..opened(Hud)
        };
        let one = |w: Window, s: &[Screen]| arrange(s, &[w], &auto(), true).remove(0);
        assert!(one(at(100.0, 100.0), &[laptop()]).stay);
        assert!(one(at(1400.0, 100.0), &[laptop(), touch()]).stay, "on the second display");
        assert!(!one(at(1400.0, 100.0), &[laptop()]).stay, "its display is gone");
        assert!(!one(at(100.0, 600.0), &[laptop()]).stay, "the display shrank");
        assert!(!one(at(100.0, 0.0), &[laptop()]).stay, "under the menu bar");
        let none = one(at(100.0, 100.0), &[]);
        assert_eq!((none.screen, none.stay), (None, false), "no displays at all");
    }
}
