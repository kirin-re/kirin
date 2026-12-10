//! Prepares classified views on a worker, including knowledge comparison and indexes.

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

    /// Addresses the user named, which only add label rows to the listing.
    labels: BTreeSet<u64>,
}

// Knowledge that changes the composed program itself.
#[derive(PartialEq)]
struct Composition {
    ranges: Vec<ClassifiedRange>,
    functions: BTreeMap<u64, FunctionEdit>,
    layout: Option<Layout>,

    /// User type overrides. The debug-info types are part of the baseline.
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

/// A worker-built view and the knowledge it read.
///
/// Sharing the whole result keeps input inventories out of GUI-thread clones and
/// comparisons.
pub struct Prepared {
    pub view: ProgramView,
    pub notes: Vec<String>,
    baseline: Arc<Program>,
    inputs: Inputs,
}

impl ClassificationRequest {
    /// Prepares a view for publication.
    ///
    /// Runs on a worker, because even determining whether the previous result is reusable
    /// parses saved knowledge. `revision` is required only when composing a new
    /// analysis snapshot.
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
