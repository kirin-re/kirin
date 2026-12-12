//! Finder that goes to and finds things in a program.
//!
//! Each keystroke is resolved as a Go to expression. The query can be an address, a symbol,
//! `name+10`, `+20` relative to the cursor, or `0x50+0x10`. Once typing pauses for 100 ms, a
//! background worker also searches names, values, and annotations.

use std::sync::Arc;

use crate::state::App;
use crate::widgets::alerts::{AlertStripProps, Density, Tone};
use crate::widgets::{IconProps, icons};
use kirin_app::context::ProgramContext;
use kirin_app::navigation::PanelId;
use kirin_app::search::{Match, MatchKind, Results, search_with_knowledge};
use zgui::prelude::*;
use zgui::reactive::RenderEffect;
use zgui::reactive::UnsyncCallback;
use zgui_ui::listbox::Listbox;
use zgui_ui::prelude::*;

use super::footer::FooterProps;
use crate::workspace::frame::Frame;

/// Inputs of a search: the program, its revisions, and the query.
///
/// Results are shown only while the current key equals the key of the search that produced them.
#[derive(Clone, PartialEq, Eq)]
struct SearchKey {
    image: String,
    analysis_revision: u64,
    knowledge_revision: Option<u64>,
    query: String,
}

#[component]
pub fn Finder(frame: Frame, source: Option<PanelId>) -> impl IntoView {
    view! {
        CommandInput(
            placeholder = "Go to an address or offset, or find a symbol, value or annotation…",
            label = "Find"
        )
        Results(frame = frame, source = source)
    }
}

/// Returns the context of the program view that the finder searches.
fn context(source: Option<PanelId>) -> Option<ProgramContext> {
    let source = source?;
    App::get().hub.contexts.with(|c| c.get(&source).cloned())
}

#[component]
fn Results(frame: Frame, source: Option<PanelId>) -> impl IntoView {
    let app = App::get();
    let listbox = Listbox::current();
    let query = Memo::new(move |_| {
        listbox
            .map(|l| l.filter())
            .unwrap_or_default()
            .trim()
            .to_owned()
    });
    let results: RwSignal<Option<(SearchKey, Arc<Results>)>, LocalStorage> =
        RwSignal::new_local(None);
    let key = Memo::new(move |_| {
        let context = context(source)?;
        let knowledge = app.hub.knowledge(&context.program.image);
        Some(SearchKey {
            image: context.program.image.clone(),
            analysis_revision: context.program.revision,
            knowledge_revision: knowledge.as_ref().map(|k| k.revision()),
            query: query.get(),
        })
    });
    // The search runs 100 ms after typing stops. A result for an older key is dropped.
    let search = RenderEffect::new(move |_| {
        let Some(wanted) = key.get() else {
            return;
        };
        let Some(context) = context(source) else {
            return;
        };
        let knowledge = app.hub.knowledge(&context.program.image);
        let program = Arc::clone(&context.program);
        let asked = wanted.clone();
        spawn_local(async move {
            crate::state::tasks::sleep(std::time::Duration::from_millis(100)).await;
            // The query changed during the pause, so the effect for the new query runs its own
            // search.
            if key.try_get_untracked().flatten().as_ref() != Some(&wanted) {
                return;
            }
            let found = blocking(move || {
                search_with_knowledge(&program, knowledge.as_deref(), &asked.query, 200)
            })
            .await;
            if key.try_get_untracked().flatten().as_ref() == Some(&wanted) {
                results.try_set(Some((wanted, Arc::new(found))));
            }
        });
    });
    on_cleanup_local(move || drop(search));

    // Rows for the current query, which are the Go to row and the search results.
    let shown = Memo::new(move |_| {
        let query = query.get();
        let Some(context) = context(source) else {
            return Shown::closed();
        };
        let knowledge = app.hub.knowledge(&context.program.image);
        let jump = go_to(&context, knowledge.as_deref(), &query);
        let current = results.with(|r| {
            r.as_ref()
                .filter(|(k, _)| key.with(|key| key.as_ref() == Some(k)))
                .map(|(_, r)| Arc::clone(r))
        });
        Shown::new(&query, jump, current)
    });
    view! {
        {move || shown.with(|s| s.notice.clone()).map(|(tone, text)| view! {
            AlertStrip(tone = tone, message = text, density = Density::Compact)
        }.into_view())}
        CommandList(label = "Results", class = "kirin-command-list") {
            {move || {
                let shown = shown.get();
                let query = shown.query.clone();
                let items = shown
                    .rows
                    .into_iter()
                    .map(|(row, jump)| view! {
                        FindItem(frame = frame, source = source, row = row, jump = jump, query = query.clone())
                    }.into_view())
                    .collect::<Vec<_>>();
                (!items.is_empty()).then(|| view! { CommandGroup {{items}} }.into_view())
            }}
            CommandEmpty {
                {move || {
                    let shown = shown.get();
                    let searching = shown.searching;
                    let text = if searching {
                        "Searching…"
                    } else if shown.query.is_empty() {
                        "Type a name, a value, an annotation, an address, or an offset such as main+10 or +20."
                    } else {
                        "Nothing in this program matches."
                    };
                    view! {
                        row(class = "kirin-palette__empty") {
                            {searching.then(|| view! { Spinner() }.into_view())}
                            text {{text}}
                        }
                    }
                }}
            }
        }
        Footer(find = true, count = Signal::derive_local(move || shown.with(|s| s.rows.len())))
    }
}

