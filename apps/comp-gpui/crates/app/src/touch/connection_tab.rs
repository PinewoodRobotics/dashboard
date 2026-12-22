use dash_core::settings::connection::{
    Drafts, Field, TIMEOUT_UI_MAX_S, TIMEOUT_UI_MIN_S, evaluate_form,
};
use gpui_kit::*;

use super::TouchScreen;
use super::settings_tab::{Tone, header, info_box, page};
use crate::mock::{ConnectionSettings, MockData};
use crate::settings;
use crate::widgets::{Button, ButtonStyle, Slider, TextInput};

const VALUE_LABEL: &str = "{v}s: close stuck connections after this many seconds";
const WRITE_FAILED: &str = "Could not write the settings file";

/// The drafts and the saved settings they were loaded from: when the saved
/// settings change (an edit by another app), so do the drafts nobody edited.
pub(super) struct FormState {
    drafts: Drafts,
    base: ConnectionSettings,
    save_error: String,
}

/// Godot's _load_drafts after Save and Reset: the drafts show the saved
/// settings even when the write changed nothing or failed.
fn write(
    next: &ConnectionSettings,
    state: &Entity<FormState>,
    data: &Entity<MockData>,
    cx: &mut App,
) {
    let (state, data) = (state.clone(), data.clone());
    let sent = state.read(cx).drafts.clone();
    settings::save_connection(next, cx, move |r, cx| {
        if let Err(e) = &r {
            eprintln!("comp-gpui: settings: {e}");
        }
        let saved = data.read(cx).connection.clone();
        state.update(cx, |s, cx| {
            if s.drafts == sent {
                s.drafts = Drafts::from(&saved);
            }
            s.base = saved;
            s.save_error = if r.is_ok() {
                String::new()
            } else {
                WRITE_FAILED.into()
            };
            cx.notify();
        });
    });
}

pub(super) fn form_state(
    ts: &TouchScreen,
    key: u64,
    window: &mut Window,
    cx: &mut Context<TouchScreen>,
) -> Entity<FormState> {
    let saved = ts.data.read(cx).connection.clone();
    window.use_keyed_state(("settings-drafts", key), cx, |_, _| FormState {
        drafts: Drafts::from(&saved),
        base: saved.clone(),
        save_error: String::new(),
    })
}

/// TouchscreenSettingsPanel.tsx as the Godot port shows it: the Autobahn
/// section is dropped (there is no Autobahn), and Diagnostics and Autos
/// follow the web's. Save and Reset write the shared settings file.
pub(super) fn render(
    ts: &TouchScreen,
    key: u64,
    state: Entity<FormState>,
    cx: &mut Context<TouchScreen>,
) -> Div {
    let data = ts.data.clone();
    let saved = data.read(cx).connection.clone();
    state.update(cx, |s, _| {
        if s.base != saved {
            s.drafts.follow(&s.base, &saved);
            s.base = saved.clone();
        }
    });
    let d = state.read(cx).drafts.clone();
    let save_error = state.read(cx).save_error.clone();
    let form = evaluate_form(&d, &saved);
    let snapshot: MockData = data.read(cx).clone();
    let connected = snapshot.nt_connected();

    let set = |f: fn(&mut Drafts, String)| {
        let state = state.clone();
        move |v: String, _: &mut Window, cx: &mut App| {
            state.update(cx, |s, cx| {
                f(&mut s.drafts, v);
                cx.notify();
            })
        }
    };
    let field =
        |id: &str, caption: &str, value: &str, placeholder: &str, numeric: bool, invalid: bool| {
            TextInput::new(SharedString::from(format!("{id}-{key}")), value.to_owned())
                .label(caption.to_owned())
                .placeholder(placeholder.to_owned())
                .numeric(numeric)
                .invalid(invalid)
        };

    let mut buttons: Vec<AnyElement> = Vec::new();
    if !connected {
        let data = data.clone();
        buttons.push(
            Button::new(
                ("settings-reconnect", key),
                "Reconnect",
                ButtonStyle::Outline,
            )
            .on_tap(move |_, cx| {
                data.update(cx, |d, cx| {
                    d.request_reconnect();
                    cx.notify();
                })
            })
            .into_any_element(),
        );
    }
    {
        let state = state.clone();
        let data = data.clone();
        buttons.push(
            Button::new(("settings-reset", key), "Reset", ButtonStyle::Outline)
                .on_tap(move |_, cx| {
                    write(&ConnectionSettings::default(), &state, &data, cx);
                })
                .into_any_element(),
        );
    }
    {
        let state = state.clone();
        let data = data.clone();
        let next = form.next.clone();
        let enabled = form.save_enabled;
        buttons.push(
            Button::new(("settings-save", key), "Save", ButtonStyle::Primary)
                .disabled(!enabled)
                .on_tap(move |_, cx| {
                    if enabled {
                        write(&next, &state, &data, cx);
                    }
                })
                .into_any_element(),
        );
    }

    let diagnostics = snapshot.nt.rows();

    let state_timeout = state.clone();
    let sections = vec![
        (
            "NetworkTables",
            vec![
                field(
                    "settings-host",
                    "Robot NT Host / IP",
                    &d.host,
                    "10.47.65.2",
                    false,
                    form.is_invalid(Field::Host),
                )
                .on_change(set(|d, v| d.host = v))
                .into_any_element(),
                field(
                    "settings-port",
                    "NT Port",
                    &d.port,
                    "5810",
                    true,
                    form.is_invalid(Field::Port),
                )
                .on_change(set(|d, v| d.port = v))
                .into_any_element(),
            ],
        ),
        (
            "Connection",
            vec![
                Slider::new(("settings-timeout", key), d.reconnect_timeout_s)
                    .label("Reconnect Timeout")
                    .range(TIMEOUT_UI_MIN_S as f32, TIMEOUT_UI_MAX_S as f32)
                    .step(1.0)
                    .decimals(0)
                    .value_label(VALUE_LABEL)
                    .on_change(move |v, _, cx| {
                        state_timeout.update(cx, |s, cx| {
                            s.drafts.reconnect_timeout_s = v;
                            cx.notify();
                        })
                    })
                    .into_any_element(),
            ],
        ),
        (
            "Diagnostics",
            vec![info_box("NT Client", diagnostics).into_any_element()],
        ),
        (
            "Autos",
            vec![super::auto_tab::export_box(key, cx).into_any_element()],
        ),
    ];

    let ok = connected && save_error.is_empty();
    let status_text = if !save_error.is_empty() {
        save_error
    } else if connected {
        "Connected".into()
    } else {
        "Disconnected".into()
    };
    page(
        ("settings-page", key),
        connected,
        header(
            Some((
                if ok { Tone::Good } else { Tone::Bad },
                SharedString::from(status_text),
            )),
            buttons,
        ),
        sections,
    )
}
