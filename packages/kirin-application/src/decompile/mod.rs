//! Cancellable decompiler requests; callers should ignore results for superseded selections.
mod annotations;
mod calls;
mod comments;
pub mod declarations;
pub mod draft;
mod edits;
pub mod fields;
pub mod labels;
mod local_labels;
pub mod lookup;
pub mod members;
pub mod references;
mod selection;
pub mod symbols;
mod syntax;
pub use annotations::engine_types;
pub use edits::{
    CommentEdit, ConstantDisplayEdit, DeclarationEdit, LocalCommentEdit, LocalRename, LocalSplit,
    MemberRename, SymbolRename, UnionFieldEdit,
};
pub use selection::{function_for_address, manually_unclassified, selection_for_text};

use annotations::{debug_baseline, display_types, prepare_annotations};
use kirin_model::{decompiler::DecompilerOutput, program::Program};
use selection::unclassified_warning;
use std::path::Path;

/// A decompilation's prototype: the text before the body's opening brace,
/// without comments or `__attribute__((…))` groups, on one line. `None` when
/// there is no body.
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
    // Attributes (noinline, noreturn, …) crowd a one-line heading.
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
    // Rust output opens with `#[allow(…)]` lines, attributes too.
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

pub struct Decompilation {
    /// Immutable result before user assertions, used to reconcile local identity.
    pub baseline: DecompilerOutput,
    pub display: DecompilerOutput,
}

/// What a decompilation reads from a program snapshot besides its source
/// and the user's annotations. The engine analyzes the function itself, so
/// background decoding elsewhere, which raises the program's revision, does
/// not change the output; a result whose inputs are unchanged can be carried
/// to the newer revision with [`rebase`] instead of decompiling again.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Inputs {
    image: String,
    address_space: String,
    function: u64,
    /// The instruction set the engine is told, on targets with several.
    isa: Option<String>,
    exclusions: Vec<std::ops::Range<u64>>,
}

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
        })
}

/// What decides a preview's text, as [`inputs`] does a function's.
pub fn preview_inputs(program: &Program, run: &std::ops::Range<u64>) -> Inputs {
    Inputs {
        image: program.image.clone(),
        address_space: program.address_space.clone(),
        function: run.start,
        isa: kirin_analysis::isa::at(program, run.start),
        exclusions: program.analysis_exclusions.clone(),
    }
}

