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
    /// `--tokens`: the verified token map (empty with `tokens_error` when the
    /// engine could not verify one).
    #[serde(default)]
    tokens: Vec<EngineToken>,
}

/// One token as the engine reports it: 1-based line, UTF-16 column and length.
#[derive(Clone, Debug, Deserialize)]
struct EngineToken {
    line: usize,
    col: usize,
    len: usize,
    kind: kirin_domain::pseudocode::TokenKind,
    text: String,
    address: Option<u64>,
    callee: Option<u64>,
    var: Option<usize>,
    decl: Option<kirin_domain::pseudocode::Declaration>,
    #[serde(rename = "type")]
    ty: Option<String>,
    field: Option<i64>,
    global: Option<u64>,
}

/// The tokens as byte ranges of `code`, or none at all unless every one reads
/// its own text there: a map that does not match the text is worse than none.
fn tokens(code: &str, tokens: Vec<EngineToken>) -> Vec<kirin_domain::pseudocode::Token> {
    let starts: Vec<usize> = std::iter::once(0)
        .chain(code.match_indices('\n').map(|(i, _)| i + 1))
        .collect();
    // A UTF-16 column of `line` as a byte offset of `code`.
    let byte = |line: &str, start: usize, col: usize| -> Option<usize> {
        let mut units = 0;
        for (index, c) in line.char_indices() {
            if units == col {
                return Some(start + index);
            }
            units += c.len_utf16();
        }
        (units == col).then_some(start + line.len())
    };
    let mut out = Vec::with_capacity(tokens.len());
    for token in tokens {
        let Some(&start) = token.line.checked_sub(1).and_then(|l| starts.get(l)) else {
            return Vec::new();
        };
        let line = code[start..].split('\n').next().unwrap_or("");
        let units: usize = token.text.chars().map(char::len_utf16).sum();
        let Some(begin) = byte(line, start, token.col) else {
            return Vec::new();
        };
        let end = begin + token.text.len();
        if units != token.len || code.get(begin..end) != Some(token.text.as_str()) {
            return Vec::new();
        }
        out.push(kirin_domain::pseudocode::Token {
            range: begin..end,
            kind: token.kind,
            address: token.address,
            callee: token.callee,
            variable: token.var,
            declaration: token.decl,
            ty: token.ty,
            field: token.field,
            global: token.global,
        });
    }
    out
}

#[derive(Deserialize)]
struct BodyRange {
    start: u64,
    end: u64,
}

/// Directive text past which directives are passed in a file.
const DIRECTIVE_FILE_BYTES: usize = 16 * 1024;

