//! Standalone Extensions window.
//!
//! Lists every installed extension (loaded, disabled, or failed) in a shared [`MasterList`]
//! beside a detail view showing its preferences, metadata, permissions, capabilities, and
//! storage usage.

mod detail;
mod list;
mod preferences;

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use kirin_app::extensions::{Broken, Extension, folder};
use zgui::prelude::*;
use zgui::reactive::UnsyncCallback;
use zgui_ui::prelude::*;

use crate::extensions as desktop_ext;
use crate::forms::frame::*;
use crate::state::App;
use crate::widgets::master_list::{self, MasterListProps, RowView, TWO_LINE_ROW};
use crate::widgets::panel_state::{EmptyStateProps, Tone as PanelTone};
use crate::widgets::{IconProps, icons};

use detail::{render_broken_detail, render_loaded_detail};
use list::{ExtensionMenuProps, ExtensionRowProps};

#[derive(Clone, PartialEq, Eq)]
pub(super) enum SelectedItem {
    Loaded(String),
    Broken(PathBuf),
}

#[derive(Clone)]
pub(super) enum CatalogEntry {
    Loaded(Arc<Extension>),
    Broken(Broken),
}

impl CatalogEntry {
    fn key(&self) -> SelectedItem {
        match self {
            Self::Loaded(ext) => SelectedItem::Loaded(ext.manifest.id.clone()),
            Self::Broken(broken) => SelectedItem::Broken(broken.path.clone()),
        }
    }

    fn matches(&self, needle: &str) -> bool {
        match self {
            Self::Loaded(ext) => {
                ext.manifest.name.to_ascii_lowercase().contains(needle)
                    || ext.manifest.id.to_ascii_lowercase().contains(needle)
                    || ext
                        .manifest
                        .description
                        .to_ascii_lowercase()
                        .contains(needle)
            }
            Self::Broken(broken) => {
                broken
                    .path
                    .to_string_lossy()
                    .to_ascii_lowercase()
                    .contains(needle)
                    || broken.reason.to_ascii_lowercase().contains(needle)
            }
        }
    }
}

const KEY: &str = "extensions";

/// Opens the Extensions window, or raises it if it is already open.
pub fn open() {
    let app = App::get();
    let options = crate::widgets::window::options(tr!("extensions-window-title"))
        .with_size(860.0, 620.0)
        .with_min_size(520.0, 420.0);
    if app
        .dialogs
        .open(KEY, options, || view! { ExtensionsWindow() })
        .is_none()
    {
        log::warn!(target: "kirin::ui", "Could not open Extensions: no window is open yet");
    }
}

