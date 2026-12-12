//! Text of the problems that `kirin_core` finds in types and data type spellings.

use kirin_core::{
    data::TypeSpellingError,
    types::{ProblemKind, SizeError},
};

/// Returns the description of a problem with a type definition for the user.
pub fn problem_text(kind: &ProblemKind) -> String {
    match kind {
        ProblemKind::InvalidTypeName => tr!("type-problem-invalid-type-name"),
        ProblemKind::DuplicateTypeName { name } => {
            tr!("type-problem-duplicate-type-name", name = name.as_str())
        }
        ProblemKind::MissingType(id) => tr!("type-size-missing-type", id = id.0),
        ProblemKind::ZeroSize => tr!("type-problem-zero-size"),
        ProblemKind::InvalidFieldName { name } => {
            tr!("type-problem-invalid-field-name", name = name.as_str())
        }
        ProblemKind::DuplicateField { name } => {
            tr!("type-problem-duplicate-field", name = name.as_str())
        }
        ProblemKind::ContainsItself { name } => {
            tr!("type-problem-contains-itself", name = name.as_str())
        }
        ProblemKind::FieldSize(error) => size_error_text(error),
        ProblemKind::UnionOffset => tr!("type-problem-union-offset"),
        ProblemKind::BitFieldType => tr!("type-problem-bit-field-type"),
        ProblemKind::BitsOutOfRange { start, end, bytes } => tr!(
            "type-problem-bits-out-of-range",
            start = *start,
            end = *end,
            bytes = *bytes,
        ),
        ProblemKind::PastEnd { name, end, size } => tr!(
            "type-problem-past-end",
            name = name.as_str(),
            end = format!("{end:#x}"),
            size = format!("{size:#x}"),
        ),
        ProblemKind::Overlap {
            name,
            other,
            offset,
        } => tr!(
            "type-problem-overlap",
            name = name.as_str(),
            other = other.as_str(),
            offset = format!("{offset:#x}"),
        ),
        ProblemKind::EnumSize => tr!("type-problem-enum-size"),
        ProblemKind::InvalidName { name } => tr!("type-problem-invalid-name", name = name.as_str()),
        ProblemKind::DuplicateMember { name } => {
            tr!("type-problem-duplicate-member", name = name.as_str())
        }
        ProblemKind::AliasOfItself { name } => {
            tr!("type-problem-alias-of-itself", name = name.as_str())
        }
    }
}

/// Returns the reason that a type has no size, for the user.
pub fn size_error_text(error: &SizeError) -> String {
    match error {
        SizeError::Recursive => tr!("type-size-recursive"),
        SizeError::Void => tr!("type-size-void"),
        SizeError::Function => tr!("type-size-function"),
        SizeError::NamedFunction { name } => {
            tr!("type-size-named-function", name = name.as_str())
        }
        SizeError::MissingType(id) => tr!("type-size-missing-type", id = id.0),
        SizeError::Unknown { name } => tr!("type-size-unknown", name = name.as_str()),
        SizeError::TooLarge => tr!("type-size-too-large"),
    }
}

/// Returns the reason that text is not a data type, for the user.
pub fn spelling_error_text(error: &TypeSpellingError) -> String {
    match error {
        TypeSpellingError::Unknown {
            name,
            user_types: false,
        } => tr!("data-type-unknown", name = name.as_str()),
        TypeSpellingError::Unknown {
            name,
            user_types: true,
        } => tr!("data-type-unknown-or-user-type", name = name.as_str()),
        TypeSpellingError::ArrayLength => tr!("data-type-array-length"),
        TypeSpellingError::InvalidIdentity => tr!("data-type-invalid-identity"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kirin_core::types::TypeId;

    #[test]
    fn problems_read_as_sentences_with_their_values() {
        assert_eq!(
            problem_text(&ProblemKind::BitsOutOfRange {
                start: 4,
                end: 12,
                bytes: 1
            }),
            "Bits 4..12 do not fit in 1 byte"
        );
        assert_eq!(
            problem_text(&ProblemKind::PastEnd {
                name: "tail".into(),
                end: 0x24,
                size: 0x20
            }),
            "tail ends at 0x24, past the end of the type at 0x20"
        );
        assert_eq!(
            size_error_text(&SizeError::MissingType(TypeId(7))),
            "Type #7 no longer exists"
        );
    }
}
