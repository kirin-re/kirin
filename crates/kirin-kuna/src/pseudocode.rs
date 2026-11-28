use crate::{Cancellation, Error, Kuna, Result};
use kirin_domain::{
    Location,
    program::Program,
    pseudocode::{
        Annotation, CommentSpan, EngineType, LineMapping, OutputLanguage, Pseudocode, Rejection,
        Variable,
    },
};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{ffi::OsStr, path::Path};

#[derive(Deserialize)]
struct Response {
    language: String,
    error: Option<String>,
    functions: Vec<Function>,
    #[serde(default)]
    assertions: Vec<AssertionResult>,
}
#[derive(Deserialize)]
struct AssertionResult {
    directive: String,
    status: String,
    detail: Option<String>,
    fatal: bool,
}
#[derive(Deserialize)]
struct Function {
    address: u64,
    #[serde(default)]
    ranges: Vec<BodyRange>,
    name: String,
    code: Option<String>,
    error: Option<String>,
    warnings: Vec<Warning>,
    line_mappings: Vec<Mapping>,
    #[serde(default)]
    variables: Vec<Variable>,
    #[serde(default)]
    types: Vec<EngineType>,
}

#[derive(Deserialize)]
struct BodyRange {
    start: u64,
    end: u64,
}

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
                return Err(Error::Unsupported("Invalid local name or selector".into()));
            }
            Ok(format!("name {selector} {name}"))
        }
        Annotation::Comment { address, text } => {
            if text.trim().is_empty() || text.len() > 65536 || text.contains('\0') {
                return Err(Error::Unsupported("Invalid comment text".into()));
            }
            Ok(format!(
                "comment 0x{address:x} {}",
                comment_marker(*address, text)
            ))
        }
        Annotation::Declare { text } => {
            declaration(text)?;
            Ok(text.clone())
        }
        Annotation::Retype {
            selector,
            declaration: text,
        } => {
            if !identifier(selector) {
                return Err(Error::Unsupported("Invalid local selector".into()));
            }
            declaration(text)?;
            Ok(format!("type {selector} {text}"))
        }
        Annotation::Prototype { declaration: text } => {
            declaration(text)?;
            Ok(format!("prototype {{function}} {text}"))
        }
        Annotation::GlobalType {
            address,
            declaration: text,
        } => {
            declaration(text)?;
            Ok(format!("data 0x{address:x} {text}"))
        }
    }
}

/// Declarations are one line of C without control characters.
fn declaration(text: &str) -> Result<()> {
    if text.trim().is_empty() || text.len() > 65536 || text.chars().any(char::is_control) {
        return Err(Error::Unsupported("Invalid type declaration".into()));
    }
    Ok(())
}

/// `structdefs` prints the definitions of the types a function names above it.
/// Remove that preamble (forward declarations, opaque shells and record or
/// enum bodies, with the blank lines between them) and move every line-based
/// result up by the lines removed. The definitions themselves arrive in `types`.
fn strip_preamble(function: &mut Function) {
    let Some(code) = &function.code else { return };
    let mut removed = 0usize;
    let mut offset = 0usize;
    let mut body = false;
    for line in code.split_inclusive('\n') {
        let trimmed = line.trim();
        let header = !body
            && ["struct ", "union ", "enum "]
                .iter()
                .any(|kind| trimmed.starts_with(kind))
            && trimmed.ends_with('{');
        if body {
            if trimmed == "};" {
                body = false;
            }
        } else if header {
            body = true;
        } else if !(trimmed.is_empty() || trimmed.starts_with("typedef ")) {
            break;
        }
        removed += 1;
        offset += line.len();
    }
    if removed == 0 || body || offset >= code.len() {
        return;
    }
    function.code = Some(code[offset..].to_owned());
    let shift = |line: &mut usize| *line = line.saturating_sub(removed).max(1);
    for mapping in &mut function.line_mappings {
        shift(&mut mapping.line_number);
    }
    for variable in &mut function.variables {
        variable.line_numbers.retain(|line| *line > removed);
        variable.line_numbers.iter_mut().for_each(shift);
    }
    for warning in &mut function.warnings {
        if let Some(line) = &mut warning.line {
            shift(line);
        }
    }
}

