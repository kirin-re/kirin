//! Classification of byte ranges as code, data, or undefined.
//!
//! Classifications are layered over automatic analysis. Each range is stored as two assertions
//! keyed by its start address. One contains the classification. The other contains the exclusive
//! end address.

use super::*;
use kirin_core::data::DataType;
use std::{collections::BTreeMap, ops::Range};

const KIND: &str = "analysis.classification";
const END: &str = "analysis.range-end";

/// User interpretation of a byte range.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Classification {
    /// Bytes that are disassembled as instructions.
    Code,

    /// Bytes that are neither code nor data, whatever analysis finds.
    Undefined,

    /// Items of this type that fill the range. A string is one item over the whole range.
    Data(DataType),
}

/// Maximum number of data items that a single classified range may create.
///
/// Larger tables belong in an array, which costs one object instead of one per element.
pub const MAX_ITEMS_PER_RANGE: u64 = 0x1_0000;

impl Classification {
    fn value(self) -> String {
        match self {
            Self::Code => "code".into(),
            Self::Undefined => "undefined".into(),
            Self::Data(kind) => format!("data:{kind}"),
        }
    }

    fn parse(value: &str) -> Option<Self> {
        match value {
            "code" => Some(Self::Code),
            "undefined" => Some(Self::Undefined),
            _ => value.strip_prefix("data:")?.parse().ok().map(Self::Data),
        }
    }

    // Returns the size of one item, or `None` for a type with no fixed item size (a string, for
    // example).
    fn unit(self, program: &Program) -> Option<u64> {
        match self {
            Self::Data(kind) => kind.unit(program.layout, &program.types),
            _ => None,
        }
    }

    // Returns the parts of `existing` that remain after `cut` replaces some of it.
    //
    // A partly replaced item is released whole instead of being reinterpreted from its
    // middle.
    fn remainder(
        self,
        program: &Program,
        existing: &Range<u64>,
        cut: &Range<u64>,
    ) -> [Range<u64>; 2] {
        let (before, after) = match self {
            Self::Data(_) => match self.unit(program) {
                Some(unit) => (
                    existing.start + (cut.start.saturating_sub(existing.start)) / unit * unit,
                    existing.start
                        + (cut.end.min(existing.end) - existing.start).div_ceil(unit) * unit,
                ),
                None => (existing.start, existing.end),
            },
            _ => (cut.start, cut.end),
        };
        [
            existing.start..before.clamp(existing.start, existing.end),
            after.clamp(existing.start, existing.end)..existing.end,
        ]
    }

    /// Returns the undo label of an edit that applies this classification.
    pub fn action(self) -> Action {
        match self {
            Self::Code => Action::DisassembleBytes,
            Self::Undefined => Action::UndefineBytes,
            Self::Data(_) => Action::DefineData,
        }
    }
}

/// Range of virtual addresses and its user classification.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClassifiedRange {
    /// Virtual addresses the classification applies to.
    pub range: Range<u64>,
    /// Classification of every byte in `range`.
    pub classification: Classification,
}

impl Knowledge {
    /// Returns the user classifications of `program` sorted by start address.
    ///
    /// Only explicit classifications are returned. Automatic analysis applies to every byte outside
    /// them.
    ///
    /// # Errors
    ///
    /// Returns a message if a saved classification is invalid, ranges overlap, or the saved memory
    /// layout is invalid.
    pub fn classifications(&self, program: &Program) -> Result<&[ClassifiedRange], String> {
        let parsed = self.index.classifications.get_or_init(|| {
            self.grouped(|property| matches!(property, KIND | END))
                .into_iter()
                .map(|(scope, entries)| (scope, parse_ranges(entries)))
                .collect()
        });
        let ranges = scoped(parsed, program)?.map_or(&[][..], Vec::as_slice);

        // A saved memory layout may map ranges that the loaded program does not.
        if !ranges.is_empty() && self.memory_layout(program)?.is_none() {
            for entry in ranges {
                validate_range(program, &entry.range)?;
            }
        }
        Ok(ranges)
    }

