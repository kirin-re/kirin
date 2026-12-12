//! Runs cancellable decompiler requests and layers user knowledge onto their output.
//!
//! Callers should ignore results that arrive for a superseded selection.

pub mod declarations;
pub mod draft;
pub mod fields;
pub mod labels;
pub mod lookup;
pub mod members;
pub mod references;
pub mod symbols;

mod annotations;
mod comments;
mod edits;
mod local_labels;
mod selection;
mod syntax;

pub use annotations::engine_types;
pub use edits::{
    CommentEdit, ConstantDisplayEdit, DeclarationEdit, LocalCommentEdit, LocalRename, LocalSplit,
    MemberRename, SymbolRename, UnionFieldEdit,
};
pub use selection::{function_for_address, manually_unclassified, selection_for_text};

use annotations::{debug_baseline, display_types, prepare_annotations};
use kirin_core::{
    decompiler::{Annotation, Declined, DecompilerOutput, Display},
    program::Program,
};
use selection::unclassified_warning;
use std::path::Path;

/// Returns the prototype of a decompilation as a single line.
///
/// The prototype is the text before the opening brace of the body, without comments,
/// `__attribute__((…))` groups or Rust `#[…]` attributes. Returns `None` if there is no
/// body or the prototype is empty.
pub fn signature(code: &str) -> Option<String> {
    let head = &code[..code.find('{')?];
    let mut text = String::new();
    let mut rest = head;

    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix("/*") {
            rest = after.find("*/").map_or("", |end| &after[end + 2..]);
        } else if let Some(after) = rest.strip_prefix("//") {
            rest = after.find('\n').map_or("", |end| &after[end..]);
        } else {
            let mut chars = rest.chars();
            text.push(chars.next().unwrap());
            rest = chars.as_str();
        }
    }

    // Attributes such as noinline and noreturn crowd a one-line heading.
    while let Some(start) = text.find("__attribute__") {
        let mut depth = 0;
        let mut end = text.len();

        for (offset, c) in text[start..].char_indices() {
            match c {
                '(' => depth += 1,
                ')' => {
                    depth -= 1;
                    if depth == 0 {
                        end = start + offset + 1;
                        break;
                    }
                }
                _ => {}
            }
        }
        text.replace_range(start..end, " ");
    }

    // Rust output opens with `#[allow(…)]` attribute lines, which are dropped as well.
    while let Some(start) = text.find("#[") {
        let mut depth = 0;
        let mut end = text.len();

        for (offset, c) in text[start..].char_indices() {
            match c {
                '[' => depth += 1,
                ']' => {
                    depth -= 1;
                    if depth == 0 {
                        end = start + offset + 1;
                        break;
                    }
                }
                _ => {}
            }
        }
        text.replace_range(start..end, " ");
    }

    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");

    (!line.is_empty()).then_some(line)
}

#[cfg(test)]
mod signature_tests {
    #[test]
    fn signatures_drop_comments_and_join_lines() {
        let code = "/* WARNING: Unknown calling convention */\n// note\n\nundefined8\nmain(int argc,\n     char **argv)\n\n{\n  return 0;\n}\n";
        assert_eq!(
            super::signature(code).as_deref(),
            Some("undefined8 main(int argc, char **argv)")
        );
        assert_eq!(super::signature("/* no body */"), None);
        assert_eq!(
            super::signature(
                "#[allow(non_snake_case, unused_mut)]\nunsafe fn main(mut a: i32) -> i32\n{"
            )
            .as_deref(),
            Some("unsafe fn main(mut a: i32) -> i32")
        );
        assert_eq!(
            super::signature("__attribute__((noinline)) void f(void)\n{").as_deref(),
            Some("void f(void)")
        );
        assert_eq!(super::signature("/* x */ {"), None);
    }
}

/// Decompiler output for a function, with and without user knowledge applied.
pub struct Decompilation {
    /// Immutable result before user assertions, used to reconcile local identity.
    pub baseline: DecompilerOutput,

    /// Result shown to the user, with saved annotations, labels and comments applied.
    pub display: DecompilerOutput,
}

