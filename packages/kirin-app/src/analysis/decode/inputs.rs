//! Inputs of background decoding from project knowledge.
//!
//! [`Inputs`] contains the knowledge facts needed for one baseline, and [`Prepared`] pairs them
//! with the baseline and knowledge allocations they were derived from on a worker thread.

use crate::knowledge::{ClassifiedRange, Knowledge};
use kirin_core::program::Program;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

/// Knowledge facts that background decoding needs for a single baseline.
pub struct Inputs {
    /// Address ranges the user classified.
    pub ranges: Vec<ClassifiedRange>,

    /// Seeds of the project, each with its chosen instruction set.
    pub seeds: BTreeMap<u64, Option<String>>,

    /// Starts of user-created functions.
    pub created: BTreeSet<u64>,

    /// If true, the baseline grew from a seed that the project removed or changed. The baseline
    /// must then be rebuilt.
    pub reset: bool,

    /// If true, the project has seeds that the baseline has not grown from yet.
    pub unseeded: bool,

    /// If true, some functions still need signature matching.
    pub unmatched: bool,
}

/// Inputs prepared for a specific baseline and knowledge document.
///
/// The preparation owns both `Arc`s so that their allocations remain alive and `matches` can compare
/// pointers. Revision numbers repeat when a project is reopened, so comparing them cannot tell two
/// preparations apart.
pub struct Prepared {
    /// Program that the inputs were derived from.
    pub baseline: Arc<Program>,

    /// Knowledge document that the inputs were read from.
    document: Arc<Knowledge>,

    /// Derived inputs, or the error from reading knowledge.
    pub result: Result<Inputs, String>,
}

impl Prepared {
    /// Derives the inputs from `document` and `baseline`.
    ///
    /// Parses knowledge and scans the baseline, so call it on a worker. A read error is stored in
    /// `result` instead of being returned.
    pub fn new(baseline: Arc<Program>, document: Arc<Knowledge>) -> Self {
        let result = (|| {
            let ranges = document.classifications(&baseline)?;
            let seeds = document.seeds(&baseline)?;
            let created = document.created_functions(&baseline)?;
            Ok(Inputs {
                reset: baseline
                    .seeds
                    .iter()
                    .any(|(address, isa)| seeds.get(address) != Some(isa)),
                unseeded: baseline.seeds != *seeds,
                unmatched: crate::analysis::open::identification_owed(&baseline, &created),
                ranges: ranges.to_vec(),
                seeds: seeds.clone(),
                created,
            })
        })();

        Self {
            baseline,
            document,
            result,
        }
    }

    /// Returns `true` if this preparation was made from exactly these allocations.
    pub fn matches(&self, baseline: &Arc<Program>, document: &Arc<Knowledge>) -> bool {
        Arc::ptr_eq(&self.baseline, baseline) && Arc::ptr_eq(&self.document, document)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inputs_reject_reopened_snapshots_and_track_seed_undo() {
        let baseline = Arc::new(kirin_core::program::sample());
        let path = std::env::temp_dir().join(format!(
            "kirin-scheduler-inputs-{}.kirin",
            crate::scratch::unique()
        ));
        let document = Arc::new(Knowledge::load_at(&baseline, None, path.clone()).unwrap());
        let prepared = Prepared::new(baseline.clone(), document.clone());
        assert!(prepared.matches(&baseline, &document));
        let same_revision_program = Arc::new((*baseline).clone());
        let same_revision_document =
            Arc::new(Knowledge::load_at(&baseline, None, path.clone()).unwrap());
        assert_eq!(same_revision_document.revision(), document.revision());
        assert!(!prepared.matches(&same_revision_program, &document));
        assert!(!prepared.matches(&baseline, &same_revision_document));
        let seeded = Arc::new(
            document
                .add_seed(document.revision(), &baseline, 0x1000, None)
                .unwrap(),
        );
        assert!(!prepared.matches(&baseline, &seeded));
        let added = Prepared::new(baseline.clone(), seeded.clone());
        let added_input = added.result.as_ref().unwrap();
        assert!(added_input.unseeded);
        assert!(!added_input.reset);
        assert_eq!(added_input.seeds.get(&0x1000), Some(&None));
        let mut decoded = (*baseline).clone();
        decoded.seeds = added_input.seeds.clone();
        let decoded = Arc::new(decoded);
        let ready = Prepared::new(decoded.clone(), seeded.clone());
        assert!(!ready.result.as_ref().unwrap().unseeded);
        let undone = Arc::new(seeded.undo(seeded.revision()).unwrap());
        let removed = Prepared::new(decoded, undone);
        assert!(removed.result.as_ref().unwrap().reset);
        std::fs::remove_file(path).unwrap();
    }
}