    /// Classifies `range` as one undo step.
    ///
    /// With `None`, the user classification is removed, and automatic analysis applies again.
    ///
    /// # Errors
    ///
    /// Returns the same errors as [`Self::classify_ranges`].
    pub fn classify(
        &self,
        expected_revision: u64,
        program: &Program,
        range: Range<u64>,
        classification: Option<Classification>,
    ) -> Result<Self, String> {
        self.classify_ranges(expected_revision, program, &[range], classification)
    }

    /// Classifies every range in `ranges` atomically. The edit is one undo step.
    ///
    /// # Errors
    ///
    /// Returns a message in these cases:
    ///
    /// - The revision is stale.
    /// - A range is empty or not contiguous mapped memory.
    /// - The data type does not fit a range.
    /// - The commit fails.
    pub fn classify_ranges(
        &self,
        expected_revision: u64,
        program: &Program,
        ranges: &[Range<u64>],
        classification: Option<Classification>,
    ) -> Result<Self, String> {
        if expected_revision != self.revision() {
            return Err(tr!("project-changed-retry"));
        }
        let changes = self.classification_changes(program, ranges, classification)?;
        let action = classification.map_or(Action::RestoreAnalysis, Classification::action);
        self.commit_changes(expected_revision, action, changes)
    }

    /// Returns the assertion changes that classify `ranges`. Callers commit them in a single
    /// transaction.
    pub(super) fn classification_changes(
        &self,
        program: &Program,
        ranges: &[Range<u64>],
        classification: Option<Classification>,
    ) -> Result<Vec<Change>, String> {
        if ranges.is_empty() {
            return Err(tr!("knowledge-no-range"));
        }
        for range in ranges {
            validate_range(program, range)?;
            if let Some(Classification::Data(kind)) = classification {
                validate_data(program, range, kind)?;
            }
        }
        let previous = self.classifications(program)?;
        let mut next = previous.to_vec();

        for range in ranges {
            let mut updated = Vec::new();

            for existing in &next {
                if existing.range.end <= range.start || existing.range.start >= range.end {
                    updated.push(existing.clone());
                    continue;
                }
                for range in existing
                    .classification
                    .remainder(program, &existing.range, range)
                {
                    if !range.is_empty() {
                        updated.push(ClassifiedRange {
                            range,
                            classification: existing.classification,
                        });
                    }
                }
            }
            if let Some(classification) = classification {
                updated.push(ClassifiedRange {
                    range: range.clone(),
                    classification,
                });
            }
            next = updated;
        }
        next.sort_by_key(|r| r.range.start);

        // Merges only ranges that stay within contiguous mapped memory. A named section
        // boundary is not a hole, so a saved classification that crosses one remains valid.
        let mut normalized: Vec<ClassifiedRange> = Vec::new();

        for current in next {
            if let Some(last) = normalized.last_mut()
                && last.range.end == current.range.start
                && last.classification == current.classification

                // Each string is a single object, so adjacent strings stay separate.
                && !matches!(current.classification, Classification::Data(DataType::String(_)))
                && validate_range(program, &(last.range.start..current.range.end)).is_ok()
            {
                last.range.end = current.range.end;
            } else {
                normalized.push(current);
            }
        }
        Ok(diff(program, previous, &normalized))
    }

    /// Returns the user classifications of `program` with `batch`'s staged changes overlaid.
    pub fn classifications_with_batch(
        &self,
        program: &Program,
        batch: &Batch,
    ) -> Result<Vec<ClassifiedRange>, String> {
        let mut merged: BTreeMap<AssertionKey, Assertion> = self
            .project
            .assertions()
            .filter(|(k, _)| {
                matches!(k.property.as_str(), KIND | END)
                    && k.location.image == program.image
                    && k.location.address_space == program.address_space
            })
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        for (k, change) in &batch.changes {
            if matches!(k.property.as_str(), KIND | END)
                && k.location.image == program.image
                && k.location.address_space == program.address_space
            {
                match &change.after {
                    Some(a) => {
                        merged.insert(k.clone(), a.clone());
                    }
                    None => {
                        merged.remove(k);
                    }
                }
            }
        }
        let entries: Vec<(&AssertionKey, &Assertion)> = merged.iter().collect();
        parse_ranges(entries)
    }

