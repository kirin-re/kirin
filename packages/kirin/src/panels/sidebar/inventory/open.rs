//! Window links from the Inventory.
//!
//! The Inventory links to the Memory regions and Types windows, and these functions open them.

use crate::state::App;
use kirin_core::Selection;
use kirin_core::types::TypeId;
use zgui::prelude::*;

use super::view::Context;
use crate::windows::types::NewKind;

/// Opens Memory regions. If `edit` is given, the region at that address is opened for editing.
pub fn memory(context: Context, edit: Option<u64>) {
    let app = App::get();
    let Some(retained) = context.companion.bound.context() else {
        return;
    };
    // The latest context of the view, if it still shows the same program.
    let Some(mut current) = app.hub.contexts.with_untracked(|c| {
        c.get(&retained.source)
            .filter(|c| c.program.image == retained.program.image)
            .cloned()
    }) else {
        return;
    };
    if let Some(address) = edit {
        current.selection = Selection::Object(current.program.location(address));
    }
    let source = crate::panels::program::source(current.source);
    crate::windows::memory_regions::open(current, source, edit.is_some());
}

/// Opens the Types window. If `select` is given, that type is selected.
pub fn types(context: Context, select: Option<u64>) {
    let Some(retained) = context.companion.bound.context() else {
        return;
    };
    let select = select.and_then(|id| u32::try_from(id).ok()).map(TypeId);
    crate::windows::types::open(retained, select);
}

/// Opens the Types window and starts a type of `kind` in it.
pub fn create_type(context: Context, kind: NewKind) {
    let Some(retained) = context.companion.bound.context() else {
        return;
    };
    crate::windows::types::create(retained, kind);
}

/// Copies type `id` as C.
pub fn copy_type(context: Context, id: u64) {
    if let Some(retained) = context.companion.bound.context() {
        crate::windows::types::copy_as_c(&retained.program, TypeId(id as u32));
    }
}

/// Deletes type `id`.
pub fn delete_type(context: Context, id: u64) {
    if let Some(retained) = context.companion.bound.context() {
        let here = context.here().as_ref().map(WindowHandle::id);
        crate::windows::types::delete(retained, TypeId(id as u32), here);
    }
}
