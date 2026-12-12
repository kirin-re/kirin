//! Classified views for publication.
//!
//! Kirin prepares the classified views that the GUI publishes.
//!
//! A new program is composed only if the baseline or the composition inputs differ from those of
//! the previous view. If only names changed, only the labels of the previous view are replaced.

use super::ClassificationRequest;
use crate::{
    knowledge::{ClassifiedRange, FunctionEdit, Knowledge},
    memory::layout::Layout,
    program_view::ProgramView,
};
use kirin_core::{
    program::Program,
    types::{TypeDef, TypeId},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    sync::Arc,
};

#[derive(PartialEq)]
struct Inputs {
    composition: Composition,

    /// Addresses that the user named. Naming them changes only the label rows of the listing.
    labels: BTreeSet<u64>,
}

/// Knowledge that affects the composed program. When it changes, the program is composed again.
#[derive(PartialEq)]
struct Composition {
    ranges: Vec<ClassifiedRange>,
    functions: BTreeMap<u64, FunctionEdit>,
    layout: Option<Layout>,

    /// Edits to user types keyed by ID. `None` means that the debug-info type is deleted.
    types: BTreeMap<TypeId, Option<TypeDef>>,
}

impl Inputs {
    fn read(program: &Program, knowledge: &Knowledge) -> Result<Self, String> {
        Ok(Self {
            composition: Composition {
                ranges: knowledge.classifications(program)?.to_vec(),
                functions: knowledge.function_edits(program)?.clone(),
                layout: knowledge.memory_layout(program)?.cloned(),
                types: knowledge.user_types(program).clone(),
            },
            labels: knowledge.named_addresses(program),
        })
    }
}

impl Composition {
    fn is_empty(&self) -> bool {
        self.ranges.is_empty()
            && self.functions.is_empty()
            && self.layout.is_none()
            && self.types.is_empty()
    }
}

/// Prepared view with the inputs from which it was composed.
///
/// A later `prepare` call compares the stored inputs with new knowledge and reuses the view
/// when they match.
pub struct Prepared {
    /// View to publish. The knowledge is composed over the baseline.
    pub view: ProgramView,

    /// Messages about the composition (e.g. saved items that were suspended).
    pub notes: Vec<String>,
    baseline: Arc<Program>,
    inputs: Inputs,
}

impl ClassificationRequest {
    /// Prepares the view of `knowledge` over `baseline`.
    ///
    /// Reuses `previous` when its baseline and composition inputs match. If only the labels
    /// changed, `previous` is reused with new labels. Otherwise a new program is composed, which
    /// needs `revision`.
    ///
    /// Composition may decode code through the engine, so callers run this on a worker thread.
    ///
    /// # Errors
    ///
    /// Returns an error when the request is cancelled, when composition fails, or when `revision`
    /// is `None` and a new program must be composed.
    pub fn prepare(
        &self,
        source: Option<&Path>,
        baseline: &ProgramView,
        initial_notes: Vec<String>,
        knowledge: &Knowledge,
        previous: Option<&Arc<Prepared>>,
        revision: Option<u64>,
    ) -> Result<Arc<Prepared>, String> {
        self.check_publication_cancelled()?;
        let inputs = Inputs::read(&baseline.program, knowledge)?;
        self.check_publication_cancelled()?;
        let reusable = previous.filter(|previous| {
            Arc::ptr_eq(&previous.baseline, &baseline.program)
                && previous.inputs.composition == inputs.composition
        });
        if let Some(previous) = reusable
            && previous.inputs.labels == inputs.labels
        {
            return Ok(previous.clone());
        }
        let (view, notes) = if let Some(previous) = reusable {
            // Names change only label rows, so the composed view is reused without
            // decoding or laying out its code again.
            (
                previous.view.with_user_labels(inputs.labels.clone()),
                previous.notes.clone(),
            )
        } else if inputs.composition.is_empty() && inputs.labels.is_empty() {
            (baseline.clone(), initial_notes)
        } else {
            let (mut program, mut notes) = if inputs.composition.is_empty() {
                ((*baseline.program).clone(), Vec::new())
            } else {
                let (mut program, notes) = self.run(source, &baseline.program, knowledge)?;
                program.revision = revision.ok_or("Analysis revision overflow")?;
                (program, notes)
            };
            program.user_labels = inputs.labels.clone();
            notes.extend(initial_notes);
            self.check_publication_cancelled()?;
            let view = ProgramView::new(program).map_err(str::to_owned)?;
            (view, notes)
        };
        self.check_publication_cancelled()?;
        Ok(Arc::new(Prepared {
            view,
            notes,
            baseline: baseline.program.clone(),
            inputs,
        }))
    }

    fn check_publication_cancelled(&self) -> Result<(), String> {
        if self.cancellation.is_cancelled() {
            Err("Classification cancelled".into())
        } else {
            Ok(())
        }
    }
}
