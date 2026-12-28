//! Cancellable decompile requests with user knowledge layered onto their output.
//!
//! Callers ignore results that arrive for a selection that they have since replaced. The submodules
//! handle the parts of a result that users can follow or edit (e.g. declarations, labels, and
//! references).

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

// Test outputs that the tests of other modules in the crate also build on.
#[cfg(test)]
pub(crate) mod fixtures;

pub use annotations::engine_types;
pub use edits::{
    CommentEdit, ConstantDisplayEdit, DeclarationEdit, LocalCommentEdit, LocalRename, LocalRetype,
    LocalSplit, MemberRename, RecoveredRename, SymbolRename, UnionFieldEdit,
};
pub use selection::{function_for_address, manually_unclassified, selection_for_text};

use crate::analysis::messages::error_text;
use annotations::{debug_baseline, display_types, prepare_annotations};
use kirin_core::{
    decompiler::{Annotation, Declined, DecompilerOutput, Display},
    program::Program,
};
use selection::unclassified_warning;
use std::path::Path;

//
// MARK: Outputs and inputs
//

/// Returns the prototype of a decompilation as a single line.
///
/// The prototype is the text before the opening brace of the body. Comments, `__attribute__((…))`
/// groups, and Rust `#[…]` attributes are removed. Returns `None` if there is no body or the
/// prototype is empty.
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

    // Attributes such as noinline and noreturn would crowd a one-line heading.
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

    // Rust output starts with `#[allow(…)]` attribute lines, which are removed as well.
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

/// Decompiler output for a function with and without user knowledge applied.
pub struct Decompilation {
    /// Output decompiled with the debug info only. Local records are resolved against it.
    pub baseline: DecompilerOutput,

    /// Output shown to the user. The saved annotations, labels, and comments are applied to it.
    pub display: DecompilerOutput,
}

/// Program state that one decompilation of a function depends on.
///
/// Neither the source file nor user annotations are part of it. The engine analyzes only the
/// function itself, so background decoding elsewhere raises the program revision without changing
/// the output. A result whose inputs are unchanged can be moved to the newer revision with
/// [`rebase`] instead of decompiling again.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Inputs {
    image: String,
    address_space: String,
    function: u64,
    // Instruction set passed to the engine on targets with several instruction sets.
    isa: Option<String>,
    exclusions: Vec<std::ops::Range<u64>>,
    // Identity of the SVD file that contains the peripheral register names.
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
            image: program.id.clone(),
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
        image: program.id.clone(),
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

/// Returns the address range that a read-only preview decompiles at `address`.
///
/// The range is the run of contiguous decoded instructions that contains `address` and lies outside
/// every function. A run is previewed only if it starts at a seed or at a label.
///
/// A label that other code reaches partway through does not start a run. That fragment is not
/// previewed, because the engine would print it as a function.
///
/// # Returns
///
/// Returns `None` in these cases:
///
/// - `address` is inside a function or not on decoded code.
/// - Nothing marks the start of the run.
/// - The walk back to the start of the run exceeds its limit.
///
/// The forward walk stops at the same limit, so the range ends there.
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

/// Sets the revision of `result` to `revision`.
///
/// Use it only when the [`inputs`] of the function are unchanged.
pub fn rebase(result: &mut DecompilerOutput, revision: u64) {
    result.revision = revision;
}

//
// MARK: Requests
//

/// Cancellable decompile request that can force an output language.
///
/// Clones share the cancellation, so cancelling one cancels them all.
#[derive(Clone, Default)]
pub struct DecompileRequest {
    cancellation: kirin_analysis::Cancellation,
    // Output language override. `None` leaves the choice to the engine.
    language: Option<kirin_core::decompiler::OutputLanguage>,
}

impl DecompileRequest {
    /// Returns a request that shares `cancellation` with an external caller (such as an extension run).
    pub fn with_cancellation(cancellation: kirin_analysis::Cancellation) -> Self {
        Self {
            cancellation,
            language: None,
        }
    }

    /// Returns a request with the same cancellation as this one that decompiles in `language`.
    pub fn in_language(&self, language: Option<kirin_core::decompiler::OutputLanguage>) -> Self {
        Self {
            cancellation: self.cancellation.clone(),
            language,
        }
    }

    /// Returns a request that decompiles in `result`'s output language.
    ///
    /// An edit made from `result` then reruns in the language that the user is reading.
    pub fn like(&self, result: &DecompilerOutput) -> Self {
        self.in_language(kirin_core::decompiler::OutputLanguage::parse(
            &result.language,
        ))
    }

    /// Cancels this request and every clone that shares its cancellation.
    pub fn cancel(&self) {
        self.cancellation.cancel();
    }

    /// Decompiles the debug-info baseline of `function`. No user knowledge is applied.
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
    /// The baseline applies debug info but no other user knowledge. Local records are resolved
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
        // Start with the annotations provided by debug info alone.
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

