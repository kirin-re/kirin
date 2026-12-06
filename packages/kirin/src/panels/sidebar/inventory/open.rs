//! Opens the windows the Inventory links to: Memory regions and Types.

use kirin_core::Selection;
use kirin_core::types::TypeId;
use zgui::prelude::*;

use super::view::Context;
use crate::windows::types::NewKind;

/// Opens Memory regions, editing the region at `edit` when given.
pub fn memory(context: Context, edit: Option<u64>) {
    let app = context.app;
    let Some(retained) = context.companion.bound.context() else {
        return;
    };
    // The view's latest context, when it still shows the same program.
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
    let source = crate::panels::program::source(app, current.source);
    crate::windows::memory_regions::open(app, current, source, edit.is_some());
}

/// Opens the Types window. If `select` names a type, the window selects it.
pub fn types(context: Context, select: Option<u64>) {
    let Some(retained) = context.companion.bound.context() else {
        return;
    };
    let select = select.and_then(|id| u32::try_from(id).ok()).map(TypeId);
    crate::windows::types::open(context.app, retained, select);
}

/// Opens the Types window and starts a type of `kind` in it.
pub fn create_type(context: Context, kind: NewKind) {
    let Some(retained) = context.companion.bound.context() else {
        return;
    };
    crate::windows::types::create(context.app, retained, kind);
}

/// Copies type `id` as C.
pub fn copy_type(context: Context, id: u64) {
    if let Some(retained) = context.companion.bound.context() {
        crate::windows::types::copy_as_c(context.app, &retained.program, TypeId(id as u32));
    }
}

/// Deletes type `id`.
pub fn delete_type(context: Context, id: u64) {
    if let Some(retained) = context.companion.bound.context() {
        let here = context.here().as_ref().map(WindowHandle::id);
        crate::windows::types::delete(context.app, retained, TypeId(id as u32), here);
    }
}