/// Program state that a decompilation reads, besides the source file and user annotations.
///
/// The engine analyzes the function itself, so background decoding elsewhere does not
/// change the output even though it raises the program revision. A result whose inputs
/// are unchanged can be carried to the newer revision with [`rebase`] instead of
/// decompiling again.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Inputs {
    image: String,
    address_space: String,
    function: u64,
    // Instruction set passed to the engine, on targets with several.
    isa: Option<String>,
    exclusions: Vec<std::ops::Range<u64>>,
    // Identity of the SVD file that names peripheral registers.
    svd: Option<String>,
}

/// Returns the decompilation inputs for the function starting at `function`.
///
/// Returns `None` if no function starts there.
pub fn inputs(program: &Program, function: u64) -> Option<Inputs> {
    program
        .functions
        .starting_at(function)
        .is_some()
        .then(|| Inputs {
            image: program.image.clone(),
            address_space: program.address_space.clone(),
            function,
            isa: kirin_analysis::isa::at(program, function),
            exclusions: program.analysis_exclusions.clone(),
            svd: svd(program),
        })
}

/// Returns the decompilation inputs for a preview of the code `run`.
///
/// This is the counterpart of [`inputs`] for code outside every function.
pub fn preview_inputs(program: &Program, run: &std::ops::Range<u64>) -> Inputs {
    Inputs {
        image: program.image.clone(),
        address_space: program.address_space.clone(),
        function: run.start,
        isa: kirin_analysis::isa::at(program, run.start),
        exclusions: program.analysis_exclusions.clone(),
        svd: svd(program),
    }
}

fn svd(program: &Program) -> Option<String> {
    program
        .analysis
        .as_ref()
        .and_then(|options| options.svd.clone())
}

/// Returns the code that a read-only preview decompiles at `address`, outside every function.
///
/// The code is the run of contiguous decoded instructions that holds `address`. A run is
/// previewed only if it starts where code is known to begin: at a seed, or at a label.
/// The first label of the code section of an object is decoded from at load.
///
/// A label reached only partway through other code starts no run, so it is not
/// previewed, because the engine would print that fragment as a function.
///
/// # Returns
///
/// Returns `None` inside a function, off decoded code, at an unmarked start, or when the
/// walk back to the start of the run exceeds its limit. Forward, the run stops at the limit.
pub fn preview(
    program: &Program,
    knowledge: Option<&crate::knowledge::Knowledge>,
    address: u64,
) -> Option<std::ops::Range<u64>> {
    // Runs longer than this many instructions are not walked to find their start.
    const LIMIT: usize = 65_536;
    if program.function_at(address).is_some() {
        return None;
    }
    let instructions = &program.instructions;
    let mut index = instructions
        .partition_point(|i| i.address <= address)
        .checked_sub(1)?;
    let end_of =
        |i: &kirin_core::program::Instruction| i.address.saturating_add(i.bytes.len() as u64);
    if address >= end_of(&instructions[index]) {
        return None;
    }
    let contiguous = |before: &kirin_core::program::Instruction,
                      after: &kirin_core::program::Instruction| {
        end_of(before) == after.address && program.function_at(after.address).is_none()
    };
    let mut steps = 0;

    while index > 0
        && contiguous(&instructions[index - 1], &instructions[index])
        && program
            .function_at(instructions[index - 1].address)
            .is_none()
    {
        index -= 1;
        steps += 1;
        if steps > LIMIT {
            return None;
        }
    }
    let start = instructions[index].address;
    if !program.seeds.contains_key(&start)
        && crate::symbols::label(program, knowledge, start).is_none()
    {
        return None;
    }
    let mut last = index;

    while last + 1 < instructions.len()
        && contiguous(&instructions[last], &instructions[last + 1])
        && last - index < LIMIT
    {
        last += 1;
    }
    Some(start..end_of(&instructions[last]))
}

/// Carries a result to `revision` of a program whose [`inputs`] are unchanged.
pub fn rebase(result: &mut DecompilerOutput, revision: u64) {
    result.revision = revision;
}

/// Cancellable decompile request, optionally forcing an output language.
///
/// Clones share the cancellation, so cancelling one cancels them all.
#[derive(Clone, Default)]
pub struct DecompileRequest {
    cancellation: kirin_analysis::Cancellation,
    // Output language override. `None` lets Kuna pick based on the binary.
    language: Option<kirin_core::decompiler::OutputLanguage>,
}