    /// Decompiles `function` with `types` and `annotations` given to the engine.
    ///
    /// `types` must include every type that any decompilation of the program may use. A resident
    /// engine loads them once (see `kirin_analysis::server`). The identifier tables of the result
    /// are filled in. The directives that the engine rejects are reported as warnings. A rejected
    /// directive is not an error, because it only makes the result less specific.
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
            .map_err(|error| match &error {
                kirin_analysis::Error::Engine(text) => {
                    explain_engine_error(text, program, function)
                        .unwrap_or_else(|| error_text(&error))
                }
                _ => error_text(&error),
            })?;
        let declined: Vec<_> = result
            .rejected
            .iter()
            .map(|r| declined(&r.subject, r.detail.lines().next().unwrap_or_default()))
            .collect();
        result.warnings.extend(declined);
        result.identifiers.locals = fields::local_fields(&result).ok();
        result.identifiers.declaration = labels::declaration_name(&result).ok();
        result.identifiers.references = Some(references::resolve(&result, program));
        Ok(result)
    }

    /// Decompiles the code in `run` (see [`preview`]) as if a function began there.
    ///
    /// The preview does not change `program` or save anything. User names and comments are still
    /// shown as they would be in a function.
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
    /// When the engine fails to apply the saved annotations, the display result is the baseline
    /// with a warning in place of the error. Cancellation still returns an error.
    ///
    /// # Errors
    ///
    /// Returns a user-facing message if the baseline decompilation fails, saved annotations cannot
    /// be prepared, or the request is cancelled.
    pub fn run_with_knowledge(
        &self,
        source: &Path,
        program: &Program,
        function: u64,
        knowledge: Option<&crate::knowledge::Knowledge>,
    ) -> Result<Decompilation, String> {
        self.run_with_knowledge_inner(source, program, function, knowledge, None)
    }

    // Decompiles like `run_with_knowledge`, overriding the saved function comment when `comment`
    // is set.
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
                    warnings.push(tr!("decompile-annotations-not-applied", error = error));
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

/// Stops the resident decompile servers for the closed programs in `images`.
///
/// This frees the memory of those loaded programs.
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
            .push(tr!("decompile-local-names-not-applied", error = error));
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
            .push(tr!("decompile-local-comments-not-applied", error = error));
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

//
// MARK: Engine messages
//

// Rewrites a Kuna failure in words that a user can act on. The detail is the last non-empty line of
// the failure.
//
// A decoded flow that leaves mapped memory usually means that the function does not start at code
// or that it is decoded in the wrong instruction set. Returns `None` for other failures.
fn explain_engine_error(error: &str, program: &Program, function: u64) -> Option<String> {
    let detail = error
        .lines()
        .rev()
        .find(|line| !line.trim().is_empty())
        .unwrap_or(error)
        .trim()
        .trim_start_matches("error: ");
    let address = error.split("Unable to load ").nth(1).and_then(|rest| {
        let hex = rest.split(" at r0x").nth(1)?;
        let end = hex
            .find(|c: char| !c.is_ascii_hexdigit())
            .unwrap_or(hex.len());
        u64::from_str_radix(&hex[..end], 16).ok()
    })?;

    let function_text = format!("0x{function:x}");
    let address = format!("0x{address:x}");
    let explanation = match program
        .functions
        .starting_at(function)
        .and_then(|f| f.isa.as_deref())
    {
        Some("thumb") => tr!(
            "decompile-flow-unmapped-thumb",
            function = function_text,
            address = address
        ),
        Some("arm") => tr!(
            "decompile-flow-unmapped-arm",
            function = function_text,
            address = address
        ),
        _ => tr!(
            "decompile-flow-unmapped",
            function = function_text,
            address = address
        ),
    };
    let detail = tr!("decompile-engine-detail", detail = detail);
    Some(format!("{explanation}\n\n{detail}"))
}

