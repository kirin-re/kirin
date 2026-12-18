//! Keys that the program view handles itself (e.g. cursor movement, zoom, and copy).
//!
//! These keys are not commands, so users cannot rebind them. A key bound to a command runs that
//! command instead. Any other unhandled key falls through to the workspace key bindings.

use crate::state::App;
use crate::widgets::notifications::Tone;
use kirin_app::navigation::Presentation;
use zgui::prelude::*;

use crate::panels::program::model::{Motion, ProgramModel};

/// Handles `ev` if it is a view-specific key, returning `true` if handled.
pub fn handle(
    model: ProgramModel,
    ev: &EventCx<'_, events::KeyDown>,
    clipboard: Option<&Clipboards>,
    here: Option<WindowId>,
) -> bool {
    // A key bound to a command belongs to that command, which the workspace runs. A user may bind
    // a cursor key, so command bindings take precedence over the fixed keys here.
    let chords = crate::state::keys::chords(ev);
    let scopes = crate::state::keys::Scopes {
        workspace: true,
        program: true,
    };
    if App::get().keymap.resolve(&chords, scopes).is_some() {
        return false;
    }
    let modifiers = ev.modifiers;
    let command = modifiers.primary();
    model.text.set_command(command);
    model.graph.text_selection().set_command(command);
    let shift = modifiers.shift();
    let motion = match &ev.key {
        Key::Named(NamedKey::ArrowLeft) if !command && !modifiers.alt() => Some(Motion::Left),
        Key::Named(NamedKey::ArrowRight) if !command && !modifiers.alt() => Some(Motion::Right),
        Key::Named(NamedKey::ArrowUp) if !command && !modifiers.alt() => Some(Motion::Up),
        Key::Named(NamedKey::ArrowDown) if !command && !modifiers.alt() => Some(Motion::Down),
        Key::Named(NamedKey::Home) if modifiers.control() => Some(Motion::RegionStart),
        Key::Named(NamedKey::End) if modifiers.control() => Some(Motion::RegionEnd),
        Key::Named(NamedKey::Home) if !modifiers.alt() => Some(Motion::RowStart),
        Key::Named(NamedKey::End) if !modifiers.alt() => Some(Motion::RowEnd),
        Key::Named(NamedKey::PageUp) if !command => Some(Motion::PageUp),
        Key::Named(NamedKey::PageDown) if !command => Some(Motion::PageDown),
        _ => None,
    };
    if let Some(motion) = motion {
        // Shift is read from this event so that a held key follows Shift as it changes.
        model.move_cursor(motion, shift);
        return true;
    }
    match &ev.key {
        Key::Named(NamedKey::Escape) if !command && !shift => {
            model.escape();
            true
        }
        Key::Named(NamedKey::Enter) if command => {
            model.follow_edge();
            true
        }
        Key::Character(text) if command && !modifiers.alt() => match text.as_str() {
            "=" | "+" => {
                model.zoom(true);
                true
            }
            "-" => {
                model.zoom(false);
                true
            }
            "0" => {
                model.zoom_by(None, None);
                true
            }
            "c" | "C" if !shift => {
                copy(model, clipboard, here);
                true
            }
            _ => false,
        },
        _ => false,
    }
}

/// Copies the selection for Ctrl+C.
///
/// Selected text is copied first. Otherwise, the selected listing rows are copied as the listing
/// shows them.
fn copy(model: ProgramModel, clipboard: Option<&Clipboards>, here: Option<WindowId>) {
    let app = App::get();
    let (program, listing, selection) = model.view.with_untracked(|v| {
        (
            v.program.clone(),
            v.listing.clone(),
            v.navigation.current.selection.clone(),
        )
    });
    let knowledge = crate::project::knowledge::snapshot(&program.image);
    let pcode = (model.representation.get_untracked() == kirin_app::pcode::Representation::Pcode)
        .then(|| {
            app.hub
                .pcode_for_untracked(&program.image, program.revision)
        })
        .flatten();
    let put = |text: String| {
        if let Some(clipboard) = clipboard {
            clipboard.set_text(ClipboardKind::Standard, text);
        }
    };
    // Selected text from the graph or from the listing is preferred. Listing text that is off
    // screen is rebuilt from the rows.
    let selected = if model.presentation.get_untracked() == Presentation::Graph {
        model.graph.copy_text()
    } else {
        let comments = app.prefs.values.with_untracked(|p| p.linear_comments);
        model.text.copy_text(|order| {
            let row = listing.row(order / 3)?;
            kirin_app::program_view::linear::text::selection_parts(
                &program,
                &row,
                knowledge.as_deref(),
                comments,
                pcode.as_deref(),
            )[(order % 3) as usize]
                .clone()
        })
    };
    match selected {
        Ok(Some(text)) if !text.is_empty() => return put(text),
        Err(_) => {
            return app
                .notifications
                .show(here, Tone::Warning, tr!("listing-copy-too-large"));
        }
        _ => {}
    }
    let text = kirin_app::program_view::linear::copy::selected_rows(
        &program,
        &listing,
        &selection,
        knowledge.as_deref(),
        pcode.as_deref(),
    );
    match text {
        Some(text) => put(text),
        None if selection.is_range() => {
            app.notifications
                .show(here, Tone::Warning, tr!("listing-copy-too-large"));
        }
        None => {}
    }
}
