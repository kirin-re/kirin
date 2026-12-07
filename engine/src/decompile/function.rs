//! A decompiled function as the engine renders it, converted to Kirin's types.

use super::{Marks, TokenMarks};
use kirin_core::decompiler::{Declaration, EngineType, LineMapping, TokenKind, Variable};
use kirin_engine_protocol::{DecompiledFunction, Token, Warning};
use kuna_console::inspect::FuncDetail;
use kuna_console::project::FuncResult;
use kuna_decomp::prettyprint;

/// Converts the engine's result, or returns its error.
///
/// # Panics
///
/// Panics if the result was rendered without its token map.
pub fn convert(result: FuncResult, marks: &Marks) -> Result<DecompiledFunction, String> {
    if let Some(error) = result.error {
        return Err(error);
    }
    let code = result.code.expect("a decompile without an error has code");
    let detail = result
        .detail
        .expect("Kirin's decompiles ask for the token map");
    let token_marks = marks.tokens(result.byte_address);
    Ok(DecompiledFunction {
        name: result.name,
        code,
        ranges: result.ranges,
        warnings: result
            .warnings
            .iter()
            .map(|warning| Warning {
                kind: warning.kind(),
                message: warning.message(),
                // Line 0 is a warning the printer never placed on a line of the code.
                line: Some(warning.line).filter(|&line| line > 0),
                address: warning.address,
            })
            .collect(),
        line_mappings: result
            .line_mappings
            .into_iter()
            .map(|mapping| LineMapping {
                line: mapping.line_number,
                addresses: mapping.addresses,
            })
            .collect(),
        variables: result
            .variables
            .iter()
            .map(|variable| Variable {
                name: variable.name.clone(),
                kind: variable.kind().to_owned(),
                arg_index: variable.arg_index.map(|index| index as u64),
                stack_offset: variable.stack_offset,
                size: variable.size as u64,
                line_numbers: variable.line_numbers.clone(),
                addresses: variable.addresses.clone(),
                ty: Some(variable.type_name.clone()),
            })
            .collect(),
        types: result
            .types
            .into_iter()
            .map(|ty| EngineType {
                name: ty.name,
                definition: ty.definition,
                size: ty.size as u64,
            })
            .collect(),
        tokens: tokens(&detail, token_marks),
        tokens_error: detail.tokens_error.clone(),
    })
}

fn tokens(detail: &FuncDetail, marks: Option<Vec<TokenMarks>>) -> Vec<Token> {
    let mut marks = marks.map(Vec::into_iter);
    detail
        .tokens
        .iter()
        .zip(&detail.token_globals)
        .map(|(token, global)| {
            // The observer sees only a verified token map, so tokens of another have no marks.
            let marks = match &mut marks {
                Some(marks) => marks
                    .next()
                    .expect("the observer marks every token of the map"),
                None => TokenMarks::default(),
            };
            Token {
                line: token.line,
                column: token.col,
                length: token.len,
                kind: kind(token.kind),
                text: token.text.clone(),
                address: token.address,
                callee: token.callee,
                variable: token.var,
                declaration: token.decl.map(declaration),
                ty: token.type_text.clone(),
                field: token.field_ident,
                global: global.map(|index| detail.globals[index].address),
                split: marks.split,
                facet: marks.facet,
                constant: marks.constant,
                call: marks.call,
            }
        })
        .collect()
}

fn kind(kind: prettyprint::TokenKind) -> TokenKind {
    match kind {
        prettyprint::TokenKind::Syntax => TokenKind::Syntax,
        prettyprint::TokenKind::Variable => TokenKind::Variable,
        prettyprint::TokenKind::Op => TokenKind::Op,
        prettyprint::TokenKind::FuncName => TokenKind::Function,
        prettyprint::TokenKind::Type => TokenKind::Type,
        prettyprint::TokenKind::Field => TokenKind::Field,
        prettyprint::TokenKind::Comment => TokenKind::Comment,
        prettyprint::TokenKind::Label => TokenKind::Label,
        prettyprint::TokenKind::Value => TokenKind::Value,
    }
}

fn declaration(name: &str) -> Declaration {
    match name {
        "local" => Declaration::Local,
        "param" => Declaration::Param,
        "return" => Declaration::Return,
        "function" => Declaration::Function,
        other => {
            panic!("the engine names declarations local, param, return or function, not {other}")
        }
    }
}
