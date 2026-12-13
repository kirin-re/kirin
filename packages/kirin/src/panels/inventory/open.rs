//! Opening the Memory regions and Types panels from the Inventory.

use crate::state::App;
use kirin_core::Selection;
use kirin_core::types::TypeId;
use zgui::prelude::*;

use super::view::Context;
use crate::panels::types::NewKind;

/// Opens Memory regions. If `edit` is given, the region at that address is opened for editing.
pub fn memory(context: Context, edit: Option<u64>) {
    let app = App::get();
    let Some(retained) = context.bound.context() else {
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
    crate::panels::memory_regions::open(current, edit.is_some());
}

/// Opens the Types panel. If `select` is given, that type is selected.
pub fn types(context: Context, select: Option<u64>) {
    let Some(retained) = context.bound.context() else {
        return;
    };
    let select = select.and_then(|id| u32::try_from(id).ok()).map(TypeId);
    crate::panels::types::open(retained, select);
}

/// Opens the Types panel and starts a type of `kind` in it.
pub fn create_type(context: Context, kind: NewKind) {
    let Some(retained) = context.bound.context() else {
        return;
    };
    crate::panels::types::create(retained, kind);
}

/// Copies type `id` as C.
pub fn copy_type(context: Context, id: u64) {
    if let Some(retained) = context.bound.context() {
        crate::panels::types::copy_as_c(&retained.program, TypeId(id as u32));
    }
}

/// Deletes type `id`.
pub fn delete_type(context: Context, id: u64) {
    if let Some(retained) = context.bound.context() {
        let here = context.here().as_ref().map(WindowHandle::id);
        crate::panels::types::delete(retained, TypeId(id as u32), here);
    }
}
