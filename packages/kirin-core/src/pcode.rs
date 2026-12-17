//! Raw p-code operations lifted from machine instructions.

use serde::{Deserialize, Serialize};

/// Operation that a p-code [`PcodeOp`] performs.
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

impl Opcode {
    /// Returns the opcode with the SLEIGH name `name`, such as `INT_ADD`.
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

/// Kind of address space that raw p-code distinguishes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Space {
    Const,
    /// Temporaries of a single instruction.
    Unique,
    Register,
    /// The `ram` space, where code and data have their addresses.
    Ram,
    /// Any other space (e.g. the separate code or I/O space of some processors).
    Other,
}

impl Space {
    /// Returns the kind of the space named `name`.
    pub fn named(name: &str) -> Self {
        match name {
            "const" => Self::Const,
            "unique" => Self::Unique,
            "register" => Self::Register,
            "ram" => Self::Ram,
            _ => Self::Other,
        }
    }
}

/// Input or output of a raw p-code operation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Varnode {
    pub space: Space,
    pub offset: u64,
    pub size: u32,
}

/// Single raw p-code operation of a decoded instruction.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PcodeOp {
    pub opcode: Opcode,
    pub output: Option<Varnode>,
    pub inputs: Box<[Varnode]>,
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