    /// Stages classification of `ranges` into `batch` (RFC 0007, 0013), validating against both
    /// the snapshot and any types/classifications already staged in `batch`.
    pub fn batch_classify(
        &self,
        batch: &mut Batch,
        program: &Program,
        ranges: &[Range<u64>],
        classification: Option<Classification>,
    ) -> Result<(), String> {
        if ranges.is_empty() {
            return Err(tr!("knowledge-no-range"));
        }
        let mut overlaid = program.clone();
        overlaid.types = Arc::new(self.types_with_batch(program, batch));
        for range in ranges {
            validate_range(&overlaid, range)?;
            if let Some(Classification::Data(kind)) = classification {
                validate_data(&overlaid, range, kind)?;
            }
        }
        let previous = self.classifications_with_batch(&overlaid, batch)?;
        let mut next = previous.clone();
        for range in ranges {
            let mut updated = Vec::new();
            for existing in &next {
                if existing.range.end <= range.start || existing.range.start >= range.end {
                    updated.push(existing.clone());
                    continue;
                }
                for rem in existing
                    .classification
                    .remainder(&overlaid, &existing.range, range)
                {
                    if !rem.is_empty() {
                        updated.push(ClassifiedRange {
                            range: rem,
                            classification: existing.classification,
                        });
                    }
                }
            }
            if let Some(classification) = classification {
                updated.push(ClassifiedRange {
                    range: range.clone(),
                    classification,
                });
            }
            next = updated;
        }
        next.sort_by_key(|r| r.range.start);
        let mut normalized: Vec<ClassifiedRange> = Vec::new();
        for current in next {
            if let Some(last) = normalized.last_mut()
                && last.range.end == current.range.start
                && last.classification == current.classification
                && !matches!(
                    current.classification,
                    Classification::Data(DataType::String(_))
                )
                && validate_range(&overlaid, &(last.range.start..current.range.end)).is_ok()
            {
                last.range.end = current.range.end;
            } else {
                normalized.push(current);
            }
        }
        let changes = diff(&overlaid, &previous, &normalized);
        batch.apply_changes(self, changes)?;
        for range in ranges {
            batch.record_classification_range(&overlaid, range.clone());
        }
        if let Some(Classification::Data(DataType::Typed { id, .. })) = classification {
            batch.record_referenced_type(self, &overlaid, id);
        }
        Ok(())
    }
}

pub(super) fn parse_ranges_pub(
    entries: Vec<(&AssertionKey, &Assertion)>,
) -> Result<Vec<ClassifiedRange>, String> {
    parse_ranges(entries)
}

// Returns the assertion changes that turn the `previous` classifications into `next`.
pub(super) fn diff(
    program: &Program,
    previous: &[ClassifiedRange],
    next: &[ClassifiedRange],
) -> Vec<Change> {
    let before = assertions(program, previous);
    let after = assertions(program, next);
    let keys: std::collections::BTreeSet<_> = before.keys().chain(after.keys()).cloned().collect();
    keys.into_iter()
        .filter_map(|key| {
            let old = before.get(&key).cloned();
            let new = after.get(&key).cloned();
            (old != new).then_some(Change {
                key,
                before: old,
                after: new,
            })
        })
        .collect()
}

// Parses the saved classifications of a single program. The result is sorted by start address.
fn parse_ranges(entries: Vec<(&AssertionKey, &Assertion)>) -> Result<Vec<ClassifiedRange>, String> {
    let mut fields: BTreeMap<u64, (Option<&str>, Option<&str>)> = BTreeMap::new();
    for (key, assertion) in entries {
        let fields = fields.entry(key.location.virtual_address).or_default();
        if key.property == KIND {
            fields.0 = Some(&assertion.value);
        } else {
            fields.1 = Some(&assertion.value);
        }
    }

    let mut ranges: Vec<ClassifiedRange> = Vec::new();
    for (start, (kind, end)) in fields {
        let classification = kind
            .and_then(Classification::parse)
            .ok_or("Invalid project classification")?;
        let end = end
            .and_then(|s| s.parse().ok())
            .ok_or("Invalid classification end")?;
        let range = start..end;
        if range.is_empty() {
            return Err("Invalid classification range".into());
        }
        if ranges
            .last()
            .is_some_and(|previous| previous.range.end > start)
        {
            return Err("Project classifications overlap".into());
        }
        ranges.push(ClassifiedRange {
            range,
            classification,
        });
    }
    Ok(ranges)
}

