use crate::{Cancellation, Error, Kuna, Result};
use kirin_domain::{
    Location,
    program::Program,
    pseudocode::{Annotation, CommentSpan, LineMapping, Pseudocode, Variable},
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

fn check_assertions(requested: &[String], reported: &[AssertionResult]) -> Result<()> {
    if requested.len() != reported.len() {
        return Err(Error::Protocol(
            "Decompiler omitted annotation results".into(),
        ));
    }
    let mut remaining: Vec<_> = reported.iter().collect();
    for directive in requested {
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
            return Err(Error::Engine(format!(
                "Annotation was not applied: {}",
                result.detail.as_deref().unwrap_or(&result.status)
            )));
        }
    }
    Ok(())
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
        if !program.analysis_exclusions.is_empty() {
            return Err(Error::Unsupported("Decompiler unavailable while primary memory backing differs from the binary; restore the loader layout first".into()));
        }
        if !program.functions.iter().any(|f| f.start == address) {
            return Err(Error::Unsupported(
                "Select a known function to decompile".into(),
            ));
        }
        self.version(cancel)?;
        let verify = || -> Result<()> {
            if std::fs::metadata(input)?.len() > 256 * 1024 * 1024 {
                return Err(Error::Unsupported(
                    "Input exceeds the supported analysis size".into(),
                ));
            }
            let identity = format!("sha256:{:x}", Sha256::digest(std::fs::read(input)?));
            if identity != program.source_identity() {
                return Err(Error::Engine(
                    "Input changed; reopen it before decompiling".into(),
                ));
            }
            Ok(())
        };
        verify()?;
        let target = format!("0x{address:x}");
        let directives = annotations
            .iter()
            .map(directive)
            .collect::<Result<Vec<_>>>()?;
        let raw_options = crate::raw_image::options(program)?;
        let mut arguments = vec![
            OsStr::new("decompile"),
            input.as_os_str(),
            OsStr::new(&target),
            OsStr::new("--addr"),
            OsStr::new("--json"),
        ];
        arguments.extend(raw_options.iter().map(|s| s.as_os_str()));
        for directive in &directives {
            arguments.extend([OsStr::new("--assert"), OsStr::new(directive)]);
        }
        let mut response: Response = self.query(&arguments, cancel)?;
        verify()?;
        if let Some(error) = response.error {
            return Err(Error::Engine(error));
        }
        check_assertions(&directives, &response.assertions)?;
        if response.functions.len() != 1 || response.functions[0].address != address {
            return Err(Error::Protocol(
                "Decompiler returned a different function".into(),
            ));
        }
        let mut function = response.functions.remove(0);
        if let Some(error) = &function.error {
            return Err(Error::Engine(error.clone()));
        }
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
        let mut reported = vec![AssertionResult {
            directive: requested[0].clone(),
            status: "applied".into(),
            detail: None,
            fatal: false,
        }];
        assert!(check_assertions(&requested, &reported).is_ok());
        assert!(check_assertions(&requested, &[]).is_err());
        reported[0].status = "rejected".into();
        reported[0].detail = Some("ambiguous local".into());
        assert!(
            check_assertions(&requested, &reported)
                .unwrap_err()
                .to_string()
                .contains("ambiguous local")
        );
        reported[0].status = "applied".into();
        reported[0].fatal = true;
        assert!(check_assertions(&requested, &reported).is_err());
        reported[0].fatal = false;
        reported[0].directive = "name v2 other".into();
        assert!(check_assertions(&requested, &reported).is_err());
        assert!(check_assertions(&[], &reported).is_err());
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