#[component]
fn ExtensionsWindow() -> impl IntoView {
    crate::forms::style::install();
    master_list::install();
    install_stylesheet("kirin-extensions-window", include_str!("extensions.css"));
    let keeper = NodeRef::new();
    let host = zgui::view::current_host();
    let focused = zgui::view::focused_node();
    let refocus = zgui::reactive::RenderEffect::new(move |_| {
        if focused.get().is_none()
            && let (Some(host), Some(node)) = (host.as_ref(), keeper.get_untracked())
        {
            host.focus(node);
        }
    });
    on_cleanup_local(move || drop(refocus));
    let storage_tick = RwSignal::new_local(0u64);
    let selected = RwSignal::new_local(None::<SelectedItem>);
    let query = RwSignal::new_local(String::new());
    let window_id = Some(use_window().id());

    let all_entries = Signal::derive_local(move || {
        let Some(mgr) = desktop_ext::manager() else {
            return Vec::new();
        };
        let catalog = mgr.catalog.get();
        let mut list: Vec<CatalogEntry> = catalog
            .loaded
            .into_iter()
            .map(CatalogEntry::Loaded)
            .collect();
        list.extend(catalog.broken.into_iter().map(CatalogEntry::Broken));
        list
    });

    let entries = Signal::derive_local(move || {
        let needle = query.get().trim().to_ascii_lowercase();
        all_entries.with(|list| {
            if needle.is_empty() {
                return list.clone();
            }
            list.iter()
                .filter(|entry| entry.matches(&needle))
                .cloned()
                .collect()
        })
    });

    let total_count = Signal::derive_local(move || all_entries.with(Vec::len));
    let count = Signal::derive_local(move || entries.with(Vec::len));
    let summary = Signal::derive_local(move || {
        let shown = count.get();
        let total = total_count.get();
        if shown != total {
            tr!("extensions-count-filtered", shown = shown, total = total)
        } else {
            tr!("extensions-count", count = total)
        }
    });

    let selected_index = Signal::derive_local(move || {
        entries.with(|list| {
            if list.is_empty() {
                return None;
            }
            selected
                .get()
                .and_then(|key| list.iter().position(|e| e.key() == key))
                .or(Some(0))
        })
    });

    let on_select = UnsyncCallback::new(move |index: usize| {
        let key = entries.with_untracked(|list| list.get(index).map(CatalogEntry::key));
        if key.is_some() {
            selected.set(key);
        }
    });

    let open_folder = move |_: &mut EventCx<'_, events::Click>| {
        let dir = folder();
        let _ = std::fs::create_dir_all(&dir);
        if let Err(error) = opener::open(&dir) {
            log::warn!(target: "kirin::ui", "Could not open {}: {error}", dir.display());
        }
    };

    let row: RowView = Rc::new(move |index| {
        AnyView::new(view! { ExtensionRow(entries = entries, index = index) })
    });
    let menu: RowView = Rc::new(move |index| {
        AnyView::new(view! { ExtensionMenu(entries = entries, index = index, window = window_id) })
    });

    let detail_content = move || {
        let _ = storage_tick.get();
        let active = entries.with(|list| {
            let idx = selected_index.get()?;
            list.get(idx).cloned()
        });
        match active {
            Some(CatalogEntry::Loaded(ext)) => render_loaded_detail(ext, storage_tick, window_id),
            Some(CatalogEntry::Broken(broken)) => render_broken_detail(broken, window_id),
            None if total_count.get() > 0 => AnyView::new(view! {
                EmptyState(
                    icon = icons::SEARCH,
                    tone = PanelTone::Neutral,
                    title = tr!("extensions-no-matches-title"),
                    detail = tr!("extensions-no-matches-detail")
                )
            }),
            None => AnyView::new(view! {
                EmptyState(
                    icon = icons::INBOX,
                    tone = PanelTone::Neutral,
                    title = tr!("extensions-window-title"),
                    detail = tr!("extensions-empty", folder = folder().display().to_string())
                )
            }),
        }
    };

    view! {
        FormFrame(title = tr!("extensions-window-title"), focus_window = true) {
            column(class = "kirin-ext-win__focus", node_ref = keeper, tabindex = Focus::Programmatic) {
                row(class = "kirin-master-detail") {
            MasterList(
                summary = summary,
                count = count,
                row_size = TWO_LINE_ROW,
                row_class = "kirin-master-list__two-line",
                label = tr!("extensions-window-title"),
                selected = selected_index,
                on_select = on_select,
                search = query,
                search_placeholder = tr!("extensions-filter"),
                row = row,
                menu = menu
            ) {
                Tooltip {
                    TooltipTrigger {
                        Button(
                            variant = ButtonVariant::Ghost,
                            size = ButtonSize::IconXs,
                            a11y:label = tr!("extensions-reload-all"),
                            on:click = move |_| desktop_ext::reload_all()
                        ) {
                            Icon(icon = icons::ROTATE_CW)
                        }
                    }
                    TooltipContent {{tr!("extensions-reload-all")}}
                }
                Tooltip {
                    TooltipTrigger {
                        Button(
                            variant = ButtonVariant::Ghost,
                            size = ButtonSize::IconXs,
                            a11y:label = tr!("extensions-open-folder"),
                            on:click = open_folder
                        ) {
                            Icon(icon = icons::FOLDER_OPEN)
                        }
                    }
                    TooltipContent {{tr!("extensions-open-folder")}}
                }
            }
            scroll(class = "kirin-master-detail__detail") {
                column(class = "kirin-master-detail__content") {
                    {detail_content}
                }
            }
                }
            }
        }
    }
}