fn comment_marker(address: u64, text: &str) -> String {
    format!(
        "kirin_comment_{address:x}_{:x}",
        Sha256::digest(text.as_bytes())
    )
}

/// Kuna counts inserted comments as one line even when their text has newlines.
/// Request one-line placeholders, then expand their standalone comment lines and
/// translate every line-based result through the same expansion map.
fn restore_comments(
    function: &mut Function,
    annotations: &[Annotation],
) -> Result<Vec<CommentSpan>> {
    use std::collections::{BTreeMap, BTreeSet};
    let comments: BTreeMap<_, _> = annotations
        .iter()
        .filter_map(|annotation| {
            if let Annotation::Comment { address, text } = annotation {
                Some((comment_marker(*address, text), (*address, text)))
            } else {
                None
            }
        })
        .collect();
    if comments.is_empty() {
        return Ok(vec![]);
    }
    let code = function
        .code
        .as_ref()
        .ok_or_else(|| Error::Protocol("Decompiler omitted its text".into()))?;
    let mut output = String::with_capacity(code.len());
    let mut expanded = Vec::new();
    let mut found = BTreeSet::new();
    let mut spans = vec![];
    for (index, line) in code.split_inclusive('\n').enumerate() {
        let trimmed = line.trim();
        let marker = trimmed
            .strip_prefix("/* ")
            .and_then(|s| s.strip_suffix(" */"))
            .or_else(|| trimmed.strip_prefix("// "));
        if let Some((marker, (address, text))) =
            marker.and_then(|marker| comments.get(marker).map(|text| (marker, text)))
        {
            found.insert(marker.to_owned());
            let start = line.find(trimmed).expect("trimmed substring");
            output.push_str(&line[..start]);
            output.push_str("/* ");
            let body_start = output.len();
            output.push_str(&text.replace("*/", "* /").replace("/*", "/ *"));
            spans.push(CommentSpan {
                address: *address,
                range: body_start..output.len(),
                kind: Default::default(),
            });
            output.push_str(" */");
            output.push_str(&line[start + trimmed.len()..]);
            let extra = text.bytes().filter(|b| *b == b'\n').count();
            expanded.push((index + 1, extra));
        } else {
            output.push_str(line);
        }
    }
    if found.len() != comments.len() {
        return Err(Error::Protocol(
            "Decompiler accepted a comment but did not provide a recognizable comment location"
                .into(),
        ));
    }
    let translate = |line: usize| {
        line + expanded
            .iter()
            .filter(|(at, _)| *at < line)
            .map(|(_, extra)| extra)
            .sum::<usize>()
    };
    for mapping in &mut function.line_mappings {
        mapping.line_number = translate(mapping.line_number);
    }
    for variable in &mut function.variables {
        for line in &mut variable.line_numbers {
            *line = translate(*line);
        }
    }
    for warning in &mut function.warnings {
        if let Some(line) = &mut warning.line {
            *line = translate(*line);
        }
    }
    function.code = Some(output);
    Ok(spans)
}

/// Confirm every requested directive was answered. A directive in `soft`
/// may be declined: it is returned with its reason instead of failing.
fn check_assertions(
    requested: &[String],
    soft: &[bool],
    reported: &[AssertionResult],
) -> Result<Vec<Rejection>> {
    let mut rejected = Vec::new();
    if requested.len() != reported.len() {
        return Err(Error::Protocol(
            "Decompiler omitted annotation results".into(),
        ));
    }
    let mut remaining: Vec<_> = reported.iter().collect();
    for (position, directive) in requested.iter().enumerate() {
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
            if soft.get(position).copied().unwrap_or(false) {
                rejected.push(Rejection {
                    directive: directive.clone(),
                    detail,
                });
                continue;
            }
            return Err(Error::Engine(format!(
                "Annotation was not applied: {detail}"
            )));
        }
    }
    Ok(rejected)
}
// Kuna diagnostics are structured even when decompilation succeeds.
#[derive(Deserialize)]
struct Warning {
    kind: String,
    message: String,
    line: Option<usize>,
    address: Option<u64>,
}
impl Warning {
    fn display(self) -> String {
        let mut text = format!("{}: {}", self.kind, self.message);
        if let Some(line) = self.line {
            text.push_str(&format!(" · line {line}"));
        }
        if let Some(address) = self.address {
            text.push_str(&format!(" · 0x{address:x}"));
        }
        text
    }
}
#[derive(Deserialize)]
struct Mapping {
    line_number: usize,
    addresses: Vec<u64>,
}

