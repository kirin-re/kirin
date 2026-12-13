//! Command declarations and invocation context.

use serde::{Deserialize, Serialize};
use std::ops::Range;

/// Condition that must hold for a command to run.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AppliesTo {
    /// Runs even when no program is open.
    Always,
    /// Any open program.
    Program,
    /// An address inside a function.
    Function,
    /// A selected byte range.
    Selection,
}

/// Action that an extension offers to the user.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Command {
    /// Identifier that is unique within the extension.
    pub id: String,
    /// Text of the menu item.
    pub label: String,
    /// One-line summary that the command palette shows.
    pub description: String,
    /// What the command needs to run.
    pub applies_to: AppliesTo,
}

/// Kind of token right-clicked in the decompiler.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DecompilerTokenKind {
    Function,
    Global,
    Local,
    Parameter,
    Field,
    TypeName,
    Other,
}

/// Token right-clicked in the decompiler.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DecompilerToken {
    /// Enclosing function entry address.
    pub function: u64,
    /// Referenced address, if the token points to a function, global, or instruction.
    pub address: Option<u64>,
    /// Identifier text of the token.
    pub text: String,
    pub kind: DecompilerTokenKind,
}

/// What a command acts on.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Subject {
    /// No open program (only for commands with `AppliesTo::Always`).
    None,
    /// Cursor address or right-clicked address.
    Address(u64),
    /// Selected byte ranges in ascending address order, starting at the cursor.
    Selection(Vec<Range<u64>>),
    /// Token right-clicked in the decompiler.
    DecompilerToken(DecompilerToken),
}

/// Place from which the user ran a command.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum InvocationSource {
    Palette,
    Shortcut,
    MainMenu,
    ContextMenu,
}

/// Context passed when the user runs a command.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Invocation {
    /// What the command acts on.
    pub subject: Subject,
    /// Place from which the user ran the command.
    pub source: InvocationSource,
}
