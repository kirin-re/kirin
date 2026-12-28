//! Decompile requests to the engine.
//!
//! Each request contains the function entry, user annotations, and output language. Each
//! reply is converted to a [`DecompilerOutput`]. The output contains the decompiled text, its line
//! and token maps, and a rejection for each annotation that the engine declined.

use crate::{Cancellation, Engine, Error, Result};
use kirin_core::{
    Location,
    decompiler::{Annotation, Declined, DecompilerOutput, Display, OutputLanguage, Rejection},
    note::Refusal,
    program::Program,
};
use kirin_engine_protocol::{Decompile, DirectiveOutcome, EngineTypes, Purpose};
use std::{path::Path, time::Duration};

//
// MARK: Annotations
//

fn directive(annotation: &Annotation) -> Result<String> {
    fn identifier(value: &str) -> bool {
        let mut chars = value.chars();
        chars
            .next()
            .is_some_and(|c| c == '_' || c.is_ascii_alphabetic())
            && chars.all(|c| c == '_' || c.is_ascii_alphanumeric())
    }

    match annotation {
        Annotation::RenameLocal { selector, name } => {
            if !identifier(selector) || !identifier(name) || name.len() > 128 {
                return Err(Error::Refused(Refusal::InvalidLocalName));
            }
            Ok(format!("name {selector} {name}"))
        }
        Annotation::Comment { address, text } => {
            if text.trim().is_empty() || text.len() > 65536 || text.contains('\0') {
                return Err(Error::Refused(Refusal::InvalidComment));
            }
            // The engine prints the text inside `/* ... */`, so the text may not contain either
            // delimiter.
            Ok(format!(
                "comment 0x{address:x} {}",
                text.replace("*/", "* /").replace("/*", "/ *")
            ))
        }
        Annotation::Retype {
            selector,
            declaration: text,
            ..
        } => {
            if !identifier(selector) {
                return Err(Error::Refused(Refusal::InvalidLocalName));
            }
            declaration(text)?;
            Ok(format!("type {selector} {text}"))
        }
        Annotation::Prototype { declaration: text } => {
            declaration(text)?;
            Ok(format!("prototype {{function}} {text}"))
        }
        Annotation::PrototypeAt {
            address,
            declaration: text,
        } => {
            declaration(text)?;
            Ok(format!("prototype 0x{address:x} {text}"))
        }
        Annotation::GlobalType {
            address,
            declaration: text,
        } => {
            declaration(text)?;
            Ok(format!("data 0x{address:x} {text}"))
        }
        Annotation::GlobalName { address, name } => {
            if !identifier(name) {
                return Err(Error::Refused(Refusal::InvalidLocalName));
            }
            Ok(format!("data-name 0x{address:x} {name}"))
        }
        Annotation::DisplayAs { constant, display } => {
            let word = match display {
                Display::Hex => "hex".into(),
                Display::Decimal => "dec".into(),
                Display::Octal => "oct".into(),
                Display::Binary => "bin".into(),
                // Prints characters as ASCII character literals in the output language.
                // Examples are `'A'` and `b'A'`.
                Display::Character => "char:ascii".into(),
                Display::Names(names) => format!("equate:{names}"),
            };
            Ok(format!(
                "format 0x{:x} {word} 0x{:x}",
                constant.address, constant.value
            ))
        }
        Annotation::CallSignature {
            address,
            declaration: text,
        } => {
            declaration(text)?;
            Ok(format!("callproto 0x{address:x} {text}"))
        }
        Annotation::Split(_) | Annotation::UnionField(_) => Err(Error::Protocol(
            "Splits and union fields are not directives".into(),
        )),
    }
}

// Returns the name that a refused type declaration declares.
//
// A bare name such as `Node` is returned as it is. In `typedef enum Color …` the name is `Color`,
// and in `typedef int count_t;` it is `count_t`.
fn declared_name(text: &str) -> &str {
    let words: Vec<&str> = text
        .split(|c: char| !(c == '_' || c.is_alphanumeric()))
        .filter(|w| !w.is_empty())
        .collect();
    if words.len() <= 1 {
        return text;
    }
    let head = text.split(['{', ':', ';']).next().unwrap_or(text);
    let mut head_words = head
        .split(|c: char| !(c == '_' || c.is_alphanumeric()))
        .filter(|w| !w.is_empty());

    while let Some(word) = head_words.next() {
        if matches!(word, "struct" | "union" | "enum")
            && let Some(name) = head_words.next()
        {
            return name;
        }
    }

    words.last().copied().unwrap_or(text)
}

