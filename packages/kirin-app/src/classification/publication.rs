//! Prepares classified views on a worker, including knowledge comparison and indexes.

use super::ClassificationRequest;
use crate::{
    knowledge::{ClassifiedRange, FunctionEdit, Knowledge},
    memory::layout::Layout,
    program_view::ProgramView,
};
use kirin_core::{program::Program, types::TypeTable};
use std::{collections::BTreeMap, path::Path, sync::Arc};

#[derive(PartialEq)]
struct Inputs {
    ranges: Vec<ClassifiedRange>,
    functions: BTreeMap<u64, FunctionEdit>,
    layout: Option<Layout>,
    types: TypeTable,
}

impl Inputs {
    fn read(program: &Program, knowledge: &Knowledge) -> Result<Self, String> {
        Ok(Self {
            ranges: knowledge.classifications(program)?,
            functions: knowledge.function_edits(program)?,
            layout: knowledge.memory_layout(program)?,
            types: knowledge.types(program),
        })
    }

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
        if let Some(previous) = previous
            && Arc::ptr_eq(&previous.baseline, &baseline.program)
            && previous.inputs == inputs
        {
            return Ok(previous.clone());
        }
        let (view, notes) = if inputs.is_empty() {
            (baseline.clone(), initial_notes)
        } else {
            let (mut program, mut notes) = self.run(source, &baseline.program, knowledge)?;
            program.revision = revision.ok_or("Analysis revision overflow")?;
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
