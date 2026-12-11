//! Headless state and navigation logic for a program view.
//!
//! A program view has two presentations:
//!
//! - `linear` holds the listing of the program and everything shown around it: the cursor,
//!   sticky headings, branch arrows, minimap, previews and copying.
//! - `graph` lays out the control-flow graph of a function.

pub mod graph;
pub mod linear;

use crate::navigation::{Navigation, Presentation};
use kirin_core::{Selection, program::Program};
use linear::{FoldKind, Listing, has_label_row};
use std::sync::Arc;

/// Navigation jump relative to the selected address.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Jump {
    /// Start of the function containing the selection.
    FunctionStart,
    NextFunction,
    PreviousFunction,

    /// Next basic block start in the containing function.
    NextBlock,

    /// Previous basic block start in the containing function.
    PreviousBlock,

    /// Single target that the selected instruction references.
    Target,
    NextUnclassified,
    NextData,
    NextCode,
}

/// Cached walking jump as `(jump, from address, destination)`.
type Walk = (Jump, u64, Option<u64>);

/// Immutable program snapshot with its derived listing, indexes, and navigation state.
#[derive(Clone)]
pub struct ProgramView {
    pub program: Arc<Program>,

    /// Number of hex digits in the address column: 8, or 16 if any region ends above 4 GiB.
    pub address_digits: usize,
    pub references: Arc<crate::references::Index>,
    pub listing: Arc<Listing>,
    pub overview: Arc<crate::program_view::linear::minimap::Overview>,
    pub navigation: Navigation,

    /// Starts of the padding runs the user expanded. This is view state only.
    pub expanded_padding: Arc<std::collections::BTreeSet<u64>>,

    /// Starts of the arrays and user-typed items the user collapsed. This is view state only.
    pub collapsed_items: Arc<std::collections::BTreeSet<u64>>,

    /// Cached destinations of jumps that walk a run of code, keyed by jump and address.
    ///
    /// Menus ask for these destinations every time they draw, and a run in a large program
    /// can hold most of its instructions. The cache is shared with clones, which hold the
    /// same program.
    walks: Arc<std::sync::Mutex<Vec<Walk>>>,
}

/// Instruction count from which a snapshot builds its parts on several threads.
const PARALLEL_SNAPSHOT: usize = 50_000;

impl ProgramView {
    /// Builds the listing, reference index, and overview for `program`.
    ///
    /// # Errors
    ///
    /// Returns an error if the listing cannot be built or the program has no mapped content.
    pub fn new(program: Program) -> Result<Self, &'static str> {
        program.functions.prepare_index();
        program.instructions.prepare_coverage();

        // The references index reads only the program, so on a large program it is built
        // in parallel with the listing.
        let (listing, references) = std::thread::scope(|scope| {
            let references = (program.instructions.len() >= PARALLEL_SNAPSHOT)
                .then(|| scope.spawn(|| crate::references::Index::new(&program)));
            let listing = Listing::new(&program);
            let references = match references {
                Some(thread) => thread.join().expect("references index panicked"),
                None => crate::references::Index::new(&program),
            };
            (listing, references)
        });
        let listing = listing?;
        let references = Arc::new(references);
        let first = listing
            .row(0)
            .ok_or("Program has no mapped content")?
            .address();
        let navigation = Navigation::new(program.location(first));
        let overview = Arc::new(crate::program_view::linear::minimap::Overview::new(
            &listing,
            &program.regions,
        ));

        let address_digits = if program
            .regions
            .iter()
            .any(|region| region.end().unwrap_or(region.start) > u32::MAX as u64)
        {
            16
        } else {
            8
        };