// Checks that a declaration is one line of C without control characters.
fn declaration(text: &str) -> Result<()> {
    if text.trim().is_empty() || text.len() > 65536 || text.chars().any(char::is_control) {
        return Err(Error::Refused(Refusal::InvalidDeclaration));
    }
    Ok(())
}

// Checks that the engine answered every requested directive and applied each hard annotation.
//
// Each entry of `requested` pairs an annotation with the directive that Kirin sent for it. If the
// engine declined a soft annotation, the annotation is reported as a rejection. The request still
// succeeds.
fn check_assertions(
    requested: &[(&Annotation, String)],
    reported: &[DirectiveOutcome],
) -> Result<Vec<Rejection>> {
    let mut rejected = Vec::new();
    if requested.len() != reported.len() {
        return Err(Error::Protocol(
            "Decompiler omitted annotation results".into(),
        ));
    }
    let mut remaining: Vec<_> = reported.iter().collect();

    for (annotation, directive) in requested {
        let Some(index) = remaining
            .iter()
            .position(|result| &result.directive == directive)
        else {
            return Err(Error::Protocol(
                "Decompiler returned an unrelated annotation result".into(),
            ));
        };
        let result = remaining.remove(index);

        if result.fatal || result.status != "applied" {
            let detail = result
                .detail
                .clone()
                .unwrap_or_else(|| result.status.clone());
            if annotation.soft() {
                rejected.push(Rejection {
                    subject: Declined::Annotation((*annotation).clone()),
                    detail,
                });
                continue;
            }
            return Err(Error::Refused(Refusal::AnnotationRejected {
                reason: detail,
            }));
        }
    }

    Ok(rejected)
}

//
// MARK: Decompilation
//
impl Engine {
    /// Decompiles the function at `address` without annotations.
    pub fn decompile(
        &self,
        input: &Path,
        program: &Program,
        address: u64,
        cancel: &Cancellation,
    ) -> Result<DecompilerOutput> {
        self.decompile_with_annotations(input, program, address, &[], cancel)
    }

    /// Decompiles the function at `address` with `annotations`.
    pub fn decompile_with_annotations(
        &self,
        input: &Path,
        program: &Program,
        address: u64,
        annotations: &[Annotation],
        cancel: &Cancellation,
    ) -> Result<DecompilerOutput> {
        self.decompile_in(
            input,
            program,
            address,
            &EngineTypes::default(),
            annotations,
            None,
            cancel,
        )
    }

    /// Returns the server key for decompiling `program` functions in ISA mode `isa` with `types`.
    ///
    /// Other requests about the program, such as signature matching, share the same key so that
    /// the program is loaded once.
    pub(crate) fn server_key(
        &self,
        input: &Path,
        program: &Program,
        isa: Option<&str>,
        types: &EngineTypes,
        cancel: &Cancellation,
    ) -> Result<crate::engine::server::Key> {
        let mut engine = crate::engine::input::for_program(input, program, cancel)?;
        // Turns on struct definitions. The engine prints them as records only, which is the form
        // Kirin shows.
        engine.options.push(("structdefs".into(), "on".into()));

        // Kirin supplies its own debug info as Kirin types, so the engine's DWARF
        // reader is turned off. Decompile servers install Kirin's types before the load-time passes
        // so that debug info can adopt them. The reader is also off when DWARF is off in the
        // analysis options.
        if program.debug.from_kirin() || program.analysis.as_ref().is_some_and(|o| !o.dwarf) {
            engine.options.push(("dwarf".into(), "off".into()));
        }
        engine.isa = isa.map(str::to_owned);

        // The engine declares each register in the SVD file as a volatile global. A `data`
        // directive at the same address overrides that declaration.
        let svd = program
            .analysis
            .as_ref()
            .and_then(|o| o.svd.as_deref())
            .map(|svd| crate::peripherals::svd_path(svd, cancel))
            .transpose()?;
        Ok(crate::engine::server::Key {
            image: program.id.clone(),
            executable: self.executable.clone(),
            input: engine,
            purpose: Purpose::Decompile {
                types: types.clone(),
                directives: Vec::new(),
                svd,
            },
        })
    }