impl DecompileRequest {
    /// Returns the same request, sharing its cancellation, in `language`.
    pub fn in_language(&self, language: Option<kirin_core::decompiler::OutputLanguage>) -> Self {
        Self {
            cancellation: self.cancellation.clone(),
            language,
        }
    }

    /// Returns the same request in the language that `result` was printed in.
    ///
    /// An edit then re-runs in the language the user is reading.
    pub fn like(&self, result: &DecompilerOutput) -> Self {
        self.in_language(kirin_core::decompiler::OutputLanguage::parse(
            &result.language,
        ))
    }

    /// Cancels this request and every clone that shares its cancellation.
    pub fn cancel(&self) {
        self.cancellation.cancel();
    }

    /// Decompiles `function` with only the debug-info baseline, without user knowledge.
    ///
    /// # Errors
    ///
    /// Returns a user-facing message if the engine fails or the request is cancelled.
    pub fn run(
        &self,
        source: &Path,
        program: &Program,
        function: u64,
    ) -> Result<DecompilerOutput, String> {
        self.run_split(source, program, function, &[])
    }

    /// Decompiles the baseline of `function` with the variables in `splits` split out.
    ///
    /// The baseline applies debug info but no other user knowledge. Local records resolve
    /// against it, so a split-off variable is a local like any other.
    ///
    /// # Errors
    ///
    /// Returns a user-facing message if the engine fails or the request is cancelled.
    pub fn run_split(
        &self,
        source: &Path,
        program: &Program,
        function: u64,
        splits: &[kirin_core::decompiler::Split],
    ) -> Result<DecompilerOutput, String> {
        // Starts from the annotations that debug info alone provides.
        let (mut annotations, notes) = debug_baseline(program, function);
        annotations.extend(
            splits
                .iter()
                .map(|split| kirin_core::decompiler::Annotation::Split(*split)),
        );
        let types = if program.debug.from_kirin() {
            engine_types(program, &program.debug.types)
        } else {
            Default::default()
        };
        let mut result =
            self.run_with_annotations(source, program, function, &types, &annotations)?;
        result.warnings.extend(notes);
        Ok(result)
    }

    /// Decompiles `function` with `types` loaded in the engine and `annotations` applied.
    ///
    /// `types` must hold every type that any decompile of the program may use, because the
    /// resident engine loads them once (see `kirin_analysis::server`). The result gets its
    /// identifier tables filled in, and directives the engine rejected become warnings.
    ///
    /// # Errors
    ///
    /// Returns a user-facing message if the engine fails or the request is cancelled.
    pub fn run_with_annotations(
        &self,
        source: &Path,
        program: &Program,
        function: u64,
        types: &kirin_engine_protocol::EngineTypes,
        annotations: &[kirin_core::decompiler::Annotation],
    ) -> Result<DecompilerOutput, String> {
        let mut result = kirin_analysis::Engine::discover()
            .decompile_in(
                source,
                program,
                function,
                types,
                annotations,
                self.language,
                &self.cancellation,
            )
            .map_err(|e| explain_engine_error(&e.to_string(), program, function))?;
        // Declined directives leave a correct but less specific result, so they are warnings.
        let declined: Vec<_> = result
            .rejected
            .iter()
            .map(|r| {
                format!(
                    "The decompiler did not apply {}: {}",
                    declined(&r.subject),
                    r.detail.lines().next().unwrap_or_default()
                )
            })
            .collect();
        result.warnings.extend(declined);
        result.identifiers.locals = fields::local_fields(&result).ok();
        result.identifiers.declaration = labels::declaration_name(&result).ok();
        result.identifiers.references = Some(references::resolve(&result, program));
        Ok(result)
    }

