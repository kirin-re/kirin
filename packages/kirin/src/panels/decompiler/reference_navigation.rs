//! Following Ctrl+clicks in the decompiled code.
//!
//! A click checks links from the engine's token map first (such as callees and globals), then
//! names defined in the program, and finally numeric addresses. An unfollowable token shows a
//! message explaining why instead of silently ignoring the click.

use std::rc::Rc;

use crate::state::App;
use crate::widgets::notifications::Tone;
use kirin_app::decompile::{
    lookup::{self, Outcome},
    references::{self, Reference, Target},
};
use zgui::prelude::*;

use crate::panels::decompiler::model::{Decompiler, Key};

/// Inputs that the cached links were resolved for.
#[derive(Clone, PartialEq, Eq)]
struct CacheKey {
    output: Option<Key>,
    generation: u64,
    annotations: Option<u64>,
}

/// Resolved links for the shown result, with followable links sorted by start offset.
#[derive(Default)]
pub(crate) struct Resolved {
    pub followable: Vec<Reference>,
    /// Tokens that a Ctrl+click cannot follow, each with an explanation.
    pub unfollowable: Vec<lookup::Token>,
}

/// Cache of the last resolved links and the inputs they were resolved for.
#[derive(Default)]
pub(crate) struct Links {
    key: Option<CacheKey>,
    resolved: Rc<Resolved>,
}

impl Decompiler {
    /// Returns the links for the shown result, resolved once per result and knowledge revision.
    pub(crate) fn links(self) -> Option<Rc<Resolved>> {
        let context = self.context.get_untracked()?;
        let result = self.result.get_untracked()?;
        let key = CacheKey {
            output: self.key.get_untracked(),
            generation: self.generation.get_untracked(),
            annotations: self.inner.with_value(|inner| inner.annotation_revision),
        };
        let cached = self.inner.with_value(|inner| {
            (inner.links.key.as_ref() == Some(&key)).then(|| Rc::clone(&inner.links.resolved))
        });
        if let Some(cached) = cached {
            return Some(cached);
        }
        let knowledge = crate::project::knowledge::snapshot(&context.program.image);
        let mut followable = references::resolve(&result, &context.program);
        // Tokens not linked by the result's evidence are looked up by name (e.g. a function found
        // after decompiling) and by numeric address.
        let (found, unfollowable): (Vec<_>, Vec<_>) =
            lookup::tokens(&result, &context.program, knowledge.as_deref(), &followable)
                .into_iter()
                .partition(|token| matches!(token.outcome, Outcome::Address(_)));
        followable.extend(found.into_iter().filter_map(|token| match token.outcome {
            Outcome::Address(address) => Some(Reference {
                range: token.range,
                target: Target::Address(address),
            }),
            _ => None,
        }));
        followable.sort_by_key(|reference| reference.range.start);
        let resolved = Rc::new(Resolved {
            followable,
            unfollowable,
        });
        self.inner.update_value(|inner| {
            inner.links = Links {
                key: Some(key),
                resolved: Rc::clone(&resolved),
            }
        });
        Some(resolved)
    }

    /// Returns the link at `offset`, or the token there if a Ctrl+click cannot follow it.
    fn token_link(self, offset: usize) -> Option<Result<Reference, lookup::Token>> {
        if self.edit.with_untracked(Option::is_some)
            || self.saving.get_untracked()
            || !self.current_untracked()
            || self.source_closed.get_untracked()
        {
            return None;
        }
        let links = self.links()?;
        if let Some(reference) = links
            .followable
            .iter()
            .find(|reference| reference.range.contains(&offset))
        {
            return Some(Ok(reference.clone()));
        }
        links
            .unfollowable
            .iter()
            .find(|token| token.range.contains(&offset))
            .cloned()
            .map(Err)
    }

    /// Updates the hover underline for the pointer over `offset`.
    ///
    /// `offset` is `None` when the pointer is off the text. The link is underlined only while Ctrl
    /// (`command`) is held.
    pub(crate) fn hover_reference(self, offset: Option<usize>, command: bool) {
        let hovered = offset
            .filter(|_| command)
            .and_then(|offset| self.token_link(offset))
            .and_then(Result::ok);
        if self.hovered.with_untracked(|h| *h != hovered) {
            self.hovered.set(hovered);
        }
    }

    /// Follows the Ctrl+click at `offset`.
    ///
    /// Returns `true` if the click was handled. In that case, the editor must not start a
    /// selection.
    pub(crate) fn follow_reference(self, offset: usize) -> bool {
        let reference = match self.token_link(offset) {
            Some(Ok(reference)) => reference,
            Some(Err(token)) => {
                // Show the token's explanation instead of silently ignoring the click.
                let Some(message) = token.explanation() else {
                    return false;
                };
                App::get()
                    .notifications
                    .show(self.here().map(|h| h.id()), Tone::Info, message);
                return true;
            }
            None => return false,
        };
        self.hovered.set(None);
        let Some(source) = self
            .context
            .with_untracked(|c| c.as_ref().map(|c| c.source))
        else {
            return true;
        };
        self.follow(reference.target, source, false);
        true
    }
}