/// The code a read-only preview decompiles at `address`, outside every
/// function: the run of decoded instructions holding it, when the run
/// starts where code is known to begin (a seed, or a label: the first label
/// of an object's code section is decoded from at load). A label reached
/// only partway through other code starts no run, so it is not previewed:
/// the engine would print a fragment as a function.
pub fn preview(
    program: &Program,
    knowledge: Option<&crate::knowledge::Knowledge>,
    address: u64,
) -> Option<std::ops::Range<u64>> {
    /// Runs longer than this are not walked to find their start.
    const LIMIT: usize = 65_536;
    if program.function_at(address).is_some() {
        return None;
    }
    let instructions = &program.instructions;
    let mut index = instructions
        .partition_point(|i| i.address <= address)
        .checked_sub(1)?;
    let end_of =
        |i: &kirin_model::program::Instruction| i.address.saturating_add(i.bytes.len() as u64);
    if address >= end_of(&instructions[index]) {
        return None;
    }
    let contiguous = |before: &kirin_model::program::Instruction,
                      after: &kirin_model::program::Instruction| {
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

/// Carries a result to `revision` of a program with the same [`inputs`].
pub fn rebase(result: &mut DecompilerOutput, revision: u64) {
    result.revision = revision;
}

#[derive(Clone, Default)]
pub struct DecompileRequest {
    cancellation: kirin_analysis::Cancellation,
    /// Output language override (`None` lets Kuna pick based on the binary).
    language: Option<kirin_model::decompiler::OutputLanguage>,
}
impl DecompileRequest {
    /// The same request (sharing its cancellation) in `language`.
    pub fn in_language(&self, language: Option<kirin_model::decompiler::OutputLanguage>) -> Self {
        Self {
            cancellation: self.cancellation.clone(),
            language,
        }
    }
    /// The same request in the language `result` was printed in, so an edit
    /// re-runs in the language the user is reading.
    pub fn like(&self, result: &DecompilerOutput) -> Self {
        self.in_language(kirin_model::decompiler::OutputLanguage::parse(
            &result.language,
        ))
    }

    pub fn cancel(&self) {
        self.cancellation.cancel();
    }
    pub fn run(
        &self,
        source: &Path,
        program: &Program,
        function: u64,
    ) -> Result<DecompilerOutput, String> {
        self.run_split(source, program, function, &[])
    }
    /// The baseline with `splits`: what the engine makes of the function with
    /// the debug info and the variables the user split out. Local records
    /// resolve against it, so a split-off variable is a local like any other.
    pub fn run_split(
        &self,
        source: &Path,
        program: &Program,
        function: u64,
        splits: &[kirin_model::decompiler::Split],
    ) -> Result<DecompilerOutput, String> {
        // What the engine makes of the function with the debug info alone.
        let (mut annotations, notes) = debug_baseline(program, function);
        annotations.extend(
            splits
                .iter()
                .map(|split| kirin_model::decompiler::Annotation::Split(*split)),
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
    /// Decompiles with `types` installed in the engine's program (every type
    /// its decompiles may use: they are loaded once, see `kirin_analysis::server`)
    /// and the function's `annotations`.
    pub fn run_with_annotations(
        &self,
        source: &Path,
        program: &Program,
        function: u64,
        types: &kirin_model::types::EngineTypes,
        annotations: &[kirin_model::decompiler::Annotation],
    ) -> Result<DecompilerOutput, String> {
        let mut result = kirin_analysis::Kuna::discover()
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
        // Declined type knowledge leaves a correct but less specific result.
        let declined: Vec<_> = result
            .rejected
            .iter()
            .map(|r| {
                format!(
                    "The decompiler did not apply “{}”: {}",
                    r.directive,
                    r.detail.lines().next().unwrap_or_default()
                )
            })
            .collect();
        result.warnings.extend(declined);
        let names = || {
            program
                .functions
                .iter()
                .map(|function| function.name.as_str())
        };
        result.identifiers.locals = fields::local_fields_with_names(&result, names()).ok();
        result.identifiers.declaration = syntax::parse(&result, names())
            .ok()
            .and_then(|tree| syntax::declaration(&result, &tree).ok());
        result.identifiers.bindings = Some(calls::resolve(&result, program, |_| None).bindings);
        result.identifiers.references = Some(references::resolve(&result, program, None));
        Ok(result)
    }

    /// Decompiles the code `run` (see [`preview`]) as if a function began
    /// there, for reading only: the program is unchanged and nothing is
    /// saved, but the user's names and comments show as they would.
    pub fn run_preview(
        &self,
        source: &Path,
        program: &Program,
        run: std::ops::Range<u64>,
        knowledge: Option<&crate::knowledge::Knowledge>,
    ) -> Result<Decompilation, String> {
        let mut program = program.clone();
        let index = program.functions.partition_point(|f| f.start < run.start);
        let function = kirin_model::program::Function {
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

    pub fn run_with_knowledge(
        &self,
        source: &Path,
        program: &Program,
        function: u64,
        knowledge: Option<&crate::knowledge::Knowledge>,
    ) -> Result<Decompilation, String> {
        self.run_with_knowledge_inner(source, program, function, knowledge, None)
    }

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

/// Stops the resident decompilers of closed programs, freeing the memory
/// their loaded programs hold.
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

/// Keep a decompilation's identity while navigating its detached body chunks.
/// Explicit selection of another entry still opens that function. A selection
/// published by the decompiler itself must not feed back into a different owner.
/// Kuna's failure in words a user can act on, with its own last line kept
/// for reference. Following a function's flow out of mapped memory usually
/// means the function does not start at code, or is decoded in the wrong
/// instruction set.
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
    use kirin_model::program::sample;
    #[test]
    fn previews_code_outside_functions_from_where_it_starts() {
        let mut program = sample();
        // The first function's code, with no function: a run of contiguous
        // instructions.
        let main = program.functions.remove(0);
        let run: Vec<_> = program
            .instructions
            .iter()
            .filter(|i| main.start <= i.address && i.address < main.end)
            .map(|i| (i.address, i.bytes.len() as u64))
            .collect();
        let end = run.last().map(|(a, n)| a + n).unwrap();
        let inner = run[2].0;
        // Nothing says where it begins: no preview.
        assert_eq!(preview(&program, None, inner), None);
        // A label at its start does; a label inside it does not.
        program.labels.insert(inner, "loop".into());
        assert_eq!(preview(&program, None, inner), None);
        program.labels.insert(main.start, "code".into());
        assert_eq!(preview(&program, None, inner), Some(main.start..end));
        // So does a seed.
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
        let mut program = kirin_model::program::sample();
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
