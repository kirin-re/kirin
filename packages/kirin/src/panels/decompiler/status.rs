//! The decompiler explains why it has no text to show.

use crate::widgets::icons;
use crate::widgets::panel_state::Tone;
use kirin_app::context::ProgramContext;

/// Reason why there is nothing to decompile, or why decompiling failed.
#[derive(Clone, PartialEq, Debug)]
pub(crate) enum Status {
    /// The selection is not on a disassembled instruction.
    NoFunction,
    /// The selection is in bytes that the user marked unclassified.
    ///
    /// The field is the disassemble shortcut, or `None` if none is bound.
    Unclassified(Option<String>),
    /// The selection is on code that belongs to no function.
    ///
    /// The field is the create function shortcut, or `None` if none is bound.
    OutsideFunction(Option<String>),
    /// The program view that the function comes from is no longer available.
    SourceUnavailable,
    /// Decompiling failed with this error message.
    Failed(String),
}

impl Status {
    pub fn title(&self) -> &'static str {
        match self {
            Self::NoFunction => "No function selected",
            Self::Unclassified(_) => "Marked unclassified",
            Self::OutsideFunction(_) => "Not in a function",
            Self::SourceUnavailable => "Source binary unavailable",
            Self::Failed(_) => "Decompilation failed",
        }
    }

    pub fn detail(&self) -> Option<String> {
        let key = |shortcut: &Option<String>| {
            shortcut
                .as_ref()
                .map_or_else(String::new, |key| format!(" ({key})"))
        };
        match self {
            Self::NoFunction => Some("Select an address inside a function to decompile it.".into()),
            Self::Unclassified(shortcut) => Some(format!(
                "These bytes are marked unclassified, so they are not decompiled. Disassemble them{} to treat them as code again.",
                key(shortcut)
            )),
            Self::OutsideFunction(shortcut) => Some(format!(
                "This code belongs to no function. Create a function where it starts{} to decompile it.",
                key(shortcut)
            )),
            Self::SourceUnavailable => {
                Some("Import the binary again to decompile this function.".into())
            }
            Self::Failed(error) => Some(error.clone()),
        }
    }

    pub fn icon(&self) -> &'static str {
        match self {
            Self::NoFunction | Self::Unclassified(_) | Self::OutsideFunction(_) => icons::FILE_TEXT,
            Self::SourceUnavailable => icons::FILE,
            Self::Failed(_) => icons::TRIANGLE_ALERT,
        }
    }

    pub fn tone(&self) -> Tone {
        match self {
            Self::NoFunction | Self::Unclassified(_) | Self::OutsideFunction(_) => Tone::Neutral,
            Self::SourceUnavailable | Self::Failed(_) => Tone::Warning,
        }
    }
}

/// Returns the reason why there is nothing to decompile at the selection.
///
/// The `disassemble` and `create` arguments are the current shortcuts of those commands, which the
/// text mentions.
pub(crate) fn empty_status(
    context: Option<&ProgramContext>,
    unclassified: bool,
    disassemble: Option<String>,
    create: Option<String>,
) -> Status {
    // Bytes that the user marked unclassified are not code, even inside a function, so they get
    // their own message. Code outside every function gets another message, because only a function
    // is decompiled.
    let code = context.is_some_and(|c| {
        let program = &c.program;
        let address = c.address();
        let next = program
            .instructions
            .partition_point(|i| i.address <= address);
        program.instructions[..next]
            .last()
            .is_some_and(|i| address < i.address.saturating_add(i.bytes.len() as u64))
    });
    if unclassified {
        Status::Unclassified(disassemble)
    } else if code {
        Status::OutsideFunction(create)
    } else {
        Status::NoFunction
    }
}
