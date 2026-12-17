//! Raw p-code that the engine lifts from instructions.
//!
//! Each lifted instruction consists of [`Op`]s with an [`Opcode`] and [`Varnode`] operands in
//! address spaces indexed by [`crate::Lifted::spaces`].

pub use kirin_core::pcode::Opcode;
use serde::{Deserialize, Serialize};

/// P-code operation of a lifted instruction.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Op {
    /// Kind of operation, such as `INT_ADD`.
    pub opcode: Opcode,
    /// Location that the operation writes, or `None` if it writes nothing.
    pub output: Option<Varnode>,

    /// Number of inputs for this operation in [`crate::Lifted::inputs`].
    ///
    /// Each operation's inputs immediately follow the previous operation's.
    pub inputs: u16,
}

/// Location in an address space: a register, memory, a temporary, or a constant.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Varnode {
    /// Index of the address space in [`crate::Lifted::spaces`].
    pub space: u16,
    /// Offset of the location in its address space.
    pub offset: u64,
    /// Size of the location in bytes.
    pub size: u32,
}