        Ok(Self {
            address_digits,
            references,
            overview,
            program: Arc::new(program),
            listing: Arc::new(listing),
            navigation,
            expanded_padding: Default::default(),
            collapsed_items: Default::default(),
            walks: Default::default(),
        })
    }

    /// Expands or collapses the array or user-typed item containing `address`.
    ///
    /// Returns `true` if the listing changed.
    pub fn set_item_expanded(&mut self, address: u64, expand: bool) -> bool {
        let Some((range, _)) = self.listing.item_at(address) else {
            return false;
        };
        if !Arc::make_mut(&mut self.listing).set_item_expanded(range.start, expand) {
            return false;
        }
        if expand {
            Arc::make_mut(&mut self.collapsed_items).remove(&range.start);
        } else {
            Arc::make_mut(&mut self.collapsed_items).insert(range.start);
        }
        self.overview = Arc::new(crate::program_view::linear::minimap::Overview::new(
            &self.listing,
            &self.program.regions,
        ));
        true
    }

    /// Expands or collapses the padding run containing `address`.
    ///
    /// Returns `true` if the listing changed.
    pub fn set_padding_expanded(&mut self, address: u64, expand: bool) -> bool {
        let Some((range, _)) = self.listing.padding_at(address) else {
            return false;
        };
        if !Arc::make_mut(&mut self.listing).set_padding_expanded(range.start, expand) {
            return false;
        }
        if expand {
            Arc::make_mut(&mut self.expanded_padding).insert(range.start);
        } else {
            Arc::make_mut(&mut self.expanded_padding).remove(&range.start);
        }
        self.overview = Arc::new(crate::program_view::linear::minimap::Overview::new(
            &self.listing,
            &self.program.regions,
        ));
        true
    }

    /// Returns this view with the user names at `labels`, editing only the label rows.
    ///
    /// The program is otherwise unchanged, so the references index and cached walks are
    /// shared.
    pub fn with_user_labels(&self, labels: std::collections::BTreeSet<u64>) -> Self {
        let mut program = (*self.program).clone();
        let changed: Vec<u64> = program
            .user_labels
            .symmetric_difference(&labels)
            .copied()
            .collect();
        program.user_labels = labels;
        let mut listing = (*self.listing).clone();
        let mut edited = false;
        for address in changed {
            edited |= listing.set_label(address, has_label_row(&program, address));
        }
        let mut view = self.clone();
        view.program = Arc::new(program);
        if edited {
            view.overview = Arc::new(crate::program_view::linear::minimap::Overview::new(
                &listing,
                &view.program.regions,
            ));
            view.listing = Arc::new(listing);
        }
        view
    }

    /// Applies coalesced expansion choices, rebuilding row offsets and the overview once.
    ///
    /// Each key is the kind and start address of a fold, and each value is true to expand
    /// it. Keys that do not name the start of a fold are ignored. Meant to run on a worker.
    pub fn set_expansions(&mut self, choices: &std::collections::BTreeMap<(FoldKind, u64), bool>) {
        for (&(kind, address), &expand) in choices {
            let Some((range, _)) = self
                .listing
                .fold_at(kind, address)
                .filter(|(range, _)| range.start == address)
            else {
                continue;
            };

            // Items start expanded and padding starts collapsed, so each set holds the
            // exceptions.
            let (exceptions, exception) = match kind {
                FoldKind::Item => (Arc::make_mut(&mut self.collapsed_items), !expand),
                FoldKind::Padding => (Arc::make_mut(&mut self.expanded_padding), expand),
            };
            if exception {
                exceptions.insert(range.start);
            } else {
                exceptions.remove(&range.start);
            }
        }

        if Arc::make_mut(&mut self.listing)
            .restore_expansion(&self.expanded_padding, &self.collapsed_items)
        {
            self.overview = Arc::new(crate::program_view::linear::minimap::Overview::new(
                &self.listing,
                &self.program.regions,
            ));
        }
    }

    /// Carries expanded padding and collapsed arrays over from the `previous` view.
    ///
    /// Choices for items that no longer exist are dropped.
    pub fn keep_padding(&mut self, previous: &ProgramView) {
        if previous.expanded_padding.is_empty() && previous.collapsed_items.is_empty() {
            return;
        }

        let listing = Arc::make_mut(&mut self.listing);
        listing.restore_expansion(&previous.expanded_padding, &previous.collapsed_items);
        self.expanded_padding = Arc::new(
            previous
                .expanded_padding
                .iter()
                .copied()
                .filter(|start| {
                    listing
                        .padding_at(*start)
                        .is_some_and(|(range, expanded)| range.start == *start && expanded)
                })
                .collect(),
        );

        self.collapsed_items = Arc::new(
            previous
                .collapsed_items
                .iter()
                .copied()
                .filter(|start| {
                    listing
                        .item_at(*start)
                        .is_some_and(|(range, expanded)| range.start == *start && !expanded)
                })
                .collect(),
        );

        self.overview = Arc::new(crate::program_view::linear::minimap::Overview::new(
            &self.listing,
            &self.program.regions,
        ));
    }

    /// Installs `navigation` from an earlier view, dropping visits that are no longer valid.
    ///
    /// If the current visit is invalid, the selection moves to the first region. A graph
    /// presentation falls back to the listing when the selection has no control flow.
    pub fn restore_navigation(&mut self, mut navigation: Navigation) {
        let valid = |visit: &crate::navigation::Visit| {
            let selection = &visit.selection;
            selection.location().image == self.program.image
                && selection.location().address_space == self.program.address_space
                && if selection.is_range() {
                    selection
                        .byte_ranges()
                        .is_some_and(|ranges| ranges.iter().all(|r| self.program.contains_range(r)))
                } else {
                    self.program
                        .regions
                        .iter()
                        .any(|r| r.contains(selection.location().virtual_address))
                }
        };
        navigation.retain_history(valid);

        if !valid(&navigation.current) {
            let address = self.program.regions[0].start;
            navigation.current.location = self.program.location(address);
            navigation.current.selection = Selection::Object(self.program.location(address));
            navigation.current.viewport.linear_top = address;
            navigation.current.presentation = Presentation::Linear;
        }

        if navigation.current.presentation == Presentation::Graph
            && self
                .program
                .function_at(navigation.current.selection.location().virtual_address)
                .is_none_or(|function| function.blocks.is_empty())
        {
            navigation.current.presentation = Presentation::Linear;
            navigation.current.viewport.linear_top =
                navigation.current.selection.location().virtual_address;
        }

        self.navigation = navigation;
    }

    /// Returns the address of the current selection.
    pub fn selected_address(&self) -> u64 {
        self.navigation.current.selection.location().virtual_address
    }

    /// Selects the object at `address` without adding a history visit.
    ///
    /// A graph presentation falls back to the listing if `address` has no control flow.
    ///
    /// # Errors
    ///
    /// Returns an error if `address` is not mapped.
    pub fn select(&mut self, address: u64) -> Result<(), &'static str> {
        if !self.program.regions.iter().any(|r| r.contains(address)) {
            return Err("Address is not mapped");
        }
        self.navigation
            .select(Selection::Object(self.program.location(address)));
        if self.navigation.current.presentation == Presentation::Graph
            && self
                .program
                .function_at(address)
                .is_none_or(|f| f.blocks.is_empty())
        {
            self.navigation.current.presentation = Presentation::Linear;
            self.navigation.current.viewport.linear_top = address;
        }
        Ok(())
    }

    /// Selects the half-open byte `range` without adding a history visit.
    ///
    /// # Errors
    ///
    /// Returns an error if `range` is empty or not contained in contiguous mapped memory.
    pub fn select_range(&mut self, range: std::ops::Range<u64>) -> Result<(), &'static str> {
        if !self.program.contains_range(&range) {
            return Err("Selection must be contained in contiguous mapped memory");
        }
        self.select(range.start)?;
        self.navigation.select(Selection::Range {
            start: self.program.location(range.start),
            length: range.end - range.start,
        });
        Ok(())
    }

    /// Selects `selection` without adding a history visit.
    ///
    /// # Errors
    ///
    /// Returns an error if the selection belongs to another image or address space, or if
    /// any of its ranges is invalid or unmapped. The current selection is then unchanged.
    pub fn select_selection(&mut self, selection: Selection) -> Result<(), &'static str> {
        let location = selection.location();
        if location.image != self.program.image
            || location.address_space != self.program.address_space
        {
            return Err("Selection belongs to another image or address space");
        }
        if !selection.is_range() {
            return self.select(location.virtual_address);
        }
        let ranges = selection.byte_ranges().ok_or("Invalid selection ranges")?;
        if ranges
            .iter()
            .any(|range| !self.program.contains_range(range))
        {
            return Err("Each selection range must be mapped");
        }
        self.select(location.virtual_address)?;
        self.navigation.select(selection);
        Ok(())
    }

    /// Selects the half-open range of the basic block starting at `start`.
    ///
    /// Does not add a history visit.
    ///
    /// # Errors
    ///
    /// Returns an error if no known basic block starts at `start`.
    pub fn select_block(&mut self, start: u64) -> Result<(), &'static str> {
        let block = self
            .program
            .function_at(start)
            .and_then(|function| function.blocks.iter().find(|block| block.start == start))
            .ok_or("No basic block starts at this address")?;
        self.select_range(block.start..block.end)
    }

    /// Returns `true` if the current selection contains `address`.
    pub fn selection_contains(&self, address: u64) -> bool {
        self.navigation.current.selection.contains(address)
    }

    /// Navigates to `address`, adding a history visit.
    ///
    /// The destination keeps the current presentation if `address` has control flow, and
    /// otherwise shows the listing scrolled to `address`.
    ///
    /// # Errors
    ///
    /// Returns an error if `address` is not mapped.
    pub fn navigate(&mut self, address: u64) -> Result<(), &'static str> {
        if !self.program.regions.iter().any(|r| r.contains(address)) {
            return Err("Address is not mapped");
        }
        let mut destination = self.navigation.current.clone();
        destination.location = self.program.location(address);
        destination.selection = Selection::Object(destination.location.clone());
        if self
            .program
            .function_at(address)
            .is_none_or(|f| f.blocks.is_empty())
        {
            destination.presentation = Presentation::Linear;
        }
        if destination.presentation == Presentation::Linear {
            destination.viewport.linear_top = address;
            destination.viewport.linear_left = 0.;
        }
        self.navigation.navigate(destination);
        Ok(())
    }

    /// Switches between the listing and graph presentations.
    ///
    /// # Errors
    ///
    /// Returns an error if the graph is requested for a selection without control flow.
    pub fn set_presentation(&mut self, mode: Presentation) -> Result<(), &'static str> {
        self.navigation.set_presentation(
            mode,
            self.program
                .function_at(self.selected_address())
                .is_some_and(|function| !function.blocks.is_empty()),
        )
    }

    /// Returns the destination of `jump` from the selected address.
    ///
    /// The destination comes from analysis facts only, independent of graph layout or
    /// rendering.
    ///
    /// # Errors
    ///
    /// Returns an error if there is no destination, the destination is not mapped, or a
    /// `Jump::Target` has several destinations to choose from.
    pub fn destination(&self, jump: Jump) -> Result<u64, &'static str> {
        let address = self.selected_address();
        let function = self.program.function_at(address);

        let target = match jump {
            Jump::FunctionStart => function.map(|f| f.start).filter(|start| *start != address),
            Jump::NextFunction => self.program.functions.next_start(address),
            Jump::PreviousFunction => {
                let before = function.map_or(address, |f| f.start);
                self.program.functions.previous_start(before)
            }
            Jump::NextBlock | Jump::PreviousBlock => function.and_then(|f| {
                let current = f
                    .blocks
                    .iter()
                    .find(|b| b.start <= address && address < b.end)
                    .map_or(address, |b| b.start);
                if matches!(jump, Jump::NextBlock) {
                    f.blocks
                        .iter()
                        .map(|b| b.start)
                        .filter(|start| *start > current)
                        .min()
                } else {
                    f.blocks
                        .iter()
                        .map(|b| b.start)
                        .filter(|start| *start < current)
                        .max()
                }
            }),
            Jump::NextUnclassified | Jump::NextCode => {
                let mut walks = self.walks.lock().unwrap();

                match walks.iter().find(|w| w.0 == jump && w.1 == address) {
                    Some(&(_, _, found)) => found,
                    None => {
                        let found = if jump == Jump::NextCode {
                            crate::program_view::linear::cursor::next_code(&self.program, address)
                        } else {
                            crate::program_view::linear::cursor::next_unclassified(
                                &self.program,
                                address,
                            )
                        };
                        if walks.len() >= 8 {
                            walks.remove(0);
                        }
                        walks.push((jump, address, found));
                        found
                    }
                }
            }
            Jump::NextData => {
                crate::program_view::linear::cursor::next_data(&self.program, address)
            }
            Jump::Target => {
                let targets = self.references.targets(&self.program, address);
                if targets.len() > 1 {
                    return Err("Multiple destinations; choose a reference");
                }
                targets.first().map(|reference| reference.target)
            }
        }
        .ok_or("No navigation destination")?;

        if !self
            .program
            .regions
            .iter()
            .any(|region| region.contains(target))
        {
            return Err("Destination is not mapped");
        }

        Ok(target)
    }

    /// Selects the next or previous selectable row and returns its row index.
    ///
    /// Heading rows are skipped. The frontend reveals the returned row without adding
    /// history. Returns `None` if there is no such row.
    pub fn step(&mut self, forward: bool) -> Option<u64> {
        let current = self.listing.row_for_address(self.selected_address())? as i64;
        let direction = if forward { 1 } else { -1 };
        let mut next = current + direction;

        while next >= 0 && next < self.listing.len() as i64 {
            if let Some(row) = self.listing.row(next as u64)
                && row.takes_cursor()
                && row.address() != self.selected_address()
            {
                self.select(row.address()).ok()?;
                return Some(next as u64);
            }
            next += direction;
        }

        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn expansion_restore_preserves_choices_and_drops_reclassified_items() {
        use kirin_core::{
            data::{DataType, Scalar},
            program::{DefinedData, MemoryBlock},
        };

        let mut program = kirin_core::program::sample();
        program.instructions.clear();
        program.functions.clear();
        program.data.clear();
        program.memory = vec![MemoryBlock {
            start: 0x1000,
            length: 0x80,
            file_offset: 0,
            source: None,
            bytes: vec![0; 0x80].into(),
        }];

        program.data.push(DefinedData {
            address: 0x1040,
            bytes: vec![7; 32],
            label: "table".into(),
            display: String::new(),
            kind: DataType::Array {
                element: Scalar::Unsigned(1),
                count: 32,
            },
        });

        let mut previous = ProgramView::new(program.clone()).unwrap();
        assert!(previous.set_padding_expanded(0x1000, true));
        assert!(previous.set_item_expanded(0x1040, false));
        let untouched = ProgramView::new(program.clone()).unwrap();
        let mut batch = untouched.clone();
        batch.set_expansions(
            &[
                ((FoldKind::Padding, 0x1000), true),
                ((FoldKind::Item, 0x1040), false),
                ((FoldKind::Item, u64::MAX), false),
            ]
            .into_iter()
            .collect(),
        );

        assert_eq!(batch.listing.len(), previous.listing.len());
        assert_eq!(batch.expanded_padding, previous.expanded_padding);
        assert_eq!(batch.collapsed_items, previous.collapsed_items);
        assert!(untouched.expanded_padding.is_empty());
        assert!(untouched.collapsed_items.is_empty());
        assert!(!untouched.listing.padding_at(0x1000).unwrap().1);
        assert!(untouched.listing.item_at(0x1040).unwrap().1);
        let mut replacement = ProgramView::new(program.clone()).unwrap();
        replacement.keep_padding(&previous);
        assert_eq!(replacement.expanded_padding, previous.expanded_padding);
        assert_eq!(replacement.collapsed_items, previous.collapsed_items);
        assert_eq!(replacement.listing.len(), previous.listing.len());

        // Reapplying to an already-shaped listing must retain the choices.
        replacement.keep_padding(&previous);
        assert_eq!(replacement.expanded_padding, previous.expanded_padding);
        assert_eq!(replacement.collapsed_items, previous.collapsed_items);
        program.data.clear();
        program.memory.clear();
        let mut reclassified = ProgramView::new(program).unwrap();
        reclassified.keep_padding(&previous);
        assert!(reclassified.expanded_padding.is_empty());
        assert!(reclassified.collapsed_items.is_empty());
    }

    #[test]
    fn disjoint_selection_roundtrips_and_rejects_invalid_ranges_atomically() {
        let mut view = ProgramView::new(kirin_core::program::sample()).unwrap();
        let selection = Selection::from_ranges(
            view.program.location(0x1001),
            vec![0x1001..0x1004, 0x1045..0x1046],
        )
        .unwrap();
        view.select_selection(selection.clone()).unwrap();
        assert!(view.selection_contains(0x1002));
        assert!(!view.selection_contains(0x1010));
        assert!(view.selection_contains(0x1045));
        let saved = serde_json::to_string(&view.navigation).unwrap();
        let restored: Navigation = serde_json::from_str(&saved).unwrap();
        assert_eq!(restored.current.selection, selection);
        let invalid =
            Selection::from_ranges(view.program.location(0), vec![0..1, 0x1001..0x1004]).unwrap();
        assert!(view.select_selection(invalid).is_err());
        assert_eq!(view.navigation, restored);
    }

    #[test]
    fn block_selection_includes_the_last_instruction_and_preserves_history_and_camera() {
        let mut view = ProgramView::new(kirin_core::program::sample()).unwrap();
        view.navigate(0x1040).unwrap();
        view.navigate(0x1000).unwrap();
        view.navigation.current.presentation = Presentation::Graph;
        view.navigation.current.viewport.graph_center = [123., 456.];
        view.navigation.current.viewport.graph_scale = 1.75;
        let mut expected_navigation = view.navigation.clone();
        view.select_block(0x1000).unwrap();
        assert_eq!(
            view.navigation.current.selection,
            Selection::Range {
                start: view.program.location(0x1000),
                length: 9,
            }
        );

        // The two-byte terminal JE occupies 0x1007 and 0x1008.
        assert!(view.selection_contains(0x1007));
        assert!(view.selection_contains(0x1008));
        assert!(!view.selection_contains(0x1009));
        view.select_block(0x1009).unwrap();
        assert!(view.selection_contains(0x1011));
        assert!(!view.selection_contains(0x1012));
        view.select_block(0x1012).unwrap();
        assert_eq!(
            view.navigation.current.selection,
            Selection::Range {
                start: view.program.location(0x1012),
                length: 1,
            }
        );

        expected_navigation.current = view.navigation.current.clone();
        assert_eq!(view.navigation, expected_navigation);
        assert_eq!(view.navigation.current.viewport.graph_center, [123., 456.]);
        assert_eq!(view.navigation.current.viewport.graph_scale, 1.75);
        let selection = view.navigation.current.selection.clone();
        assert!(view.select_block(0x1001).is_err());
        assert!(view.select_block(0x2000).is_err());
        assert_eq!(view.navigation.current.selection, selection);
        view.select(0x1007).unwrap();
        assert!(matches!(
            view.navigation.current.selection,
            Selection::Object(_)
        ));
    }

    #[test]
    fn range_selection_is_half_open_and_rejects_unmapped_spans() {
        let mut view = ProgramView::new(kirin_core::program::sample()).unwrap();
        view.select_range(0x1000..0x1013).unwrap();
        assert!(view.selection_contains(0x1000));
        assert!(view.selection_contains(0x1012));
        assert!(!view.selection_contains(0x1013));
        let selection = view.navigation.current.selection.clone();
        assert!(view.select_range(0x1070..0x2010).is_err());
        assert!(view.select_range(0x1000..0x1000).is_err());
        assert_eq!(view.navigation.current.selection, selection);
        view.select(0x1040).unwrap();
        assert!(!view.selection_contains(0x1000));
        assert!(view.selection_contains(0x1040));
    }

    #[test]
    fn follows_memory_references_and_rejects_ambiguous_destinations() {
        use kirin_core::program::{MemoryReference, ReferenceKind};
        let mut program = kirin_core::program::sample();
        program.instructions[1].memory_references = vec![
            MemoryReference {
                address: 0x2000,
                kind: ReferenceKind::Read,
                size: 0,
            },
            MemoryReference {
                address: 0x2000,
                kind: ReferenceKind::Write,
                size: 0,
            },
        ]
        .into();

        let mut view = ProgramView::new(program.clone()).unwrap();
        view.select(0x1002).unwrap();
        view.navigation.current.viewport.linear_left = 460.;
        assert_eq!(view.destination(Jump::Target), Ok(0x2000));
        view.navigate(0x2000).unwrap();
        assert_eq!(view.selected_address(), 0x2000);
        assert_eq!(view.navigation.current.viewport.linear_left, 0.);
        assert!(view.navigation.can_go_back());
        assert!(view.navigation.back());
        assert_eq!(view.navigation.current.viewport.linear_left, 460.);
        program.instructions[1]
            .memory_references
            .push(MemoryReference {
                address: 0x1040,
                kind: ReferenceKind::Read,
                size: 0,
            });

        let mut view = ProgramView::new(program).unwrap();
        view.select(0x1002).unwrap();
        assert_eq!(
            view.destination(Jump::Target),
            Err("Multiple destinations; choose a reference")
        );
    }

    #[test]
    fn structural_navigation_handles_function_interiors_data_and_unmapped_targets() {
        let mut program = kirin_core::program::sample();

        // Destination ordering must come from addresses, not engine vector order.
        program.functions.reverse();

        for function in &mut program.functions {
            function.blocks.reverse();
        }

        let mut view = ProgramView::new(program).unwrap();
        view.select(0x1009).unwrap();
        assert_eq!(view.destination(Jump::FunctionStart), Ok(0x1000));
        assert_eq!(view.destination(Jump::NextFunction), Ok(0x1040));
        assert!(view.destination(Jump::PreviousFunction).is_err());
        assert_eq!(view.destination(Jump::Target), Ok(0x1040));
        assert_eq!(view.destination(Jump::NextBlock), Ok(0x1012));
        assert_eq!(view.destination(Jump::PreviousBlock), Ok(0x1000));
        view.navigate(view.destination(Jump::NextFunction).unwrap())
            .unwrap();
        assert_eq!(view.destination(Jump::PreviousFunction), Ok(0x1000));
        assert!(view.destination(Jump::NextFunction).is_err());
        assert!(view.navigation.back());
        assert_eq!(view.selected_address(), 0x1009);
        view.select(0x2000).unwrap();
        assert_eq!(view.destination(Jump::PreviousFunction), Ok(0x1040));
        assert!(view.destination(Jump::FunctionStart).is_err());
        assert!(view.destination(Jump::NextBlock).is_err());
        let mut program = kirin_core::program::sample();
        program
            .instructions
            .iter_mut()
            .find(|i| i.address == 0x1009)
            .unwrap()
            .target = Some(0x1800);

        let mut view = ProgramView::new(program).unwrap();
        view.select(0x1009).unwrap();
        assert_eq!(
            view.destination(Jump::Target),
            Err("Destination is not mapped")
        );
        assert!(!view.navigation.can_go_back());
    }

    #[test]
    fn following_reference_and_data_navigation_preserve_history() {
        let mut view = ProgramView::new(kirin_core::program::sample()).unwrap();
        view.select(0x1009).unwrap();
        view.set_presentation(Presentation::Graph).unwrap();
        let linear_top = view.navigation.current.viewport.linear_top;
        let target = view.destination(Jump::Target).unwrap();
        view.navigate(target).unwrap();
        assert_eq!(view.selected_address(), 0x1040);
        assert_eq!(view.navigation.current.viewport.linear_top, linear_top);
        view.navigate(0x2000).unwrap();
        assert_eq!(view.navigation.current.presentation, Presentation::Linear);
        assert!(view.navigation.back());
        assert_eq!(view.navigation.current.presentation, Presentation::Graph);
        assert_eq!(view.selected_address(), 0x1040);
        assert!(view.navigation.back());
        assert_eq!(view.selected_address(), 0x1009);
    }

    #[test]
    fn missing_control_flow_falls_back_to_linear_without_losing_the_destination() {
        let mut program = kirin_core::program::sample();
        program
            .functions
            .iter_mut()
            .find(|f| f.start == 0x1040)
            .unwrap()
            .blocks
            .clear();
        let mut view = ProgramView::new(program).unwrap();
        view.set_presentation(Presentation::Graph).unwrap();
        view.navigate(0x1040).unwrap();
        assert_eq!(view.selected_address(), 0x1040);
        assert_eq!(view.navigation.current.presentation, Presentation::Linear);
        assert!(view.set_presentation(Presentation::Graph).is_err());
        assert!(view.navigation.back());
        view.select(0x2000).unwrap();
        assert_eq!(view.navigation.current.presentation, Presentation::Linear);
        assert_eq!(view.navigation.current.viewport.linear_top, 0x2000);
    }

    #[test]
    fn keyboard_selection_skips_headings_and_does_not_create_history() {
        let mut view = ProgramView::new(kirin_core::program::sample()).unwrap();
        assert!(view.step(true).is_some());
        assert_eq!(view.selected_address(), 0x1001);
        assert!(view.step(false).is_some());
        assert_eq!(view.selected_address(), 0x1000);
        assert!(!view.navigation.back());
        assert!(view.navigate(0x1800).is_err());
        assert_eq!(view.selected_address(), 0x1000);
    }

    #[test]
    fn removed_mapping_reselects_surviving_memory_and_prunes_history() {
        let baseline = kirin_core::program::sample();
        let mut old = ProgramView::new(baseline.clone()).unwrap();
        old.navigate(0x2000).unwrap();
        old.navigate(0x1040).unwrap();
        let mut layout = crate::memory::layout::Layout::from_program(&baseline);
        layout.blocks.retain(|b| b.start >= 0x2000);
        let mut view = ProgramView::new(layout.apply(&baseline, None).unwrap()).unwrap();
        view.restore_navigation(old.navigation);
        assert_eq!(view.selected_address(), 0x2000);
        assert!(view.navigation.back());
        assert_eq!(view.selected_address(), 0x2000);
        assert!(!view.navigation.back());
    }
}