fn validate_range(program: &Program, range: &Range<u64>) -> Result<(), String> {
    if !program.contains_range(range) {
        return Err(tr!("select-mapped-range"));
    }
    Ok(())
}

fn validate_data(program: &Program, range: &Range<u64>, kind: DataType) -> Result<(), String> {
    let length = range.end - range.start;

    match kind.unit(program.layout, &program.types) {
        Some(unit) if !length.is_multiple_of(unit) => Err(tr!(
            "knowledge-data-not-divisible",
            length = format!("0x{length:x}"),
            unit = unit,
            data_type = kind.spelled(&program.types)
        )),
        Some(unit) if length / unit > MAX_ITEMS_PER_RANGE => Err(tr!(
            "knowledge-data-too-many-items",
            count = length / unit,
            array = format!(
                "{}[{}]",
                match kind {
                    DataType::Array { element, .. } => element.to_string(),
                    _ => kind.to_string(),
                },
                length
                    / match kind {
                        DataType::Array { element, .. } => element.size(program.layout),
                        _ => unit,
                    }
            )
        )),
        None if matches!(kind, DataType::Array { .. }) => Err(tr!("type-size-too-large")),
        None if !length.is_multiple_of(string_unit(kind)) => Err(tr!("knowledge-utf16-odd-length")),
        _ => Ok(()),
    }
}

// Returns the code unit size of a string type, or 1 for any other type.
fn string_unit(kind: DataType) -> u64 {
    match kind {
        DataType::String(encoding) => encoding.unit(),
        _ => 1,
    }
}