/// Returns the warning shown when the engine declines `subject` with `detail`.
///
/// Shown under the decompiler output.
fn declined(subject: &Declined, detail: &str) -> String {
    let annotation = match subject {
        Declined::Type(name) => {
            return tr!(
                "decompile-declined-type",
                name = name.as_str(),
                detail = detail
            );
        }
        Declined::Annotation(annotation) => annotation,
    };
    let hex = |address: &u64| format!("0x{address:x}");
    match annotation {
        Annotation::RenameLocal { selector, name } => tr!(
            "decompile-declined-local-name",
            name = name.as_str(),
            variable = selector.as_str(),
            detail = detail
        ),
        Annotation::Comment { address, .. } => tr!(
            "decompile-declined-comment",
            address = hex(address),
            detail = detail
        ),
        Annotation::Retype {
            selector,
            declaration,
            ..
        } => tr!(
            "decompile-declined-local-type",
            declaration = declaration.as_str(),
            variable = selector.as_str(),
            detail = detail
        ),
        Annotation::Prototype { declaration } => tr!(
            "decompile-declined-signature",
            declaration = declaration.as_str(),
            detail = detail
        ),
        Annotation::PrototypeAt {
            address,
            declaration,
        } => tr!(
            "decompile-declined-signature-at",
            declaration = declaration.as_str(),
            address = hex(address),
            detail = detail
        ),
        Annotation::GlobalType {
            address,
            declaration,
        } => tr!(
            "decompile-declined-global-type",
            declaration = declaration.as_str(),
            address = hex(address),
            detail = detail
        ),
        Annotation::GlobalName { address, name } => tr!(
            "decompile-declined-global-name",
            name = name.as_str(),
            address = hex(address),
            detail = detail
        ),
        Annotation::Split(split) => tr!(
            "decompile-declined-split",
            address = hex(&split.address),
            detail = detail
        ),
        Annotation::UnionField(field) => tr!(
            "decompile-declined-union-field",
            union = field.union.as_str(),
            address = hex(&field.address),
            detail = detail
        ),
        Annotation::DisplayAs { constant, display } => {
            let (format, names) = match display {
                Display::Hex => ("hex", ""),
                Display::Decimal => ("decimal", ""),
                Display::Octal => ("octal", ""),
                Display::Binary => ("binary", ""),
                Display::Character => ("character", ""),
                Display::Names(names) => ("names", names.as_str()),
            };
            tr!(
                "decompile-declined-display",
                address = hex(&constant.address),
                format = format,
                names = names,
                detail = detail
            )
        }
        Annotation::CallSignature {
            address,
            declaration,
        } => tr!(
            "decompile-declined-call-signature",
            declaration = declaration.as_str(),
            address = hex(address),
            detail = detail
        ),
    }
}

// Placeholder for the arguments of a message that `is_message` compares text with.
const ARGUMENT: &str = "\u{1}";

// Returns `true` if `text` is a message that was formatted with any arguments.
//
// `pattern` is the same message formatted with `ARGUMENT` for each argument. Kirin removes warnings
// of its own from decompiler output before it adds them again, and the warnings are translated, so
// they are recognized by the text around their arguments.
fn is_message(text: &str, pattern: &str) -> bool {
    let mut parts = pattern.split(ARGUMENT);
    let first = parts.next().expect("split returns at least one part");
    let Some(mut rest) = text.strip_prefix(first) else {
        return false;
    };
    let parts: Vec<_> = parts.collect();
    let Some((last, middle)) = parts.split_last() else {
        return rest.is_empty();
    };
    for part in middle {
        match rest.find(part) {
            Some(at) => rest = &rest[at + part.len()..],
            None => return false,
        }
    }
    rest.ends_with(last)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kirin_core::program::sample;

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

    #[test]
    fn previews_code_outside_functions_from_where_it_starts() {
        let mut program = sample();

        // The first function is removed. Its contiguous instructions remain and form a run outside
        // every function.
        let main = program.functions.remove(0);
        let run: Vec<_> = program
            .instructions
            .iter()
            .filter(|i| main.start <= i.address && i.address < main.end)
            .map(|i| (i.address, i.bytes.len() as u64))
            .collect();
        let end = run.last().map(|(a, n)| a + n).unwrap();
        let inner = run[2].0;

        // Nothing marks the start of the run, so there is no preview.
        assert_eq!(preview(&program, None, inner), None);

        // A label at its start marks the run, but a label inside it does not.
        program.labels.insert(inner, "loop".into());
        assert_eq!(preview(&program, None, inner), None);
        program.labels.insert(main.start, "code".into());
        assert_eq!(preview(&program, None, inner), Some(main.start..end));

        // A seed at its start marks the run too.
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
        let explained = explain_engine_error(error, &program, 0x38061b2).unwrap();
        assert!(
            explained.starts_with("The code at 0x38061b2 leads to 0x38098ee"),
            "{explained}"
        );
        assert!(explained.ends_with("Unable to load 512 bytes at r0x038098ee"));
        assert_eq!(
            explain_engine_error("other failure", &program, 0x1000),
            None
        );
    }

    #[test]
    fn unrelated_analysis_keeps_inputs_but_backing_changes_do_not() {
        let mut program = kirin_core::program::sample();
        let before = inputs(&program, 0x1000).expect("known function");

        // Background decoding elsewhere raises the revision and extends another function.
        program.revision += 1;
        program.functions[1].end += 4;
        assert_eq!(inputs(&program, 0x1000), Some(before.clone()));
        program.analysis_exclusions.push(0x1000..0x1004);
        assert_ne!(inputs(&program, 0x1000), Some(before));
        assert_eq!(inputs(&program, 0x1001), None);
    }
}
