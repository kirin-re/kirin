//! Single-function decompilation with Kirin's types installed.
//!
//! - `types` installs Kirin's types while the program loads.
//! - `marks` applies a request's splits and union facets and marks each token.
//! - `function` converts the engine's output into protocol types.

mod function;
mod marks;
mod types;

use kirin_engine_protocol::EngineTypes;
use kirin_engine_protocol::{Decompile, Decompiled, DirectiveOutcome, Input};
use kuna_cli::kirin::{Load, Purpose};
use kuna_console::assertions::{self, Body, Outcome};
use kuna_console::engine::ConsoleProgram;
use kuna_console::kirin_observer;
use std::rc::Rc;

use marks::{Marks, TokenMarks};

/// Loaded program that decompiles one requested function at a time.
pub struct Session {
    load: Load,
    prog: ConsoleProgram,
    // Print language that the program was loaded with. It is used for requests that do not set a
    // language.
    language: String,
    memory_map: bool,
}

impl Session {
    /// Loads `input` with `types` installed before the load-time passes run.
    ///
    /// The directives and the `svd` registers are program-scoped. They are applied
    /// while the program loads so that debug info can adopt the types.
    ///
    /// # Returns
    ///
    /// Returns the session with any directives that the load refused, each with its reason.
    ///
    /// # Errors
    ///
    /// Returns the loader's error message, or the first directive that fails to parse.
    pub fn open(
        input: &Input,
        types: &EngineTypes,
        directives: &[String],
        svd: Option<&std::path::Path>,
    ) -> Result<(Session, Vec<(String, String)>), String> {
        let mut load = crate::input::load(input)?;
        let mut parsed = kuna_cli::kirin::parse_directives(directives)?;
        if let Some(svd) = svd {
            let path = svd.to_str().ok_or("the SVD path is not valid UTF-8")?;
            parsed.extend(kuna_cli::kirin::svd_directives(path)?);
        }
        load.add_directives(parsed);
        let overlay = crate::overlay::OverlayBytes::for_input(input)?;
        let installer = Rc::new(types::Installer::new(types.clone(), overlay));
        kirin_observer::install(Some(installer.clone()));
        let prog = load.program(Purpose::Decompile);
        kirin_observer::install(None);
        let mut prog = prog?;
        // Struct definitions are printed as records only, which is the form Kirin shows.
        prog.arch_mut().print_mut().options.struct_defs_records_only = true;
        let refused = installer.finish(prog.arch());
        let language = prog.arch().print().get_name().to_owned();
        let session = Session {
            load,
            prog,
            language,
            memory_map: input.memory_map.is_some(),
        };
        Ok((session, refused))
    }

    /// Decompiles the function at `request.address`.
    ///
    /// # Errors
    ///
    /// Returns an error in these cases:
    ///
    /// - No function starts at the address.
    /// - A directive does not parse.
    /// - A program-scoped directive is not a `prototype`, `data`, or `data-name` directive.
    /// - The language is unknown.
    pub fn decompile(&mut self, request: &Decompile) -> Result<Decompiled, String> {
        let program = kuna_cli::kirin::parse_directives(&request.program)?;
        let function = kuna_cli::kirin::parse_directives(&request.function)?;
        let comments: Vec<(u64, String)> = function
            .iter()
            .filter_map(|directive| match &directive.body {
                Body::Comment { addr, text, .. } => Some((*addr, text.clone())),
                _ => None,
            })
            .collect();
        let prog = &mut self.prog;
        let mut outcomes = Vec::new();
        if !program.is_empty() {
            // Only these apply after the load. The other program-scoped directives feed the
            // load-time passes.
            if !program.iter().all(|d| {
                matches!(
                    d.body,
                    Body::Prototype { .. } | Body::Data { .. } | Body::DataName { .. }
                )
            }) {
                return Err(
                    "only prototype, data, and data-name directives may be sent per request".into(),
                );
            }
            prog.set_assertions(program);
            assertions::apply_program_scoped(prog);
            outcomes = prog.assertion_outcomes();
        }
        prog.set_assertions(function);
        let language = request.language.as_deref().unwrap_or(&self.language);
        prog.arch_mut()
            .set_print_language_checked(language)
            .map_err(|e| e.explain().to_string())?;

        let marks = Rc::new(Marks::new(request.splits.clone(), request.facets.clone()));
        kirin_observer::install(Some(marks.clone()));
        let results = self.load.decompile(prog, request.address, true);
        kirin_observer::install(None);
        let result = results?
            .into_iter()
            .next()
            .expect("a function the request resolved has a result");
        outcomes.extend(prog.assertion_outcomes());
        Ok(Decompiled {
            language: language.to_owned(),
            directives: outcomes.into_iter().map(outcome).collect(),
            splits: marks.split_outcomes(),
            facets: marks.facet_outcomes(),
            function: function::convert(result, &marks, &comments),
        })
    }

    pub fn program(&self) -> &ConsoleProgram {
        &self.prog
    }

    /// Returns the file the program was loaded from.
    pub fn binary(&self) -> &str {
        self.load.binary()
    }

    /// Returns `true` if the program was loaded from a memory map rather than its file.
    pub fn memory_map(&self) -> bool {
        self.memory_map
    }
}

fn outcome(outcome: Outcome) -> DirectiveOutcome {
    DirectiveOutcome {
        directive: outcome.directive,
        status: outcome.status.to_owned(),
        detail: outcome.detail,
        fatal: outcome.fatal,
    }
}