/// Rows shown for one query, with a notice above them when there is one.
///
/// The Go to row comes first, unless the query is a bare hex number, which may begin a name. The
/// list also includes the search results.
#[derive(Clone, PartialEq)]
struct Shown {
    query: String,
    rows: Vec<(Row, bool)>,
    notice: Option<(Tone, String)>,
    searching: bool,
}

/// Result row copied out of a `Match`.
#[derive(Clone, PartialEq)]
struct Row {
    label: String,
    description: String,
    kind: MatchKind,
    image: String,
    space: String,
    address: u64,
}

impl Row {
    fn of(found: &Match) -> Self {
        Self {
            label: found.label.clone(),
            description: found.description.clone(),
            kind: found.kind,
            image: found.destination.image.clone(),
            space: found.destination.address_space.clone(),
            address: found.destination.virtual_address,
        }
    }
}

impl Shown {
    fn closed() -> Self {
        Self {
            query: String::new(),
            rows: Vec::new(),
            notice: Some((
                Tone::Warning,
                "The program this search belongs to was closed. Open Find from another program \
                 view."
                    .into(),
            )),
            searching: false,
        }
    }

    fn new(
        query: &str,
        jump: Result<Option<(Match, bool)>, String>,
        results: Option<Arc<Results>>,
    ) -> Self {
        let mut notice = None;
        if let Err(error) = &jump {
            notice = Some((Tone::Warning, error.clone()));
        }
        let jump = jump.ok().flatten();
        let jump_first = jump.as_ref().is_some_and(|(_, first)| *first);
        // An exact name that the search also finds is shown as a result of the search.
        let shown_jump = jump.as_ref().map(|(jump, _)| {
            results
                .as_ref()
                .and_then(|results| {
                    results.matches.iter().find(|result| {
                        result.destination == jump.destination && result.label == query
                    })
                })
                .unwrap_or(jump)
                .clone()
        });
        let mut rows = Vec::new();
        if jump_first && let Some(jump) = &shown_jump {
            rows.push((Row::of(jump), true));
        }
        if let Some(results) = &results {
            // The search reads an address only as plain hex, but the Go to resolver also accepts
            // offsets. A diagnostic from the search is shown only when the Go to expression neither
            // jumps nor fails.
            if let Some(diagnostic) = &results.diagnostic {
                if jump.is_none() && notice.is_none() {
                    notice = Some((Tone::Warning, diagnostic.clone()));
                }
            } else if results.truncated {
                notice = Some((
                    Tone::Info,
                    format!(
                        "Showing the best {} matches. Refine the search to see others.",
                        results.matches.len()
                    ),
                ));
            }
            for result in &results.matches {
                // The Go to row already covers this destination, so the result is skipped.
                if jump.as_ref().is_some_and(|(jump, _)| {
                    jump.destination == result.destination
                        && (result.kind == MatchKind::Address || result.label == query)
                }) {
                    continue;
                }
                rows.push((Row::of(result), false));
            }
        }
        if !jump_first && let Some(jump) = &shown_jump {
            rows.push((Row::of(jump), true));
        }
        Self {
            query: query.to_owned(),
            searching: results.is_none() && !query.is_empty(),
            rows,
            notice,
        }
    }
}

