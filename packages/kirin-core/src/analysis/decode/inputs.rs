//! Immutable scheduler inputs prepared away from rendering.
use crate::knowledge::{ClassifiedRange, Knowledge};
use kirin_model::program::Program;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

pub struct Inputs {
    pub ranges: Vec<ClassifiedRange>,
    pub seeds: BTreeMap<u64, Option<String>>,
    pub created: BTreeSet<u64>,
    pub reset: bool,
    pub unseeded: bool,
    pub unmatched: bool,
}

/// Retains both input allocations so equal revision numbers from a reopened
/// project cannot match an earlier preparation.
pub struct Prepared {
    pub baseline: Arc<Program>,
    document: Arc<Knowledge>,
    pub result: Result<Inputs, String>,
}
impl Prepared {
    /// Parse knowledge and scan the baseline on a worker.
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
                unseeded: baseline.seeds != seeds,
                unmatched: crate::analysis::open::identification_owed(&baseline, &created),
                ranges,
                seeds,
                created,
            })
        })();
        Self {
            baseline,
            document,
            result,
        }
    }
    pub fn matches(&self, baseline: &Arc<Program>, document: &Arc<Knowledge>) -> bool {
        Arc::ptr_eq(&self.baseline, baseline) && Arc::ptr_eq(&self.document, document)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inputs_reject_reopened_snapshots_and_track_seed_undo() {
        let baseline = Arc::new(kirin_model::program::sample());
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