/// A file of directives for one engine run, removed when dropped.
struct DirectiveFile {
    path: std::path::PathBuf,
}
impl DirectiveFile {
    fn write(directives: &[&String]) -> Result<Self> {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "kirin-directives-{}-{}.txt",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let mut text = String::new();
        for directive in directives {
            text.push_str(directive.trim());
            text.push('\n');
        }
        std::fs::write(&path, text).map_err(|e| {
            Error::Protocol(format!("Could not write the decompiler's directives: {e}"))
        })?;
        Ok(Self { path })
    }
}
impl Drop for DirectiveFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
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
        // `struct S {` or `typedef enum E {`, closed by `};` or `} E;`.
        let definition = trimmed.strip_prefix("typedef ").unwrap_or(trimmed);
        let header = !body
            && ["struct ", "union ", "enum "]
                .iter()
                .any(|kind| definition.starts_with(kind))
            && trimmed.ends_with('{');
        if body {
            if trimmed.starts_with('}') && trimmed.ends_with(';') {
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
    function.tokens.retain(|token| token.line > removed);
    function
        .tokens
        .iter_mut()
        .for_each(|token| token.line -= removed);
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
    // A comment line is rewritten; the rest are copied whole.
    function
        .tokens
        .retain(|token| !expanded.iter().any(|(at, _)| *at == token.line));
    for token in &mut function.tokens {
        token.line = translate(token.line);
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
            OsStr::new("--tokens"),
        ];
        // C debug info reaches the engine as Kirin's directives (one type
        // system); it reads other languages' itself. With its pass off the
        // engine still interns the debug info's layouts by name, so Kirin's
        // declarations are parsed first (`--types-first`) and those adopt them.
        if program.debug.from_kirin() {
            arguments.extend([
                OsStr::new("--option"),
                OsStr::new("dwarf"),
                OsStr::new("off"),
                OsStr::new("--types-first"),
            ]);
        }
        arguments.extend(engine.args());
        if let Some(language) = language {
            arguments.extend([OsStr::new("--language"), OsStr::new(language.id())]);
        }
        let isa = crate::isa::args(crate::isa::at(program, address).as_deref());
        arguments.extend(isa.iter().map(|arg| arg.as_os_str()));
        // Many directives (a program's debug info) go in a file: command
        // lines are limited. A file holds one per line, `#` starting a
        // comment, so a directive containing either stays an argument.
        let total: usize = directives.iter().map(String::len).sum();
        let (filed, inline): (Vec<&String>, Vec<&String>) = directives
            .iter()
            .partition(|d| total > DIRECTIVE_FILE_BYTES && !d.contains(['#', '\n']));
        let file = if filed.is_empty() {
            None
        } else {
            Some(DirectiveFile::write(&filed)?)
        };
        let at = file
            .as_ref()
            .map(|file| format!("@{}", file.path.display()));
        if let Some(at) = &at {
            arguments.extend([OsStr::new("--assert"), OsStr::new(at)]);
        }
        for directive in inline {
            arguments.extend([OsStr::new("--assert"), OsStr::new(directive)]);
        }
        let mut response: Response = self.query(&arguments, cancel)?;
        drop(file);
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
        let code = function
            .code
            .ok_or_else(|| Error::Protocol("Decompiler omitted its text".into()))?;
        let result = Pseudocode {
            tokens: tokens(&code, std::mem::take(&mut function.tokens)),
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
            code,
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

    fn engine_token(line: usize, col: usize, text: &str, kind: &str) -> EngineToken {
        serde_json::from_value(serde_json::json!({
            "line": line, "col": col, "len": text.encode_utf16().count(),
            "kind": kind, "text": text,
        }))
        .unwrap()
    }

    #[test]
    fn typedef_definitions_are_part_of_the_preamble() {
        let mut function: Function = serde_json::from_value(serde_json::json!({
            "address": 10, "name": "f", "code": "typedef struct T T;\n\nstruct T {\n    int a;\n};\n\ntypedef enum E {\n    A = 0x0,\n    B = 0x1\n} E;\n\nint f(void)\n{\n  return A;\n}",
            "error": null, "warnings": [], "line_mappings": [{"line_number": 14, "addresses": [10]}],
        }))
        .unwrap();
        strip_preamble(&mut function);
        assert!(
            function.code.as_deref().unwrap().starts_with("int f(void)"),
            "{:?}",
            function.code
        );
        assert_eq!(function.line_mappings[0].line_number, 3);
    }

    #[test]
    fn tokens_follow_the_preamble_and_comment_rewrites_and_are_all_or_nothing() {
        let note = Annotation::Comment {
            address: 10,
            text: "two\nlines".into(),
        };
        let marker = comment_marker(10, "two\nlines");
        let mut function: Function = serde_json::from_value(serde_json::json!({
            "address": 10, "name": "f", "code": format!(
                "typedef struct S S;\n\nint f(void)\n{{\n  // {marker}\n  return \"é\" + s.next;\n}}"),
            "error": null, "warnings": [], "line_mappings": [],
        }))
        .unwrap();
        function.tokens = vec![
            engine_token(1, 0, "typedef", "syntax"),
            engine_token(3, 4, "f", "funcname"),
            engine_token(5, 2, &format!("// {marker}"), "comment"),
            engine_token(6, 2, "return", "syntax"),
            // UTF-16 column 15 is past the two-byte `é`.
            engine_token(6, 15, "s", "variable"),
            engine_token(6, 17, "next", "field"),
        ];
        strip_preamble(&mut function);
        restore_comments(&mut function, &[note]).unwrap();
        let code = function.code.clone().unwrap();
        let mapped = tokens(&code, std::mem::take(&mut function.tokens));
        let texts: Vec<_> = mapped.iter().map(|t| &code[t.range.clone()]).collect();
        assert_eq!(texts, ["f", "return", "s", "next"], "{code}");
        assert_eq!(mapped[3].kind, kirin_domain::pseudocode::TokenKind::Field);
        // One token that does not read its text drops the whole map.
        assert!(tokens(&code, vec![engine_token(1, 4, "g", "funcname")]).is_empty());
    }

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
            tokens: Vec::new(),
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
            tokens: Vec::new(),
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