/// Resolves `query` as a Go to expression.
///
/// The `bool` in the result is true if the match leads the list, which is the case unless the query
/// is a bare hex number.
///
/// # Returns
///
/// Returns `Ok(None)` if `query` is empty or does not resolve as an address.
///
/// # Errors
///
/// Returns an error only for a query that can only be an address expression. Such a query starts
/// with `+` or `-`, or starts with `0x` and contains `+` or `-`.
fn go_to(
    context: &ProgramContext,
    knowledge: Option<&kirin_app::knowledge::Knowledge>,
    query: &str,
) -> Result<Option<(Match, bool)>, String> {
    if query.is_empty() {
        return Ok(None);
    }
    let resolved = kirin_app::goto::resolve(&context.program, knowledge, context.address(), query);
    let address = match resolved {
        Ok(address) => address,
        Err(error)
            if query.starts_with(['+', '-'])
                || (query.to_ascii_lowercase().starts_with("0x") && query.contains(['+', '-'])) =>
        {
            return Err(error);
        }
        Err(_) => return Ok(None),
    };
    let lower = query.to_ascii_lowercase();
    let bare_hex =
        !lower.starts_with("0x") && u64::from_str_radix(query, 16).is_ok_and(|v| v == address);
    let arithmetic = query.contains(['+', '-']);
    let description = if (lower.starts_with("0x") || bare_hex) && !arithmetic {
        format!("Address in {}", context.program.address_space)
    } else {
        query.to_owned()
    };
    Ok(Some((
        Match {
            label: format!("Go to 0x{address:x}"),
            description,
            kind: MatchKind::Address,
            destination: context.program.location(address),
        },
        !bare_hex,
    )))
}

#[component]
fn FindItem(
    frame: Frame,
    source: Option<PanelId>,
    row: Row,
    jump: bool,
    query: String,
) -> impl IntoView {
    let (icon, class) = match row.kind {
        MatchKind::Address => (icons::HASH, "kirin-find--address"),
        MatchKind::Function => (icons::SQUARE_FUNCTION, "kirin-find--function"),
        MatchKind::Data => (icons::DATABASE, "kirin-find--data"),
        MatchKind::Label => (icons::TAG, "kirin-find--label"),
        MatchKind::Annotation => (icons::MESSAGE_SQUARE, "kirin-find--annotation"),
    };
    let string = row.kind == MatchKind::Data && row.description.starts_with('"');
    let value = format!(
        "{}:{}:{}:{}",
        if jump { "jump" } else { "match" },
        row.space,
        row.address,
        row.label
    );
    // The query is part of the text so that the filter of the list keeps every result.
    let text = format!("{query} {} {}", row.label, row.description);
    let address = row.address;
    let (image, space) = (row.image.clone(), row.space.clone());
    let select = UnsyncCallback::new(move |()| {
        frame.palette.set(None);
        let current = context(source);
        match current {
            Some(context)
                if context.program.image == image && context.program.address_space == space =>
            {
                crate::panels::program::navigate(context.source, address);
            }
            _ => frame.toast(
                Tone::Warning,
                "The program changed since this search. Run it again.",
            ),
        }
    });
    view! {
        CommandItem(value = value, text = text, on_select = select, class = class) {
            Icon(icon = icon, class = "kirin-find__icon")
            text(class = "kirin-find__label kirin-mono kirin-ellipsis") {{row.label.clone()}}
            text(class = "kirin-find__detail kirin-ellipsis", class:kirin-find__string = string) {{row.description.clone()}}
            {(row.kind != MatchKind::Address).then(|| view! {
                text(class = "kirin-find__address kirin-mono") {{format!("0x{address:x}")}}
            }.into_view())}
        }
    }
}