    /// Decompiles the code `run` (see [`preview`]) as if a function began there.
    ///
    /// The preview is read-only. The program is unchanged and nothing is saved, but user
    /// names and comments show as they would in a function.
    ///
    /// # Errors
    ///
    /// Returns a user-facing message if the engine fails or the request is cancelled.
    pub fn run_preview(
        &self,
        source: &Path,
        program: &Program,
        run: std::ops::Range<u64>,
        knowledge: Option<&crate::knowledge::Knowledge>,
    ) -> Result<Decompilation, String> {
        let mut program = program.clone();
        let index = program.functions.partition_point(|f| f.start < run.start);
        let function = kirin_core::program::Function {
            name: crate::symbols::label(&program, knowledge, run.start)
                .map_or_else(|| format!("sub_{:x}", run.start), str::to_owned),
            start: run.start,
            end: run.end,
            blocks: vec![],
            isa: program.seeds.get(&run.start).cloned().flatten(),
            noreturn: false,
            name_source: Default::default(),
        };
        program.functions.insert(index, function);
        self.run_with_knowledge(source, &program, run.start, knowledge)
    }

    /// Decompiles `function` and applies the saved user knowledge to the display result.
    ///
    /// Annotations that the engine fails to apply become warnings on the display result
    /// instead of errors.
    ///
    /// # Errors
    ///
    /// Returns a user-facing message if the baseline decompile fails, saved annotations
    /// cannot be prepared, or the request is cancelled.
    pub fn run_with_knowledge(
        &self,
        source: &Path,
        program: &Program,
        function: u64,
        knowledge: Option<&crate::knowledge::Knowledge>,
    ) -> Result<Decompilation, String> {
        self.run_with_knowledge_inner(source, program, function, knowledge, None)
    }

    // Decompiles like `run_with_knowledge`. `comment`, if set, is shown as the function
    // comment in place of the saved comment.
    fn run_with_knowledge_inner(
        &self,
        source: &Path,
        program: &Program,
        function: u64,
        knowledge: Option<&crate::knowledge::Knowledge>,
        comment: Option<&str>,
    ) -> Result<Decompilation, String> {
        let language = knowledge
            .and_then(|knowledge| knowledge.decompiler_language(&program.location(function)));
        let this = self.in_language(language);
        let splits = knowledge
            .map(|knowledge| knowledge.local_splits(&program.location(function)))
            .unwrap_or_default();
        let baseline = this.run_split(source, program, function, &splits)?;
        let Some(knowledge) = knowledge else {
            return Ok(Decompilation {
                display: baseline.clone(),
                baseline,
            });
        };
        let (annotations, mut warnings) = prepare_annotations(program, knowledge, &baseline)?;
        let (types, same_types) = display_types(program, knowledge);
        let mut display = if annotations.is_empty() && same_types {
            baseline.clone()
        } else {
            match this.run_with_annotations(source, program, function, &types, &annotations) {
                Ok(display) => display,
                Err(error) => {
                    if self.cancellation.is_cancelled() {
                        return Err(error);
                    }
                    warnings.push(format!(
                        "Saved annotations were not applied by the decompiler: {error}"
                    ));
                    baseline.clone()
                }
            }
        };
        display.warnings.extend(warnings);
        display.warnings.extend(unclassified_warning(
            program,
            knowledge,
            function,
            &display.body,
        ));
        labels::apply(&mut display, program, knowledge);
        apply_local_labels(&mut display, &baseline, program, knowledge);
        local_comments(&mut display, &baseline, knowledge);
        function_comment(&mut display, knowledge, comment);
        Ok(Decompilation { baseline, display })
    }
}

/// Stops the resident decompilers for the closed program `images`.
///
/// This frees the memory that their loaded programs hold.
pub fn release(images: &[String]) {
    kirin_analysis::server::stop_images(images);
}

fn apply_local_labels(
    result: &mut DecompilerOutput,
    baseline: &DecompilerOutput,
    program: &Program,
    knowledge: &crate::knowledge::Knowledge,
) {
    if let Err(error) = local_labels::apply(result, baseline, program, knowledge, None) {
        result
            .warnings
            .push(format!("Saved local labels were not applied: {error}"));
    }
}

fn local_comments(
    result: &mut DecompilerOutput,
    baseline: &DecompilerOutput,
    knowledge: &crate::knowledge::Knowledge,
) {
    if let Err(error) = comments::apply_locals(result, baseline, knowledge) {
        result
            .warnings
            .push(format!("Saved local comments were not applied: {error}"));
    }
}

