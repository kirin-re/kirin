//! Type names offered while a declaration (the prototype or a local's) is
//! drafted in the decompiler, through the code editor's completion menu.
//!
//! The provider runs inside the editor's own update, so it never reads the
//! panel: the panel keeps a [`Scope`] current (the declarations of the shown
//! code, or the draft being edited) and the provider reads only that.
use gpui_kit::component::input::{CompletionProvider, Rope, RopeExt};
use gpui_kit::*;
use kirin_application::types::complete;
use kirin_model::program::Program;
use lsp_types::{
    CompletionContext, CompletionItem, CompletionItemKind, CompletionResponse, CompletionTextEdit,
    TextEdit,
};
use std::{cell::RefCell, ops::Range, rc::Rc, sync::Arc};

#[derive(Default)]
pub(super) struct Scope {
    program: Option<Arc<Program>>,
    /// Declaration ranges of the shown code, of `length` bytes.
    regions: Vec<Range<usize>>,
    length: usize,
    /// While a declaration is drafted: the fixed text before and after it.
    draft: Option<(usize, usize)>,
    may_start: bool,
}

pub(super) type Shared = Rc<RefCell<Scope>>;

impl Scope {
    /// The code shown changed.
    pub(super) fn show(
        &mut self,
        program: Option<Arc<Program>>,
        result: &kirin_model::decompiler::DecompilerOutput,
    ) {
        self.program = program;
        self.regions = kirin_application::decompile::declarations::regions(result)
            .into_iter()
            .map(|region| region.range)
            .collect();
        self.length = result.code.len();
    }

    /// The draft being edited (`fixed`), and whether a new one may start
    /// in one of the shown declarations.
    pub(super) fn draft(&mut self, fixed: Option<(usize, usize)>, may_start: bool) {
        self.draft = fixed;
        self.may_start = may_start;
    }

    /// The declaration holding `offset` in a document of `length` bytes.
    fn region(&self, offset: usize, length: usize) -> Option<Range<usize>> {
        if let Some((prefix, suffix)) = self.draft {
            let end = length.checked_sub(suffix)?;
            return (prefix <= offset && offset <= end).then_some(prefix..end);
        }
        if !self.may_start {
            return None;
        }
        // Before a draft begins, only the keystroke starting it has changed
        // the code, inside the region it starts.
        let grown = length as isize - self.length as isize;
        self.regions.iter().find_map(|range| {
            let end = (range.end as isize + grown).max(range.start as isize) as usize;
            (range.start <= offset && offset <= end).then_some(range.start..end)
        })
    }
}

pub(super) struct Provider(pub(super) Shared);

impl CompletionProvider for Provider {
    fn completions(
        &self,
        text: &Rope,
        offset: usize,
        _: CompletionContext,
        _: &mut Window,
        cx: &mut App,
    ) -> Task<anyhow::Result<CompletionResponse>> {
        let scope = self.0.borrow();
        let empty = || Task::ready(Ok(CompletionResponse::Array(Vec::new())));
        let (Some(program), Some(region)) = (&scope.program, scope.region(offset, text.len()))
        else {
            return empty();
        };
        let code = text.slice(region.clone()).to_string();
        let table = crate::project::knowledge::snapshot(&program.image, cx)
            .map(|document| document.types(program))
            .unwrap_or_else(|| (*program.types).clone());
        let Some(found) = complete::complete(&code, offset - region.start, &table, program.layout)
        else {
            return empty();
        };
        if found.items.len() == 1 && found.items[0].name == found.word {
            return empty();
        }
        let replace = lsp_types::Range::new(
            text.offset_to_position(region.start + found.range.start),
            text.offset_to_position(region.start + found.range.end),
        );
        let items = found
            .items
            .iter()
            .map(|item| CompletionItem {
                label: item.name.clone(),
                kind: Some(match item.kind {
                    "struct" | "union" => CompletionItemKind::STRUCT,
                    "enum" => CompletionItemKind::ENUM,
                    "typedef" => CompletionItemKind::CLASS,
                    _ => CompletionItemKind::TYPE_PARAMETER,
                }),
                detail: Some(if item.detail.is_empty() {
                    item.kind.to_owned()
                } else {
                    format!("{} · {}", item.kind, item.detail)
                }),
                filter_text: Some(found.word.clone()),
                text_edit: Some(CompletionTextEdit::Edit(TextEdit::new(
                    replace,
                    item.name.clone(),
                ))),
                ..Default::default()
            })
            .collect();
        Task::ready(Ok(CompletionResponse::Array(items)))
    }

    fn is_completion_trigger(&self, _: usize, new_text: &str, _: &mut App) -> bool {
        !new_text.is_empty()
            && new_text.chars().all(|c| c.is_alphanumeric() || c == '_')
            && self.0.borrow().program.is_some()
    }
}
