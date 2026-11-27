use super::*;
use gpui_kit::component::{input, native_menu::NativeMenu};
use std::ops::Range;

#[derive(Action, Clone, PartialEq, serde::Deserialize)]
#[action(namespace = decompiler, no_json)]
pub(super) struct RenameIdentifier {
    offset: usize,
    generation: u64,
}

impl PseudocodePanel {
    fn identifier_at(&self, offset: usize, cx: &App) -> Option<Range<usize>> {
        if !self.is_current()
            || self.saving
            || self.edit_state.is_some()
            || self.state.source_closed
            || matches!(self.state.binding, Binding::Pinned { .. })
        {
            return None;
        }
        let result = self.result.as_ref()?;
        self.fields
            .iter()
            .find(|field| field.range.contains(&offset))
            .map(|field| field.range.clone())
            .or_else(|| {
                kirin_application::decompile::labels::declaration_name(result)
                    .ok()
                    .filter(|range| range.contains(&offset))
            })
            .or_else(|| {
                let context = self.state.retained.as_ref()?;
                let knowledge = crate::knowledge_ui::snapshot(&context.program.image, cx)?;
                kirin_application::decompile::symbols::fields(result, &context.program, &knowledge)
                    .into_iter()
                    .find(|field| field.range.contains(&offset))
                    .map(|field| field.range)
            })
    }

    pub(super) fn identifier_menu(&self, menu: NativeMenu, cx: &App) -> NativeMenu {
        let editor = self.editor.read(cx);
        let offset = editor.context_menu_offset().unwrap_or(editor.cursor());
        let identifier = self.identifier_at(offset, cx);
        let label = identifier
            .as_ref()
            .and_then(|range| self.result.as_ref()?.code.get(range.clone()))
            .map_or_else(
                || "Rename identifier".to_owned(),
                |name| format!("Rename {name}"),
            );
        let selected = !editor.selected_range().is_empty();
        let editable = !self.saving && (self.is_current() || self.edit_state.is_some());
        menu.menu_with_disabled(
            label,
            identifier.is_none(),
            Box::new(RenameIdentifier {
                offset,
                generation: self.generation,
            }),
        )
        .separator()
        .menu_with_disabled("Cut", !editable || !selected, Box::new(input::Cut))
        .menu_with_disabled("Copy", !selected, Box::new(input::Copy))
        .menu_with_disabled("Paste", !editable, Box::new(input::Paste))
        .separator()
        .menu("Select all", Box::new(input::SelectAll))
    }

    pub(super) fn rename_identifier(
        &mut self,
        action: &RenameIdentifier,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if action.generation != self.generation {
            return;
        }
        let Some(range) = self.identifier_at(action.offset, cx) else {
            return;
        };
        let text = self
            .result
            .as_ref()
            .expect("resolved identifier has output")
            .code
            .clone();
        let previous = self.last_text_selection.clone();
        self.last_text_selection = range.clone();
        // Opening a field draft doesn't change its contents. The same resolver,
        // captured knowledge revision and save/cancel path handle direct typing.
        if !self.accept_edit(&text, cx) {
            self.last_text_selection = previous;
            return;
        }
        let scroll = self.editor.read(cx).scroll_offset();
        self.editor.update(cx, |editor, cx| {
            editor.set_selected_range(range, cx);
            editor.set_scroll_offset(scroll, cx);
            editor.focus_handle(cx).focus(window, cx);
        });
        cx.notify();
    }
}