fn function_comment(
    result: &mut DecompilerOutput,
    knowledge: &crate::knowledge::Knowledge,
    proposed: Option<&str>,
) {
    if let Some(text) = proposed.or_else(|| {
        knowledge.value(
            &result.function,
            crate::knowledge::Property::FunctionComment,
        )
    }) {
        comments::prepend_function(result, text);
    }
}

// Rewrites a Kuna failure in words a user can act on, keeping its last line for reference.
//
// Flow that leaves mapped memory usually means the function does not start at code, or
// is decoded in the wrong instruction set. Other errors are returned unchanged.
fn explain_engine_error(error: &str, program: &Program, function: u64) -> String {
    let detail = error
        .lines()
        .rev()
        .find(|line| !line.trim().is_empty())
        .unwrap_or(error)
        .trim()
        .trim_start_matches("error: ");
    let Some(address) = error.split("Unable to load ").nth(1).and_then(|rest| {
        let hex = rest.split(" at r0x").nth(1)?;
        let end = hex
            .find(|c: char| !c.is_ascii_hexdigit())
            .unwrap_or(hex.len());
        u64::from_str_radix(&hex[..end], 16).ok()
    }) else {
        return error.to_owned();
    };

    let mode = match program
        .functions
        .starting_at(function)
        .and_then(|f| f.isa.as_deref())
    {
        Some("thumb") => " (decoded as Thumb)",
        Some("arm") => " (decoded as ARM)",
        _ => "",
    };

    format!(
        "The code at 0x{function:x}{mode} leads to 0x{address:x}, outside mapped memory, so it \
         probably is not a function. Check that it starts at code and uses the right \
         instruction set, or delete the function.\n\nDecompiler: {detail}"
    )
}

#[cfg(test)]
mod engine_error_tests {
    use super::*;
    use kirin_core::program::sample;
    #[test]
    fn previews_code_outside_functions_from_where_it_starts() {
        let mut program = sample();

        // Removes the first function but keeps its contiguous instructions, which form a
        // run outside every function.
        let main = program.functions.remove(0);
        let run: Vec<_> = program
            .instructions
            .iter()
            .filter(|i| main.start <= i.address && i.address < main.end)
            .map(|i| (i.address, i.bytes.len() as u64))
            .collect();
        let end = run.last().map(|(a, n)| a + n).unwrap();
        let inner = run[2].0;

        // Nothing marks where the run begins, so there is no preview.
        assert_eq!(preview(&program, None, inner), None);

        // A label at its start marks it, but a label inside it does not.
        program.labels.insert(inner, "loop".into());
        assert_eq!(preview(&program, None, inner), None);
        program.labels.insert(main.start, "code".into());
        assert_eq!(preview(&program, None, inner), Some(main.start..end));

        // A seed at its start marks it too.
        program.labels.remove(&main.start);
        program.seeds.insert(main.start, None);
        assert_eq!(preview(&program, None, main.start), Some(main.start..end));

        // Inside a function, or off code, there is nothing to preview.
        assert_eq!(preview(&sample(), None, main.start), None);
        assert_eq!(preview(&program, None, 0x2000), None);
    }

    #[test]
    fn running_out_of_memory_is_explained() {
        let program = sample();
        let error = "Kuna exited with exit status: 1: note: 0x38061b2 is interior\nerror: decompilation failed for sub_38061b2 in /x.elf: Unable to load 512 bytes at r0x038098ee";
        let explained = explain_engine_error(error, &program, 0x38061b2);
        assert!(
            explained.starts_with("The code at 0x38061b2 leads to 0x38098ee"),
            "{explained}"
        );
        assert!(explained.ends_with("Unable to load 512 bytes at r0x038098ee"));
        assert_eq!(
            explain_engine_error("other failure", &program, 0x1000),
            "other failure"
        );
    }
}

