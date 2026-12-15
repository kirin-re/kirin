//! Settings controls for extension-declared preferences.

use std::collections::BTreeMap;

use kirin_app::extensions::{FsAccess, Preference, PreferenceKind};
use zgui::prelude::*;
use zgui_ui::prelude::*;

use crate::Boxed;
use crate::extensions as desktop_ext;

pub(super) fn render_preference_row(
    ext_id: &str,
    pref: &Preference,
    stored: Option<&BTreeMap<String, serde_json::Value>>,
) -> AnyView {
    let ext_id = ext_id.to_owned();
    let pref_key = pref.key.clone();
    let label = pref.label.clone();
    let description = pref.description.clone();
    let raw = stored.and_then(|m| m.get(&pref.key));

    let wrap = |label: String, description: String, control: AnyView| -> AnyView {
        if description.is_empty() {
            AnyView::new(view! {
                SettingsItem(label = label) {
                    {control}
                }
            })
        } else {
            AnyView::new(view! {
                SettingsItem(label = label, description = description) {
                    {control}
                }
            })
        }
    };

    match &pref.kind {
        PreferenceKind::Toggle(default) => {
            let initial = raw.and_then(serde_json::Value::as_bool).unwrap_or(*default);
            let value = RwSignal::new_local(initial);
            let checked = Binding::controlled(
                Signal::derive_local(move || value.get()),
                move |on: bool| {
                    value.set(on);
                    desktop_ext::set_extension_preference(
                        &ext_id,
                        &pref_key,
                        Some(serde_json::Value::Bool(on)),
                    );
                },
            );
            wrap(
                label,
                description,
                AnyView::new(view! { Switch(checked = checked, size = SwitchSize::Sm) }),
            )
        }
        PreferenceKind::Number(num) => {
            let initial = raw
                .and_then(serde_json::Value::as_i64)
                .unwrap_or(num.default);
            let min = num.min;
            let max = num.max;
            let draft = RwSignal::new_local(initial.to_string());
            let binding = Binding::controlled(
                Signal::derive_local(move || draft.get()),
                move |next: String| {
                    draft.set(next.clone());
                    if let Ok(parsed) = next.trim().parse::<i64>() {
                        let in_min = min.is_none_or(|lo| parsed >= lo);
                        let in_max = max.is_none_or(|hi| parsed <= hi);
                        if in_min && in_max {
                            desktop_ext::set_extension_preference(
                                &ext_id,
                                &pref_key,
                                Some(serde_json::Value::Number(parsed.into())),
                            );
                        }
                    }
                },
            );
            wrap(
                label,
                description,
                AnyView::new(view! { Input(value = binding, class = "kirin-ext-win__number") }),
            )
        }
        PreferenceKind::Decimal(dec) => {
            let initial = raw
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(dec.default);
            let min = dec.min;
            let max = dec.max;
            let draft = RwSignal::new_local(initial.to_string());
            let binding = Binding::controlled(
                Signal::derive_local(move || draft.get()),
                move |next: String| {
                    draft.set(next.clone());
                    if let Ok(parsed) = next.trim().parse::<f64>()
                        && parsed.is_finite()
                        && min.is_none_or(|lo| parsed >= lo)
                        && max.is_none_or(|hi| parsed <= hi)
                        && let Some(num) = serde_json::Number::from_f64(parsed)
                    {
                        desktop_ext::set_extension_preference(
                            &ext_id,
                            &pref_key,
                            Some(serde_json::Value::Number(num)),
                        );
                    }
                },
            );
            wrap(
                label,
                description,
                AnyView::new(view! { Input(value = binding, class = "kirin-ext-win__number") }),
            )
        }
        PreferenceKind::Text(default) => {
            let initial = raw
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned)
                .unwrap_or_else(|| default.clone());
            let draft = RwSignal::new_local(initial);
            let binding = Binding::controlled(
                Signal::derive_local(move || draft.get()),
                move |next: String| {
                    draft.set(next.clone());
                    desktop_ext::set_extension_preference(
                        &ext_id,
                        &pref_key,
                        Some(serde_json::Value::String(next)),
                    );
                },
            );
            wrap(
                label,
                description,
                AnyView::new(view! { Input(value = binding, class = "kirin-ext-win__control") }),
            )
        }
        PreferenceKind::Choice(choice) => {
            let initial = raw
                .and_then(serde_json::Value::as_str)
                .filter(|v| choice.options.iter().any(|o| o.value == *v))
                .map(str::to_owned)
                .unwrap_or_else(|| choice.default.clone());
            let current = RwSignal::new_local(initial);
            let binding = Binding::controlled(
                Signal::derive_local(move || current.get()),
                move |next: String| {
                    current.set(next.clone());
                    desktop_ext::set_extension_preference(
                        &ext_id,
                        &pref_key,
                        Some(serde_json::Value::String(next)),
                    );
                },
            );
            let aria_label = label.clone();
            let options = StoredValue::new_local(choice.options.clone());
            wrap(
                label,
                description,
                AnyView::new(view! {
                    Select(value = binding) {
                        SelectTrigger(
                            size = SelectTriggerSize::Sm,
                            label = aria_label,
                            class = "kirin-ext-win__control"
                        ) {
                            SelectValue()
                        }
                        SelectContent {
                            {options
                                .get_value()
                                .into_iter()
                                .map(|opt| {
                                    view! {
                                        SelectItem(value = opt.value, text = opt.label.clone()) {{opt.label}}
                                    }
                                    .boxed()
                                })
                                .collect::<Vec<_>>()}
                        }
                    }
                }),
            )
        }
        PreferenceKind::Directory(dir) => {
            let current = raw
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned)
                .or_else(|| dir.default.clone())
                .filter(|p| !p.trim().is_empty());
            let access = match dir.access {
                FsAccess::Read => tr!("extension-capability-read-only"),
                FsAccess::ReadWrite => tr!("extension-capability-read-write"),
            };
            let heading = tr!(
                "extensions-pref-folder-label",
                label = label.as_str(),
                access = access.as_str()
            );
            let display = current
                .clone()
                .unwrap_or_else(|| tr!("extensions-pref-not-configured"));
            let pick_ext = ext_id.clone();
            let pick_key = pref_key.clone();
            let pick_title = label;
            let clear_ext = ext_id;
            let clear_key = pref_key;
            let has_value = current.is_some();
            wrap(
                heading,
                display,
                AnyView::new(view! {
                    row(class = "kirin-ext-win__buttons") {
                        Button(
                            variant = ButtonVariant::Outline,
                            size = ButtonSize::Xs,
                            on:click = move |_| {
                                let ext_id = pick_ext.clone();
                                let key = pick_key.clone();
                                let title = pick_title.clone();
                                crate::state::tasks::run(async move {
                                    let picked = zgui::reactive::blocking(move || {
                                        rfd::FileDialog::new()
                                            .set_title(&title)
                                            .pick_folder()
                                    })
                                    .await;
                                    if let Some(folder) = picked {
                                        desktop_ext::set_extension_preference(
                                            &ext_id,
                                            &key,
                                            Some(serde_json::Value::String(
                                                folder.display().to_string(),
                                            )),
                                        );
                                    }
                                });
                            }
                        ) {{tr!("extensions-pref-choose")}}
                        {has_value.then(|| view! {
                            Button(
                                variant = ButtonVariant::Ghost,
                                size = ButtonSize::Xs,
                                on:click = move |_| {
                                    desktop_ext::set_extension_preference(
                                        &clear_ext,
                                        &clear_key,
                                        None,
                                    );
                                }
                            ) {{tr!("extensions-pref-clear")}}
                        }.boxed())}
                    }
                }),
            )
        }
        PreferenceKind::Url(url_pref) => {
            let initial = raw
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned)
                .or_else(|| url_pref.default.clone())
                .unwrap_or_default();
            let draft = RwSignal::new_local(initial);
            let binding = Binding::controlled(
                Signal::derive_local(move || draft.get()),
                move |next: String| {
                    draft.set(next.clone());
                    let trimmed = next.trim();
                    if trimmed.is_empty() {
                        desktop_ext::set_extension_preference(&ext_id, &pref_key, None);
                    } else {
                        desktop_ext::set_extension_preference(
                            &ext_id,
                            &pref_key,
                            Some(serde_json::Value::String(trimmed.to_owned())),
                        );
                    }
                },
            );
            wrap(
                label,
                description,
                AnyView::new(view! {
                    Input(
                        value = binding,
                        placeholder = "https://example.com",
                        class = "kirin-ext-win__control"
                    )
                }),
            )
        }
    }
}
