//! Decompiler text and sparse engine-supplied mappings. Offsets are UTF-8 bytes.
pub mod identifiers;
use crate::Location;
use serde::{Deserialize, Serialize};
use std::ops::Range;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Pseudocode {
    pub function: Location,
    pub revision: u64,
    pub name: String,
    pub code: String,
    #[serde(default = "default_language")]
    pub language: String,
    pub mappings: Vec<LineMapping>,
    /// Engine-reported, possibly discontiguous body; excludes intervening code.
    #[serde(default)]
    pub body: Vec<Range<u64>>,
    #[serde(default)]
    pub variables: Vec<Variable>,
    #[serde(default)]
    pub comments: Vec<CommentSpan>,
    pub warnings: Vec<String>,
    /// Composite, enum and alias types the function's C names, including
    /// recovered `struct_N` records.
    #[serde(default)]
    pub types: Vec<EngineType>,
    /// Requested type knowledge the engine did not apply.
    #[serde(default)]
    pub rejected: Vec<Rejection>,
    #[serde(skip)]
    pub identifiers: identifiers::Identifiers,
}

/// Exact displayed body of a project comment, excluding comment delimiters.
/// The address comes from the applied annotation, never from text matching.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommentSpan {
    pub address: u64,
    pub range: Range<usize>,
    #[serde(default)]
    pub kind: CommentKind,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum CommentKind {
    #[default]
    Statement,
    Function,
    Local {
        selector: String,
    },
}

/// Engine-reported variable evidence, scoped to one function/result. A printed
/// name is a selector for this result, not a durable identity across reanalysis.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Variable {
    pub name: String,
    pub kind: String,
    pub arg_index: Option<u64>,
    pub stack_offset: Option<i64>,
    pub size: u64,
    pub line_numbers: Vec<usize>,
    pub addresses: Vec<u64>,
    /// The engine's type for the variable, such as `struct_2 *`.
    #[serde(default, rename = "type", skip_serializing_if = "Option::is_none")]
    pub ty: Option<String>,
}

/// Requested user knowledge for a single explicitly selected function.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Annotation {
    RenameLocal {
        selector: String,
        name: String,
    },
    Comment {
        address: u64,
        text: String,
    },
    /// A type declaration (`typedef struct X {…};`) the others may use.
    Declare {
        text: String,
    },
    /// A local's type, by the name the output prints it with.
    Retype {
        selector: String,
        declaration: String,
    },
    /// The decompiled function's signature.
    Prototype {
        declaration: String,
    },
    /// A global's type, as `T name` with the global's name.
    GlobalType {
        address: u64,
        declaration: String,
    },
}
impl Annotation {
    /// Type knowledge the engine may decline without making the result wrong:
    /// it is reported, and the function decompiles without it.
    pub fn soft(&self) -> bool {
        !matches!(self, Self::RenameLocal { .. } | Self::Comment { .. })
    }
}

/// A type the engine used or recovered for a function, as C.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EngineType {
    pub name: String,
    pub definition: String,
    pub size: u64,
}

/// Type knowledge the engine declined, with its reason.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rejection {
    pub directive: String,
    pub detail: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LineMapping {
    /// One-based source line, as reported by the engine.
    pub line: usize,
    /// Several instructions can contribute to one line. These are not token mappings.
    pub addresses: Vec<u64>,
}

fn default_language() -> String {
    "c".into()
}

/// The language the decompiler prints a function in. The engine follows
/// the binary when none is chosen: Rust for an image with Rust in it, C
/// otherwise (C++ prints as C).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum OutputLanguage {
    C,
    Rust,
    Go,
}
impl OutputLanguage {
    pub const ALL: [Self; 3] = [Self::C, Self::Rust, Self::Go];
    /// The engine's name, also stored in projects and reported in results.
    pub fn id(self) -> &'static str {
        match self {
            Self::C => "c",
            Self::Rust => "rust",
            Self::Go => "go",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::C => "C",
            Self::Rust => "Rust",
            Self::Go => "Go",
        }
    }
    pub fn parse(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|language| language.id() == id)
    }
}

impl Pseudocode {
    pub fn contains_address(&self, address: u64) -> bool {
        if self.body.is_empty() {
            self.mappings
                .iter()
                .any(|mapping| mapping.addresses.contains(&address))
        } else {
            self.body.iter().any(|range| range.contains(&address))
        }
    }
    pub fn line_range(&self, line: usize) -> Option<Range<usize>> {
        let mut start = 0;
        for (index, text) in self.code.split_inclusive('\n').enumerate() {
            let end = start + text.trim_end_matches(['\n', '\r']).len();
            if index + 1 == line {
                return Some(start..end);
            }
            start += text.len();
        }
        None
    }

