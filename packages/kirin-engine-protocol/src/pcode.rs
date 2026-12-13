//! Raw p-code that the engine lifts from instructions.
//!
//! Each lifted instruction consists of [`Op`]s with an [`Opcode`] and [`Varnode`] operands in
//! address spaces indexed by [`crate::Lifted::spaces`].

use serde::{Deserialize, Serialize};

/// Operation that a p-code [`Op`] performs.
///
/// Raw p-code from SLEIGH uses only some of these operations. The others are used only by the
/// decompiler. They are listed so that every opcode the engine defines has a variant.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Opcode {
    Copy,
    Load,
    Store,
    Branch,
    Cbranch,
    Branchind,
    Call,
    Callind,
    Callother,
    Return,
    IntEqual,
    IntNotequal,
    IntSless,
    IntSlessequal,
    IntLess,
    IntLessequal,
    IntZext,
    IntSext,
    IntAdd,
    IntSub,
    IntCarry,
    IntScarry,
    IntSborrow,
    Int2comp,
    IntNegate,
    IntXor,
    IntAnd,
    IntOr,
    IntLeft,
    IntRight,
    IntSright,
    IntMult,
    IntDiv,
    IntSdiv,
    IntRem,
    IntSrem,
    BoolNegate,
    BoolXor,
    BoolAnd,
    BoolOr,
    FloatEqual,
    FloatNotequal,
    FloatLess,
    FloatLessequal,
    FloatNan,
    FloatAdd,
    FloatDiv,
    FloatMult,
    FloatSub,
    FloatNeg,
    FloatAbs,
    FloatSqrt,
    FloatInt2float,
    FloatFloat2float,
    FloatTrunc,
    FloatCeil,
    FloatFloor,
    FloatRound,
    Multiequal,
    Indirect,
    Piece,
    Subpiece,
    Cast,
    Ptradd,
    Ptrsub,
    Segmentop,
    Cpoolref,
    New,
    Insert,
    Extract,
    Popcount,
    Lzcount,
    Spull,
}

// SLEIGH name of each opcode, which the engine also uses.
#[cfg(any(test, feature = "opcode-names"))]
const NAMES: [(Opcode, &str); 73] = [
    (Opcode::Copy, "COPY"),
    (Opcode::Load, "LOAD"),
    (Opcode::Store, "STORE"),
    (Opcode::Branch, "BRANCH"),
    (Opcode::Cbranch, "CBRANCH"),
    (Opcode::Branchind, "BRANCHIND"),
    (Opcode::Call, "CALL"),
    (Opcode::Callind, "CALLIND"),
    (Opcode::Callother, "CALLOTHER"),
    (Opcode::Return, "RETURN"),
    (Opcode::IntEqual, "INT_EQUAL"),
    (Opcode::IntNotequal, "INT_NOTEQUAL"),
    (Opcode::IntSless, "INT_SLESS"),
    (Opcode::IntSlessequal, "INT_SLESSEQUAL"),
    (Opcode::IntLess, "INT_LESS"),
    (Opcode::IntLessequal, "INT_LESSEQUAL"),
    (Opcode::IntZext, "INT_ZEXT"),
    (Opcode::IntSext, "INT_SEXT"),
    (Opcode::IntAdd, "INT_ADD"),
    (Opcode::IntSub, "INT_SUB"),
    (Opcode::IntCarry, "INT_CARRY"),
    (Opcode::IntScarry, "INT_SCARRY"),
    (Opcode::IntSborrow, "INT_SBORROW"),
    (Opcode::Int2comp, "INT_2COMP"),
    (Opcode::IntNegate, "INT_NEGATE"),
    (Opcode::IntXor, "INT_XOR"),
    (Opcode::IntAnd, "INT_AND"),
    (Opcode::IntOr, "INT_OR"),
    (Opcode::IntLeft, "INT_LEFT"),
    (Opcode::IntRight, "INT_RIGHT"),
    (Opcode::IntSright, "INT_SRIGHT"),
    (Opcode::IntMult, "INT_MULT"),
    (Opcode::IntDiv, "INT_DIV"),
    (Opcode::IntSdiv, "INT_SDIV"),
    (Opcode::IntRem, "INT_REM"),
    (Opcode::IntSrem, "INT_SREM"),
    (Opcode::BoolNegate, "BOOL_NEGATE"),
    (Opcode::BoolXor, "BOOL_XOR"),
    (Opcode::BoolAnd, "BOOL_AND"),
    (Opcode::BoolOr, "BOOL_OR"),
    (Opcode::FloatEqual, "FLOAT_EQUAL"),
    (Opcode::FloatNotequal, "FLOAT_NOTEQUAL"),
    (Opcode::FloatLess, "FLOAT_LESS"),
    (Opcode::FloatLessequal, "FLOAT_LESSEQUAL"),
    (Opcode::FloatNan, "FLOAT_NAN"),
    (Opcode::FloatAdd, "FLOAT_ADD"),
    (Opcode::FloatDiv, "FLOAT_DIV"),
    (Opcode::FloatMult, "FLOAT_MULT"),
    (Opcode::FloatSub, "FLOAT_SUB"),
    (Opcode::FloatNeg, "FLOAT_NEG"),
    (Opcode::FloatAbs, "FLOAT_ABS"),
    (Opcode::FloatSqrt, "FLOAT_SQRT"),
    (Opcode::FloatInt2float, "INT2FLOAT"),
    (Opcode::FloatFloat2float, "FLOAT2FLOAT"),
    (Opcode::FloatTrunc, "TRUNC"),
    (Opcode::FloatCeil, "CEIL"),
    (Opcode::FloatFloor, "FLOOR"),
    (Opcode::FloatRound, "ROUND"),
    (Opcode::Multiequal, "MULTIEQUAL"),
    (Opcode::Indirect, "INDIRECT"),
    (Opcode::Piece, "PIECE"),
    (Opcode::Subpiece, "SUBPIECE"),
    (Opcode::Cast, "CAST"),
    (Opcode::Ptradd, "PTRADD"),
    (Opcode::Ptrsub, "PTRSUB"),
    (Opcode::Segmentop, "SEGMENTOP"),
    (Opcode::Cpoolref, "CPOOLREF"),
    (Opcode::New, "NEW"),
    (Opcode::Insert, "INSERT"),
    (Opcode::Extract, "ZPULL"),
    (Opcode::Popcount, "POPCOUNT"),
    (Opcode::Lzcount, "LZCOUNT"),
    (Opcode::Spull, "SPULL"),
];

#[cfg(any(test, feature = "opcode-names"))]
impl Opcode {
    /// Returns the opcode with the SLEIGH name `name`, such as `INT_ADD`.
    ///
    /// # Returns
    ///
    /// Returns `None` if no opcode has that name.
    pub fn from_name(name: &str) -> Option<Opcode> {
        NAMES
            .iter()
            .find(|(_, known)| *known == name)
            .map(|(opcode, _)| *opcode)
    }

    /// Returns the SLEIGH name of the opcode.
    pub fn name(self) -> &'static str {
        NAMES
            .iter()
            .find(|(opcode, _)| *opcode == self)
            .map(|(_, name)| *name)
            .expect("every opcode is named")
    }
}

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_opcodes_correspond_one_to_one() {
        for (opcode, name) in NAMES {
            assert_eq!(Opcode::from_name(name), Some(opcode));
            assert_eq!(opcode.name(), name);
        }
        assert_eq!(Opcode::from_name("BLANK"), None);
    }
}