    /// Decompiles the function at `address` in `language`.
    ///
    /// With `None`, the engine picks the output language for the image.
    #[allow(clippy::too_many_arguments)]
    pub fn decompile_in(
        &self,
        input: &Path,
        program: &Program,
        address: u64,
        types: &EngineTypes,
        annotations: &[Annotation],
        language: Option<OutputLanguage>,
        cancel: &Cancellation,
    ) -> Result<DecompilerOutput> {
        if !program.analysis_exclusions.is_empty() {
            return Err(Error::Refused(Refusal::DecompileWithChangedMapping));
        }
        if !program.functions.iter().any(|f| f.start == address) {
            return Err(Error::Refused(Refusal::NotAFunction));
        }
        let verify =
            || -> Result<()> { crate::source::verify(input, program.source_identity(), cancel) };
        verify()?;
        let target = format!("0x{address:x}");

        // Prototypes, global types, and global names apply to the whole program, so they go in
        // `Decompile::program`. The engine applies that field to this request only. The other
        // annotations go in `Decompile::function`.
        let program_scoped = |a: &Annotation| {
            matches!(
                a,
                Annotation::Prototype { .. }
                    | Annotation::PrototypeAt { .. }
                    | Annotation::GlobalType { .. }
                    | Annotation::GlobalName { .. }
            )
        };

        // Splits are not directives, so they go in `Decompile::splits`.
        let splits: Vec<kirin_core::decompiler::Split> = annotations
            .iter()
            .filter_map(|a| match a {
                Annotation::Split(split) => Some(*split),
                _ => None,
            })
            .collect();

        // Union fields are not directives either, so they go in `Decompile::facets`.
        let facets: Vec<kirin_core::decompiler::UnionField> = annotations
            .iter()
            .filter_map(|a| match a {
                Annotation::UnionField(field) => Some(field.clone()),
                _ => None,
            })
            .collect();
        let directed =
            |a: &&Annotation| !matches!(a, Annotation::Split(_) | Annotation::UnionField(_));
        let mut ordered: Vec<&Annotation> = annotations
            .iter()
            .filter(directed)
            .filter(|a| program_scoped(a))
            .collect();
        let split = ordered.len();
        ordered.extend(
            annotations
                .iter()
                .filter(directed)
                .filter(|a| !program_scoped(a)),
        );
        let directives = ordered
            .iter()
            .map(|annotation| directive(annotation).map(|text| text.replace("{function}", &target)))
            .collect::<Result<Vec<_>>>()?;

        for text in &types.declarations {
            declaration(text)?;
        }
        let key = self.server_key(
            input,
            program,
            crate::decode::isa::at(program, address).as_deref(),
            types,
            cancel,
        )?;
        let request = Decompile {
            address,
            program: directives[..split].to_vec(),
            function: directives[split..].to_vec(),
            language: language.map(|l| format!("{}-language", l.id())),
            splits: splits.clone(),
            facets: facets.clone(),
        };
        let (decompiled, refused) =
            crate::engine::server::decompile(&key, request, cancel, Duration::from_secs(120))?;
        verify()?;

        let requested: Vec<(&Annotation, String)> = ordered
            .iter()
            .copied()
            .zip(directives.iter().cloned())
            .collect();
        let mut rejected = check_assertions(&requested, &decompiled.directives)?;

        // A split is rejected when its value is gone or the engine merged it back anyway.
        rejected.extend(
            splits
                .iter()
                .zip(&decompiled.splits)
                .filter(|(_, applied)| !**applied)
                .map(|(split, _)| Rejection {
                    subject: Declined::Annotation(Annotation::Split(*split)),
                    detail: "the variable could not be split there".into(),
                }),
        );

        // A union field is rejected when its edge is gone or the engine read the union otherwise.
        rejected.extend(
            facets
                .iter()
                .zip(&decompiled.facets)
                .filter(|(_, applied)| !**applied)
                .map(|(field, _)| Rejection {
                    subject: Declined::Annotation(Annotation::UnionField(field.clone())),
                    detail: "the union field could not be forced there".into(),
                }),
        );

        // A missing local is expected for an advisory retype, so its rejection is dropped.
        rejected.retain(|r| {
            !(matches!(
                r.subject,
                Declined::Annotation(Annotation::Retype { advisory: true, .. })
            ) && r.detail.starts_with("nothing is declared as"))
        });

        let mut function = decompiled.function.map_err(Error::Engine)?;

        if function.ranges.iter().any(|&(start, end)| start >= end)
            || (!function.ranges.is_empty()
                && !function
                    .ranges
                    .iter()
                    .any(|&(start, end)| start <= address && address < end))
        {
            return Err(Error::Protocol(
                "Decompiler returned an invalid function body".into(),
            ));
        }
        let code = std::mem::take(&mut function.code);

        // The engine refuses some types when it loads the program. A refused type is reported
        // only when this function mentions it.
        let mentions = |name: &str| {
            let word = |text: &str| {
                text.match_indices(name).any(|(at, _)| {
                    let before = text[..at].chars().next_back();
                    let after = text[at + name.len()..].chars().next();
                    let part = |c: Option<char>| c.is_some_and(|c| c == '_' || c.is_alphanumeric());
                    !part(before) && !part(after)
                })
            };
            word(&code) || directives.iter().any(|d| word(d))
        };
        rejected.extend(
            refused
                .iter()
                .map(|(text, detail)| (declared_name(text), detail))
                .filter(|(name, _)| mentions(name))
                .map(|(name, detail)| Rejection {
                    subject: Declined::Type(name.to_owned()),
                    detail: detail.clone(),
                }),
        );
        let result = DecompilerOutput {
            tokens: function.tokens,
            body: function
                .ranges
                .into_iter()
                .map(|(start, end)| start..end)
                .collect(),
            identifiers: Default::default(),
            comments: function.comments,
            function: Location {
                program: program.id.clone(),
                address_space: program.address_space.clone(),
                virtual_address: address,
            },
            revision: program.revision,
            variables: function.variables,
            types: function.types,
            rejected,
            name: function.name,
            language: decompiled
                .language
                .strip_suffix("-language")
                .unwrap_or(&decompiled.language)
                .to_owned(),
            code,
            mappings: function.line_mappings,
            warnings: function.warnings,
        };

        if result.mappings.iter().any(|m| {
            result.line_range(m.line).is_none()
                || m.addresses
                    .iter()
                    .any(|a| !program.regions.iter().any(|r| r.contains(*a)))
        }) {
            return Err(Error::Protocol(
                "Decompiler returned an invalid line mapping".into(),
            ));
        }

        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refused_types_are_matched_by_the_name_they_declare() {
        assert_eq!(declared_name("Node"), "Node");
        assert_eq!(declared_name("typedef no_such_t alias_t;"), "alias_t");
        assert_eq!(declared_name("struct FILE;"), "FILE");
        assert_eq!(
            declared_name("enum Color : unsigned char { RED = 0 };"),
            "Color"
        );
    }

    #[test]
    fn annotation_results_must_match_every_request_and_confirm_application() {
        let rename = Annotation::RenameLocal {
            selector: "v1".into(),
            name: "result".into(),
        };
        let hard = [(&rename, "name v1 result".to_owned())];
        let mut reported = vec![DirectiveOutcome {
            directive: hard[0].1.clone(),
            status: "applied".into(),
            detail: None,
            fatal: false,
        }];
        assert!(check_assertions(&hard, &reported).is_ok());
        assert!(check_assertions(&hard, &[]).is_err());
        reported[0].status = "rejected".into();
        reported[0].detail = Some("ambiguous local".into());
        assert!(
            check_assertions(&hard, &reported)
                .unwrap_err()
                .to_string()
                .contains("ambiguous local")
        );

        // A soft annotation that the engine declines is reported as a rejection, not an error.
        let retype = Annotation::Retype {
            selector: "v1".into(),
            declaration: "int v1".into(),
            advisory: false,
        };
        let soft = [(&retype, hard[0].1.clone())];
        assert_eq!(
            check_assertions(&soft, &reported).unwrap(),
            [Rejection {
                subject: Declined::Annotation(retype.clone()),
                detail: "ambiguous local".into()
            }]
        );
        reported[0].status = "applied".into();
        reported[0].fatal = true;
        assert!(check_assertions(&hard, &reported).is_err());
        reported[0].fatal = false;
        reported[0].directive = "name v2 other".into();
        assert!(check_assertions(&hard, &reported).is_err());
        assert!(check_assertions(&[], &reported).is_err());
    }

    #[test]
    fn annotation_arguments_preserve_comment_text_and_bound_name_syntax() {
        assert_eq!(
            directive(&Annotation::Comment {
                address: 0x1000,
                text: "first\nsecond λ; `literal` */".into(),
            })
            .unwrap(),
            "comment 0x1000 first\nsecond λ; `literal` * /"
        );
        assert!(
            directive(&Annotation::RenameLocal {
                selector: "v1\nname v2".into(),
                name: "result".into(),
            })
            .is_err()
        );
        assert!(
            directive(&Annotation::RenameLocal {
                selector: "v1".into(),
                name: "two words".into(),
            })
            .is_err()
        );
        let constant = kirin_core::decompiler::Constant {
            address: 0x1000,
            value: 0x41,
            size: 1,
        };
        assert_eq!(
            directive(&Annotation::DisplayAs {
                constant,
                display: Display::Character,
            })
            .unwrap(),
            "format 0x1000 char:ascii 0x41"
        );
        assert_eq!(
            directive(&Annotation::DisplayAs {
                constant,
                display: Display::Names("A|B".into()),
            })
            .unwrap(),
            "format 0x1000 equate:A|B 0x41"
        );
    }
}