#[cfg(test)]
mod input_tests {
    use super::inputs;
    #[test]
    fn unrelated_analysis_keeps_inputs_but_backing_changes_do_not() {
        let mut program = kirin_core::program::sample();
        let before = inputs(&program, 0x1000).expect("known function");

        // Background decoding elsewhere: a new revision and a new function.
        program.revision += 1;
        program.functions[1].end += 4;
        assert_eq!(inputs(&program, 0x1000), Some(before.clone()));
        program.analysis_exclusions.push(0x1000..0x1004);
        assert_ne!(inputs(&program, 0x1000), Some(before));
        assert_eq!(inputs(&program, 0x1001), None);
    }
}

// Returns a token of `kind` over each whole-word occurrence of `word` in `code`, as the
// engine marks a name it prints.
#[cfg(test)]
fn word_tokens(
    code: &str,
    word: &str,
    kind: kirin_core::decompiler::TokenKind,
) -> Vec<kirin_core::decompiler::Token> {
    let part = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
    code.match_indices(word)
        .filter(|(start, _)| {
            !part(code[..*start].chars().next_back())
                && !part(code[start + word.len()..].chars().next())
        })
        .map(|(start, _)| kirin_core::decompiler::Token {
            range: start..start + word.len(),
            kind,
            address: None,
            callee: None,
            variable: None,
            declaration: None,
            ty: None,
            field: None,
            global: None,
            split: None,
            union_edge: None,
            constant: None,
            call: None,
        })
        .collect()
}

// Returns an engine output saved in `tests/fixtures/identifiers`, placed in `program`.
#[cfg(test)]
fn fixture(json: &str, program: &kirin_core::program::Program) -> DecompilerOutput {
    let mut result: DecompilerOutput = serde_json::from_str(json).unwrap();
    result.function = program.location(0x1000);
    result.revision = program.revision;
    result
}

// Returns `result`, a small C function, with the token map the engine gives it.
//
// Parameters bind to argument rows by position and locals to rows by name, as the engine
// binds them. A spelling that names two rows stays unbound. A local's declaration covers
// its type and name, a name after `->` or `.` is a field and a name before `(` is a call.
/// Describes knowledge the engine declined, for a warning shown under the decompiler output.
fn declined(subject: &Declined) -> String {
    let annotation = match subject {
        Declined::Type(name) => return format!("the type {name}"),
        Declined::Annotation(annotation) => annotation,
    };
    match annotation {
        Annotation::RenameLocal { selector, name } => format!("the name {name} for {selector}"),
        Annotation::Comment { address, .. } => format!("the comment at 0x{address:x}"),
        Annotation::Retype {
            selector,
            declaration,
            ..
        } => format!("the type “{declaration}” for {selector}"),
        Annotation::Prototype { declaration } => format!("the signature “{declaration}”"),
        Annotation::PrototypeAt {
            address,
            declaration,
        } => format!("the signature “{declaration}” at 0x{address:x}"),
        Annotation::GlobalType {
            address,
            declaration,
        } => format!("the type “{declaration}” at 0x{address:x}"),
        Annotation::Split(split) => format!("the split at 0x{:x}", split.address),
        Annotation::UnionField(field) => {
            format!(
                "the field of {} forced at 0x{:x}",
                field.union, field.address
            )
        }
        Annotation::DisplayAs { constant, display } => {
            let format = match display {
                Display::Hex => "hexadecimal".to_owned(),
                Display::Decimal => "decimal".to_owned(),
                Display::Octal => "octal".to_owned(),
                Display::Binary => "binary".to_owned(),
                Display::Character => "a character".to_owned(),
                Display::Names(names) => names.clone(),
            };
            format!(
                "showing the constant at 0x{:x} as {format}",
                constant.address
            )
        }
        Annotation::CallSignature {
            address,
            declaration,
        } => format!("the call signature “{declaration}” at 0x{address:x}"),
    }
}