fn assertions(program: &Program, ranges: &[ClassifiedRange]) -> BTreeMap<AssertionKey, Assertion> {
    ranges
        .iter()
        .flat_map(|entry| {
            [
                (KIND, entry.classification.value()),
                (END, entry.range.end.to_string()),
            ]
            .map(|(property, value)| {
                (
                    AssertionKey {
                        location: program.location(entry.range.start),
                        property: property.into(),
                    },
                    Assertion {
                        value,
                        origin: Origin::User,
                    },
                )
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Database(PathBuf);
    impl Drop for Database {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    fn database() -> Database {
        Database(std::env::temp_dir().join(format!(
            "kirin-classification-{}.kirin",
            crate::scratch::unique()
        )))
    }

    fn ranges(document: &Knowledge, program: &Program) -> Vec<(Range<u64>, Classification)> {
        document
            .classifications(program)
            .unwrap()
            .iter()
            .map(|r| (r.range.clone(), r.classification))
            .collect()
    }

    #[test]
    fn classification_splits_merges_reopens_and_undoes_with_annotations() {
        use Classification::{Code, Undefined};
        let program = kirin_core::program::sample();
        let database = database();
        let initial = Knowledge::load_at(&program, None, database.0.clone()).unwrap();
        let code = initial
            .classify(0, &program, 0x1000..0x1020, Some(Code))
            .unwrap();
        let middle = code
            .classify(1, &program, 0x1008..0x1010, Some(Undefined))
            .unwrap();

        assert_eq!(
            ranges(&middle, &program),
            vec![
                (0x1000..0x1008, Code),
                (0x1008..0x1010, Undefined),
                (0x1010..0x1020, Code)
            ]
        );

        let reloaded = Knowledge::load_at(&program, None, database.0.clone()).unwrap();
        assert_eq!(ranges(&reloaded, &program), ranges(&middle, &program));
        assert_eq!(reloaded.undo_label().as_deref(), Some("undefine bytes"));
        let restored = reloaded.undo(2).unwrap();
        assert_eq!(ranges(&restored, &program), vec![(0x1000..0x1020, Code)]);
        let redone = restored.redo(3).unwrap();
        assert_eq!(ranges(&redone, &program), ranges(&middle, &program));
        let merged = redone
            .classify(4, &program, 0x1008..0x1010, Some(Code))
            .unwrap();
        assert_eq!(ranges(&merged, &program), vec![(0x1000..0x1020, Code)]);
        let automatic = merged.classify(5, &program, 0x1008..0x1010, None).unwrap();
        assert_eq!(
            ranges(&automatic, &program),
            vec![(0x1000..0x1008, Code), (0x1010..0x1020, Code)]
        );

        let named = automatic
            .edit(
                6,
                &program,
                program.location(0x1000),
                Property::Name,
                "entry".into(),
            )
            .unwrap();
        assert_eq!(ranges(&named, &program), ranges(&automatic, &program));
        let undone = named.undo(7).unwrap();
        assert_eq!(
            undone.value(&program.location(0x1000), Property::Name),
            None
        );
        assert_eq!(ranges(&undone, &program), ranges(&automatic, &program));
        assert_eq!(
            &std::fs::read(&database.0).unwrap()[..16],
            b"SQLite format 3\0"
        );
    }

    #[test]
    fn saved_intent_survives_loader_section_refinement() {
        let mut program = kirin_core::program::sample();
        let database = database();
        let initial = Knowledge::load_at(&program, None, database.0.clone()).unwrap();
        let saved = initial
            .classify(0, &program, 0x1000..0x1020, Some(Classification::Undefined))
            .unwrap();
        let mut remainder = program.regions[0].clone();

        program.regions[0].length = 0x10;
        remainder.start += 0x10;
        remainder.length -= 0x10;
        remainder.name = ".next".into();
        program.regions.insert(1, remainder);
        assert_eq!(
            ranges(&saved, &program),
            vec![(0x1000..0x1020, Classification::Undefined)]
        );

        let reloaded = Knowledge::load_at(&program, None, database.0.clone()).unwrap();
        assert_eq!(ranges(&reloaded, &program), ranges(&saved, &program));
        assert!(program.contains_range(&(0x1000..0x1020)));
        program.regions[1].start += 1;
        assert!(!program.contains_range(&(0x1000..0x1020)));
        assert!(reloaded.classifications(&program).is_err());
    }

    #[test]
    fn disjoint_edits_preserve_gaps_and_undo_atomically() {
        use Classification::{Code, Undefined};
        let program = kirin_core::program::sample();
        let database = database();
        let initial = Knowledge::load_at(&program, None, database.0.clone()).unwrap();
        let code = initial
            .classify(0, &program, 0x1000..0x1020, Some(Code))
            .unwrap();
        let selected = [0x1002..0x1004, 0x1010..0x1014];
        let changed = code
            .classify_ranges(1, &program, &selected, Some(Undefined))
            .unwrap();

        assert_eq!(
            ranges(&changed, &program),
            vec![
                (0x1000..0x1002, Code),
                (0x1002..0x1004, Undefined),
                (0x1004..0x1010, Code),
                (0x1010..0x1014, Undefined),
                (0x1014..0x1020, Code)
            ]
        );

        let undone = changed.undo(2).unwrap();
        assert_eq!(ranges(&undone, &program), ranges(&code, &program));
        assert!(
            undone
                .classify_ranges(3, &program, &[0x1002..0x1004, 0..1], Some(Undefined))
                .is_err()
        );

        let reloaded = Knowledge::load_at(&program, None, database.0.clone()).unwrap();
        assert_eq!(reloaded.revision(), 3);
        assert_eq!(ranges(&reloaded, &program), ranges(&code, &program));
        assert!(reloaded.classify_ranges(3, &program, &[], None).is_err());
    }

    #[test]
    fn rejects_stale_or_invalid_edits_and_does_not_add_noop_history() {
        let program = kirin_core::program::sample();
        let database = database();
        let initial = Knowledge::load_at(&program, None, database.0.clone()).unwrap();

        for range in [0..1, 0x1000..0x1000, 0x1000..u64::MAX] {
            assert!(
                initial
                    .classify(0, &program, range, Some(Classification::Code))
                    .is_err()
            );
        }

        let code = initial
            .classify(0, &program, 0x1000..0x1010, Some(Classification::Code))
            .unwrap();

        assert!(
            initial
                .classify(0, &program, 0x1010..0x1020, Some(Classification::Code))
                .is_err()
        );
        assert!(code.classify(0, &program, 0x1010..0x1020, None).is_err());
        let noop = code
            .classify(1, &program, 0x1002..0x1004, Some(Classification::Code))
            .unwrap();
        assert_eq!(noop.revision(), 1);
        assert_eq!(noop.undo_label().as_deref(), Some("disassemble bytes"));
        assert!(
            noop.undo(1)
                .unwrap()
                .classifications(&program)
                .unwrap()
                .is_empty()
        );
    }
}
