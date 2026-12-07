//! Reasons the decompiler has no text to show.

use crate::widgets::icons;
use crate::widgets::panel_state::Tone;
use kirin_app::context::ProgramContext;

/// Why there is nothing to decompile, or why decompiling failed.
#[derive(Clone, PartialEq, Debug)]
pub(crate) enum Status {
    NoFunction,
    /// The selection is in bytes the user marked unclassified.
    ///
    /// Holds the disassemble shortcut when one is bound.
    Unclassified(Option<String>),
    /// The selection is code that belongs to no function.
    ///
    /// Holds the create function shortcut when one is bound.
    OutsideFunction(Option<String>),
    SourceUnavailable,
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

/// Returns why there is nothing to decompile at the selection.
///
/// The `disassemble` and `create` keys named in the text are the commands' current keys.
pub(crate) fn empty_status(
    context: Option<&ProgramContext>,
    unclassified: bool,
    disassemble: Option<String>,
    create: Option<String>,
) -> Status {
    // Bytes the user undefined are not code, even where a function began before; say so rather
    // than "no function". Code disassembled outside every function: only a function is
    // decompiled.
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