impl Kuna {
    pub fn decompile(
        &self,
        input: &Path,
        program: &Program,
        address: u64,
        cancel: &Cancellation,
    ) -> Result<Pseudocode> {
        self.decompile_with_annotations(input, program, address, &[], cancel)
    }

    pub fn decompile_with_annotations(
        &self,
        input: &Path,
        program: &Program,
        address: u64,
        annotations: &[Annotation],
        cancel: &Cancellation,
    ) -> Result<Pseudocode> {
        self.decompile_in(input, program, address, annotations, None, cancel)
    }

    /// Decompiles in `language`, or with none the language the engine
    /// picks for the image.
    pub fn decompile_in(
        &self,
        input: &Path,
        program: &Program,
        address: u64,
        annotations: &[Annotation],
        language: Option<OutputLanguage>,
        cancel: &Cancellation,
    ) -> Result<Pseudocode> {
        if !program.analysis_exclusions.is_empty() {
            return Err(Error::Unsupported("Decompiler unavailable while primary memory backing differs from the binary; restore the loader layout first".into()));
        }
        if !program.functions.iter().any(|f| f.start == address) {
            return Err(Error::Unsupported(
                "Select a known function to decompile".into(),
            ));
        }
        self.version(cancel)?;
        let verify =
            || -> Result<()> { crate::source::verify(input, program.source_identity(), cancel) };
        verify()?;
        let target = format!("0x{address:x}");
        let directives = annotations
            .iter()
            .map(|annotation| directive(annotation).map(|text| text.replace("{function}", &target)))
            .collect::<Result<Vec<_>>>()?;
        let soft: Vec<_> = annotations.iter().map(Annotation::soft).collect();
        let engine = crate::container::input(input, program, cancel)?;
        let mut arguments = vec![
            OsStr::new("decompile"),
            engine.path.as_os_str(),
            OsStr::new(&target),
            OsStr::new("--addr"),
            OsStr::new("--json"),
            // Report the types the function names; the preamble this prints
            // is removed again below.
            OsStr::new("--option"),
            OsStr::new("structdefs"),
            OsStr::new("on"),
        ];
        arguments.extend(engine.args());
        if let Some(language) = language {
            arguments.extend([OsStr::new("--language"), OsStr::new(language.id())]);
        }
        let isa = crate::isa::args(crate::isa::at(program, address).as_deref());
        arguments.extend(isa.iter().map(|arg| arg.as_os_str()));
        for directive in &directives {
            arguments.extend([OsStr::new("--assert"), OsStr::new(directive)]);
        }
        let mut response: Response = self.query(&arguments, cancel)?;
        verify()?;
        if let Some(error) = response.error {
            return Err(Error::Engine(error));
        }
        let rejected = check_assertions(&directives, &soft, &response.assertions)?;
        if response.functions.len() != 1 || response.functions[0].address != address {
            return Err(Error::Protocol(
                "Decompiler returned a different function".into(),
            ));
        }
        let mut function = response.functions.remove(0);
        if let Some(error) = &function.error {
            return Err(Error::Engine(error.clone()));
        }
        strip_preamble(&mut function);
        let comments = restore_comments(&mut function, annotations)?;
        if function.ranges.iter().any(|range| range.start >= range.end)
            || (!function.ranges.is_empty()
                && !function
                    .ranges
                    .iter()
                    .any(|range| range.start <= address && address < range.end))
        {
            return Err(Error::Protocol(
                "Decompiler returned an invalid function body".into(),
            ));
        }
        let result = Pseudocode {
            body: function
                .ranges
                .into_iter()
                .map(|range| range.start..range.end)
                .collect(),
            identifiers: Default::default(),
            comments,
            function: Location {
                image: program.image.clone(),
                address_space: program.address_space.clone(),
                virtual_address: address,
            },
            revision: program.revision,
            variables: function.variables,
            types: function.types,
            rejected,
            name: function.name,
            language: response
                .language
                .strip_suffix("-language")
                .unwrap_or(&response.language)
                .to_owned(),
            code: function
                .code
                .ok_or_else(|| Error::Protocol("Decompiler omitted its text".into()))?,
            mappings: function
                .line_mappings
                .into_iter()
                .map(|m| LineMapping {
                    line: m.line_number,
                    addresses: m.addresses,
                })
                .collect(),
            warnings: function
                .warnings
                .into_iter()
                .map(Warning::display)
                .collect(),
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
    fn comment_expansion_translates_mappings_variables_and_warnings_together() {
        let first = "one\n*/ two";
        let second = "three\nfour\nfive";
        let annotations = vec![
            Annotation::Comment {
                address: 10,
                text: first.into(),
            },
            Annotation::Comment {
                address: 20,
                text: second.into(),
            },
        ];
        let mut function = Function {
            ranges: Vec::new(),
            address: 10,
            name: "test".into(),
            error: None,
            code: Some(format!(
                "  /* {} */\nif (a0) {{\n  // {}\nreturn a0;\n}}\n",
                comment_marker(10, first),
                comment_marker(20, second)
            )),
            line_mappings: vec![
                Mapping {
                    line_number: 2,
                    addresses: vec![10],
                },
                Mapping {
                    line_number: 4,
                    addresses: vec![20],
                },
            ],
            variables: vec![Variable {
                ty: None,
                name: "a0".into(),
                kind: "arg".into(),
                arg_index: Some(0),
                stack_offset: None,
                size: 4,
                line_numbers: vec![2, 4],
                addresses: vec![10, 20],
            }],
            warnings: vec![Warning {
                kind: "test".into(),
                message: "note".into(),
                line: Some(4),
                address: Some(20),
            }],
            types: Vec::new(),
        };
        let spans = restore_comments(&mut function, &annotations).unwrap();
        assert_eq!(
            spans.iter().map(|span| span.address).collect::<Vec<_>>(),
            [10, 20]
        );
        assert_eq!(
            &function.code.as_ref().unwrap()[spans[0].range.clone()],
            "one\n* / two"
        );
        assert_eq!(
            &function.code.as_ref().unwrap()[spans[1].range.clone()],
            second
        );
        assert_eq!(
            function
                .line_mappings
                .iter()
                .map(|m| m.line_number)
                .collect::<Vec<_>>(),
            [3, 7]
        );
        assert_eq!(function.variables[0].line_numbers, [3, 7]);
        assert_eq!(function.warnings[0].line, Some(7));
        let lines: Vec<_> = function.code.as_ref().unwrap().lines().collect();
        assert_eq!(lines[2], "if (a0) {");
        assert_eq!(lines[6], "return a0;");
        assert_eq!(lines[1], "* / two */");
        assert!(!function.code.as_ref().unwrap().contains("kirin_comment_"));
        let before = function.code.clone();
        assert!(restore_comments(&mut function, &annotations).is_err());
        assert_eq!(
            function.code, before,
            "missing markers must not partially mutate output"
        );
    }

    #[test]
    fn annotation_results_must_match_every_request_and_confirm_application() {
        let requested = vec!["name v1 result".to_owned()];
        let hard = [false];
        let mut reported = vec![AssertionResult {
            directive: requested[0].clone(),
            status: "applied".into(),
            detail: None,
            fatal: false,
        }];
        assert!(check_assertions(&requested, &hard, &reported).is_ok());
        assert!(check_assertions(&requested, &hard, &[]).is_err());
        reported[0].status = "rejected".into();
        reported[0].detail = Some("ambiguous local".into());
        assert!(
            check_assertions(&requested, &hard, &reported)
                .unwrap_err()
                .to_string()
                .contains("ambiguous local")
        );
        // Type knowledge is soft: declined, reported, and not an error.
        assert_eq!(
            check_assertions(&requested, &[true], &reported).unwrap(),
            [Rejection {
                directive: requested[0].clone(),
                detail: "ambiguous local".into()
            }]
        );
        reported[0].status = "applied".into();
        reported[0].fatal = true;
        assert!(check_assertions(&requested, &hard, &reported).is_err());
        reported[0].fatal = false;
        reported[0].directive = "name v2 other".into();
        assert!(check_assertions(&requested, &hard, &reported).is_err());
        assert!(check_assertions(&[], &[], &reported).is_err());
    }

    #[test]
    fn structdefs_preamble_is_removed_and_lines_move_up() {
        let mut function = Function {
            ranges: Vec::new(),
            address: 10,
            name: "f".into(),
            error: None,
            code: Some(
                "typedef struct struct_0 struct_0;\ntypedef struct FILE FILE; /* opaque */\n\nstruct struct_0 {\n    long field_0x0;\n};\n\nvoid f(struct_0 *a0)\n{\n  a0->field_0x0 = 1;\n}".into(),
            ),
            line_mappings: vec![Mapping {
                line_number: 10,
                addresses: vec![10],
            }],
            variables: vec![Variable {
                name: "a0".into(),
                kind: "arg".into(),
                arg_index: Some(0),
                stack_offset: None,
                size: 8,
                line_numbers: vec![8, 10],
                addresses: vec![10],
                ty: Some("struct_0 *".into()),
            }],
            warnings: vec![],
            types: vec![],
        };
        strip_preamble(&mut function);
        assert!(
            function
                .code
                .as_ref()
                .unwrap()
                .starts_with("void f(struct_0 *a0)")
        );
        assert_eq!(function.line_mappings[0].line_number, 3);
        assert_eq!(function.variables[0].line_numbers, [1, 3]);
        // Without a preamble nothing changes.
        let before = function.code.clone();
        strip_preamble(&mut function);
        assert_eq!(function.code, before);
    }

    #[test]
    fn annotation_arguments_preserve_comment_text_and_bound_name_syntax() {
        assert_eq!(
            directive(&Annotation::Comment {
                address: 0x1000,
                text: "first\nsecond λ; `literal`".into(),
            })
            .unwrap(),
            format!(
                "comment 0x1000 {}",
                comment_marker(0x1000, "first\nsecond λ; `literal`")
            )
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
    }

    #[test]
    fn successful_decompilation_can_include_structured_warnings() {
        // Shape emitted by Kuna 1.1007 for /usr/bin/ab main.
        let response: Response = serde_json::from_str(r#"{
            "language": "c-language", "error": null, "functions": [{
                "name": "main", "address": 28992, "code": "int main() { return 0; }",
                "error": null, "warnings": [
                    {"kind": "return-dupe", "message": "duplicated shared epilogue", "line": 1, "address": 28992},
                    {"kind": "analysis", "message": "diagnostic without a location", "line": null, "address": null}
                ], "line_mappings": [{"line_number": 1, "addresses": [28992]}]
            }]
        }"#).unwrap();
        let function = response.functions.into_iter().next().unwrap();
        assert!(function.error.is_none());
        assert_eq!(function.code.as_deref(), Some("int main() { return 0; }"));
        let warnings: Vec<_> = function
            .warnings
            .into_iter()
            .map(Warning::display)
            .collect();
        assert_eq!(
            warnings[0],
            "return-dupe: duplicated shared epilogue · line 1 · 0x7140"
        );
        assert_eq!(warnings[1], "analysis: diagnostic without a location");
        assert_eq!(function.line_mappings[0].addresses, [28992]);
    }
}
