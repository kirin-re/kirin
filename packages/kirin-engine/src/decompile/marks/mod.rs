//! Splits, union facets, and token meanings of a decompile request.
//!
//! The engine applies the splits and union facets of a request to a decompile here. It also records
//! the meaning of each token of the code beyond the token map of the engine.
//!
//! [`Marks`] is installed as the engine observer for a single decompile request:
//!
//! - Before the first pass, it seeds the Symbols of the requested splits and facets.
//! - On each function that decompiled, it records whether each split and facet succeeded.
//! - On each verified token map, it records the split, facet, constant, and call of every token.
//!   The marks are stored by function entry.

mod callsite;
mod constant;
mod facet;
mod split;

use std::cell::RefCell;
use std::collections::BTreeMap;

use kirin_core::decompiler::{CallSite, Constant, Split};
use kirin_core::decompiler::{UnionEdge, UnionField};
use kuna_base::address::Address;
use kuna_console::engine::ConsoleProgram;
use kuna_console::kirin_observer::Observer;
use kuna_decomp::context::OpId;
use kuna_decomp::database::DynamicSymbolSpec;
use kuna_decomp::funcdata::Funcdata;
use kuna_decomp::kirin_splitsymbol;
use kuna_decomp::kuna_srcmap::CodeToken;

/// Observer of one decompile request. It seeds the splits and facets of the request and then
/// records their outcomes and the marks of every token.
pub struct Marks {
    splits: Vec<Split>,
    facets: Vec<UnionField>,
    split_outcomes: RefCell<Vec<bool>>,
    facet_outcomes: RefCell<Vec<bool>>,
    // Keyed by function entry, as a byte offset.
    tokens: RefCell<BTreeMap<u64, Vec<TokenMarks>>>,
}

/// Meaning of one token beyond the token map of the engine.
#[derive(Clone, Debug, Default)]
pub struct TokenMarks {
    /// Split that separates the value of the token, if the token is a variable whose values belong
    /// to several merge groups.
    pub split: Option<Split>,

    /// Edge at which a field can be forced, if the token is a field of a union.
    pub facet: Option<UnionEdge>,

    /// Constant that the token prints, if it prints an integer constant.
    pub constant: Option<Constant>,

    /// Call that the token belongs to, if it is part of a call expression.
    pub call: Option<CallSite>,
}

impl Marks {
    /// Returns the observer that applies `splits` and `facets` to the next decompile.
    pub fn new(splits: Vec<Split>, facets: Vec<UnionField>) -> Self {
        Marks {
            splits,
            facets,
            split_outcomes: RefCell::default(),
            facet_outcomes: RefCell::default(),
            tokens: RefCell::default(),
        }
    }

    /// Returns, for each split, whether its value ended up in a variable of its own.
    ///
    /// A split whose value is not found, or that the merge pass joins to other values
    /// anyway, is `false`. The list is empty until a function has decompiled.
    pub fn split_outcomes(&self) -> Vec<bool> {
        self.split_outcomes.borrow().clone()
    }

    /// Returns, for each facet, whether its field is the one read at its edge.
    ///
    /// The list is empty until a function has decompiled.
    pub fn facet_outcomes(&self) -> Vec<bool> {
        self.facet_outcomes.borrow().clone()
    }

    /// Returns the marks of each token of the function at `entry` (a byte offset) in token order.
    ///
    /// Returns `None` if the function was not decompiled with tokens.
    pub fn tokens(&self, entry: u64) -> Option<Vec<TokenMarks>> {
        self.tokens.borrow().get(&entry).cloned()
    }
}

impl Observer for Marks {
    fn dynamic_symbols(&self, prog: &ConsoleProgram) -> Vec<DynamicSymbolSpec> {
        // A split Symbol is kept across analysis restarts only while its hash is staged. The hashes
        // therefore stay staged for the whole request and are cleared on drop.
        kirin_splitsymbol::stage(self.splits.iter().map(|split| split.hash).collect());
        let mut symbols = split::seeds(prog, &self.splits);
        symbols.extend(facet::seeds(prog, &self.facets));
        symbols
    }

    fn decompiled(&self, prog: &ConsoleProgram, fd: &mut Funcdata) {
        // Each request is for one function, so the splits and facets are checked in that function.
        *self.split_outcomes.borrow_mut() = split::outcomes(prog, fd, &self.splits);
        *self.facet_outcomes.borrow_mut() = facet::outcomes(prog, fd, &self.facets);
    }

    fn tokens(&self, prog: &ConsoleProgram, fd: &mut Funcdata, tokens: &[CodeToken]) {
        let ops = ops_by_time(fd);
        let mut marks = vec![TokenMarks::default(); tokens.len()];
        split::mark(prog, fd, tokens, &mut marks);
        facet::mark(prog, fd, &ops, tokens, &mut marks);
        constant::mark(prog, fd, &ops, tokens, &mut marks);
        callsite::mark(prog, fd, &ops, tokens, &mut marks);
        let entry = fd.get_address().get_offset();
        self.tokens.borrow_mut().insert(entry, marks);
    }
}

impl Drop for Marks {
    fn drop(&mut self) {
        kirin_splitsymbol::stage(Vec::new());
    }
}

// Returns the address in the default code space for `address`, which is given in output units.
fn anchor(prog: &ConsoleProgram, address: u64) -> Option<Address> {
    let space = prog.arch().manage().get_default_code_space().cloned()?;
    let offset = prog.input_code_offset(address).ok()?;
    Some(Address::new(space, offset))
}

// Indexes the alive ops by time. The `opref` of a token is a time.
fn ops_by_time(fd: &Funcdata) -> BTreeMap<u64, OpId> {
    fd.obank()
        .iter_alive()
        .filter_map(|op| Some((u64::from(fd.obank().get(op)?.get_time()), op)))
        .collect()
}