    pub fn mapped_ranges(&self, address: u64) -> Vec<Range<usize>> {
        let mut ranges: Vec<_> = self
            .mappings
            .iter()
            .filter(|m| m.addresses.contains(&address))
            .filter_map(|m| self.line_range(m.line))
            .collect();
        ranges.extend(
            self.comments
                .iter()
                .filter(|c| c.address == address)
                .map(|c| c.range.clone()),
        );
        ranges.sort_by_key(|range| range.start);
        ranges.dedup();
        ranges
    }

    /// Highlight only lines with engine mappings inside the selected address span.
    pub fn ranges_for_selection(&self, selection: &crate::Selection) -> Vec<Range<usize>> {
        let location = selection.location();
        if location.image != self.function.image
            || location.address_space != self.function.address_space
        {
            return Vec::new();
        }
        let mut ranges: Vec<_> = self
            .mappings
            .iter()
            .filter(|mapping| {
                mapping
                    .addresses
                    .iter()
                    .any(|address| selection.contains(*address))
            })
            .filter_map(|mapping| self.line_range(mapping.line))
            .collect();
        ranges.extend(
            self.comments
                .iter()
                .filter(|comment| selection.contains(comment.address))
                .map(|comment| comment.range.clone()),
        );
        ranges.sort_by_key(|range| range.start);
        ranges.dedup();
        ranges
    }

    /// Returns all mapped instructions for a text selection, without inventing an exact match.
    pub fn addresses_for_selection(&self, selection: Range<usize>) -> Vec<u64> {
        let mut addresses = Vec::new();
        for comment in &self.comments {
            let overlaps = if selection.is_empty() {
                comment.range.start <= selection.start && selection.start <= comment.range.end
            } else {
                comment.range.start < selection.end && selection.start < comment.range.end
            };
            if overlaps {
                addresses.push(comment.address);
            }
        }
        for mapping in &self.mappings {
            let Some(line) = self.line_range(mapping.line) else {
                continue;
            };
            let overlaps = if selection.is_empty() {
                line.start <= selection.start && selection.start <= line.end
            } else {
                line.start < selection.end && selection.start < line.end
            };
            if overlaps {
                addresses.extend(&mapping.addresses);
            }
        }
        addresses.sort_unstable();
        addresses.dedup();
        addresses
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sparse_many_to_many_mappings_use_byte_offsets() {
        let code = Pseudocode {
            rejected: Vec::new(),
            types: Vec::new(),
            body: Vec::new(),
            identifiers: Default::default(),
            function: Location {
                image: "test".into(),
                address_space: "ram".into(),
                virtual_address: 10,
            },
            revision: 1,
            name: "example".into(),
            language: "c".into(),
            code: "// λ\nreturn x;\n}\n".into(),
            warnings: vec![],
            comments: vec![],
            variables: vec![],
            mappings: vec![
                LineMapping {
                    line: 2,
                    addresses: vec![10, 12],
                },
                LineMapping {
                    line: 3,
                    addresses: vec![12],
                },
            ],
        };
        assert_eq!(code.mapped_ranges(12), vec![6..15, 16..17]);
        assert!(code.addresses_for_selection(0..5).is_empty());
        assert_eq!(code.addresses_for_selection(7..7), vec![10, 12]);
        assert_eq!(code.addresses_for_selection(7..17), vec![10, 12]);
        assert!(code.mapped_ranges(11).is_empty());
        let start = Location {
            virtual_address: 10,
            ..code.function.clone()
        };
        assert_eq!(
            code.ranges_for_selection(&crate::Selection::Range {
                start: start.clone(),
                length: 3
            }),
            vec![6..15, 16..17]
        );
        assert_eq!(
            code.ranges_for_selection(&crate::Selection::Range {
                start: start.clone(),
                length: 2
            }),
            vec![6..15]
        );
        assert!(
            code.ranges_for_selection(&crate::Selection::Range {
                start: start.clone(),
                length: 0
            })
            .is_empty()
        );
        let foreign = Location {
            image: "other".into(),
            ..start
        };
        assert!(
            code.ranges_for_selection(&crate::Selection::Range {
                start: foreign,
                length: 3
            })
            .is_empty()
        );
    }
}
