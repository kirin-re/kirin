//! Reasons why the decompiler has no text to show.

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
    pub fn title(&self) -> String {
        match self {
            Self::NoFunction => tr!("decompiler-no-function-selected"),
            Self::Unclassified(_) => tr!("decompiler-marked-unclassified"),
            Self::OutsideFunction(_) => tr!("decompiler-not-in-function"),
            Self::SourceUnavailable => tr!("decompiler-binary-unavailable"),
            Self::Failed(_) => tr!("decompiler-failed"),
        }
    }

    pub fn detail(&self) -> String {
        match self {
            Self::NoFunction => tr!("decompiler-no-function-selected-detail"),
            Self::Unclassified(None) => tr!("decompiler-marked-unclassified-detail"),
            Self::Unclassified(Some(key)) => {
                tr!(
                    "decompiler-marked-unclassified-detail-key",
                    key = key.as_str()
                )
            }
            Self::OutsideFunction(None) => tr!("decompiler-not-in-function-detail"),
            Self::OutsideFunction(Some(key)) => {
                tr!("decompiler-not-in-function-detail-key", key = key.as_str())
            }
            Self::SourceUnavailable => tr!("decompiler-binary-unavailable-detail"),
            Self::Failed(error) => error.clone(),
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