#[cfg(test)]
pub(crate) fn c_tokens(mut result: DecompilerOutput) -> DecompilerOutput {
    use kirin_core::decompiler::{Declaration, Token, TokenKind};
    let code = result.code.clone();
    let mut lexed: Vec<(std::ops::Range<usize>, TokenKind)> = Vec::new();
    let mut at = 0;

    while at < code.len() {
        let rest = &code[at..];
        let c = rest.chars().next().unwrap();
        let (len, kind) = if c.is_whitespace() {
            at += c.len_utf8();
            continue;
        } else if rest.starts_with("/*") {
            (
                rest.find("*/").map_or(rest.len(), |end| end + 2),
                TokenKind::Comment,
            )
        } else if rest.starts_with("//") {
            (rest.find('\n').unwrap_or(rest.len()), TokenKind::Comment)
        } else if c == '"' || c == '\'' {
            (rest[1..].find(c).unwrap() + 2, TokenKind::Value)
        } else if c.is_alphanumeric() || c == '_' {
            let len = rest
                .find(|c: char| !(c.is_alphanumeric() || c == '_'))
                .unwrap_or(rest.len());
            let kind = if c.is_ascii_digit() {
                TokenKind::Value
            } else {
                TokenKind::Variable
            };
            (len, kind)
        } else if rest.starts_with("->") {
            (2, TokenKind::Op)
        } else {
            (c.len_utf8(), TokenKind::Syntax)
        };
        lexed.push((at..at + len, kind));
        at += len;
    }
    let text = |index: usize| &code[lexed[index].0.clone()];
    let word = |index: usize| {
        lexed
            .get(index)
            .is_some_and(|(_, kind)| *kind == TokenKind::Variable)
    };
    let body = (0..lexed.len())
        .find(|&index| text(index) == "{")
        .unwrap_or(lexed.len());
    let unique = |name: &str, argument: Option<usize>| {
        let mut rows = result
            .variables
            .iter()
            .enumerate()
            .filter(|(_, row)| match argument {
                Some(index) => row.kind == "arg" && row.arg_index == Some(index as u64),
                None => row.kind != "arg" && row.name == name,
            });
        match (rows.next(), rows.next()) {
            (Some((index, _)), None) => Some(index),
            _ => None,
        }
    };
    let mut tokens = Vec::new();
    let mut parameters: std::collections::BTreeMap<&str, Option<usize>> = Default::default();
    let mut depth = 0;
    let mut argument = 0;
    let mut declaring = false;

    for index in 0..lexed.len() {
        let (range, mut kind) = lexed[index].clone();
        let mut variable = None;
        let mut declaration = None;
        let next = lexed.get(index + 1).map(|_| text(index + 1));
        let previous = index.checked_sub(1).map(text);
        if index < body {
            match text(index) {
                "(" => depth += 1,
                ")" => depth -= 1,
                "," => argument += 1,
                _ => {}
            }
            if kind == TokenKind::Variable && depth == 0 && next == Some("(") {
                kind = TokenKind::Function;
                declaration = Some(Declaration::Function);
            } else if kind == TokenKind::Variable && depth == 1 && matches!(next, Some("," | ")")) {
                variable = unique("", Some(argument));
                parameters.insert(text(index), variable);
                declaration = Some(Declaration::Param);
            } else if kind == TokenKind::Variable {
                kind = TokenKind::Type;
                declaration = (depth == 1).then_some(Declaration::Param);
            }
        } else if matches!(
            text(index),
            "return" | "goto" | "if" | "else" | "while" | "for"
        ) {
            kind = TokenKind::Syntax;
        } else if kind == TokenKind::Variable {
            let starts = matches!(previous, Some("{" | ";" | "}"));
            if starts && word(index + 1) {
                declaring = true;
            }
            if matches!(previous, Some("->" | ".")) {
                kind = TokenKind::Field;
            } else if next == Some("(") {
                kind = TokenKind::Function;
            } else if declaring && word(index + 1) {
                kind = TokenKind::Type;
            } else {
                variable = parameters
                    .get(text(index))
                    .copied()
                    .unwrap_or_else(|| unique(text(index), None));
            }
            if declaring {
                declaration = Some(Declaration::Local);
            }
        } else if declaring && text(index) == "," {
            declaration = Some(Declaration::Local);
        } else if matches!(text(index), ";" | "=") {
            declaring = false;
        }
        tokens.push(Token {
            range,
            kind,
            address: None,
            callee: None,
            variable,
            declaration,
            ty: None,
            field: None,
            global: None,
            split: None,
            union_edge: None,
            constant: None,
            call: None,
        });
    }
    result.tokens = tokens;
    result
}
