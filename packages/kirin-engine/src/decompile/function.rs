//! Decompiled functions as protocol types.
//!
//! [`convert`] translates Kuna's decompiler output, line mappings, variables, tokens, and placed
//! comment spans into [`kirin_engine_protocol::DecompiledFunction`].

use super::{Marks, TokenMarks};
use kirin_core::decompiler::{
    CommentSpan, Declaration, EngineType, LineMapping, Token, TokenKind, Variable,
};
use kirin_engine_protocol::DecompiledFunction;
use kuna_console::inspect::FuncDetail;
use kuna_console::project::FuncResult;
use kuna_decomp::kuna_srcmap::CodeToken;
use kuna_decomp::prettyprint;

/// Converts a decompile result to the protocol type, or returns the engine's error.
///
/// `comments` contains the address and text of each comment that the request placed.
///
/// # Errors
///
/// Returns the engine's error, or an error if a placed comment is missing from the code,
/// or if the token map used to locate the comment could not be verified.
///
/// # Panics
///
/// Panics if the result was rendered without its token map.
pub fn convert(
    result: FuncResult,
    marks: &Marks,
    comments: &[(u64, String)],
) -> Result<DecompiledFunction, String> {
    if let Some(error) = result.error {
        return Err(error);
    }
    let code = result.code.expect("a decompile without an error has code");
    let detail = result
        .detail
        .expect("Kirin's decompiles ask for the token map");
    let token_marks = marks.tokens(result.byte_address);
    let starts = line_starts(&code);
    if let Some(error) = detail
        .tokens_error
        .as_ref()
        .filter(|_| !comments.is_empty())
    {
        return Err(format!("the placed comments cannot be located: {error}"));
    }
    let comments = comments
        .iter()
        .map(|(address, text)| comment_span(&code, &starts, &detail.tokens, *address, text))
        .collect::<Result<_, _>>()?;
    Ok(DecompiledFunction {
        name: result.name,
        tokens: tokens(&code, &starts, &detail, token_marks),
        comments,
        code,
        ranges: result.ranges,
        warnings: result
            .warnings
            .iter()
            .map(|warning| {
                let mut text = format!("{}: {}", warning.kind(), warning.message());
                // Line 0 means the printer did not attach the warning to a specific source line.
                if warning.line > 0 {
                    text.push_str(&format!(" · line {}", warning.line));
                }
                if let Some(address) = warning.address {
                    text.push_str(&format!(" · 0x{address:x}"));
                }
                text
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
    })
}

// Returns the starting byte offset of each line in `code`.
fn line_starts(code: &str) -> Vec<usize> {
    std::iter::once(0)
        .chain(code.match_indices('\n').map(|(i, _)| i + 1))
        .collect()
}

// Returns the byte range of `token` in `code`.
fn byte_range(code: &str, starts: &[usize], token: &CodeToken) -> std::ops::Range<usize> {
    let start = starts[token.line - 1];
    // The column of a token is counted in UTF-16 units, so the byte offset is found by walking the
    // characters of the line.
    let mut units = 0;
    let (column, _) = code[start..]
        .char_indices()
        .find(|(_, c)| {
            let at = units == token.col;
            units += c.len_utf16();
            at
        })
        .expect("Kuna verifies that every token reads its text on its line");
    start + column..start + column + token.text.len()
}

// Returns the tokens as byte ranges of `code`.
fn tokens(
    code: &str,
    starts: &[usize],
    detail: &FuncDetail,
    marks: Option<Vec<TokenMarks>>,
) -> Vec<Token> {
    let mut marks = marks.map(Vec::into_iter);
    detail
        .tokens
        .iter()
        .zip(&detail.token_globals)
        .map(|(token, global)| {
            // The observer marks every token of a verified token map, so the marks line up with
            // the tokens. Without marks, no token is marked.
            let marks = match &mut marks {
                Some(marks) => marks
                    .next()
                    .expect("the observer marks every token of the map"),
                None => TokenMarks::default(),
            };
            Token {
                range: byte_range(code, starts, token),
                kind: kind(token.kind),
                address: token.address,
                callee: token.callee,
                variable: token.var,
                declaration: token.decl.map(declaration),
                ty: token.type_text.clone(),
                field: token.field_ident,
                global: global.map(|index| detail.globals[index].address),
                split: marks.split,
                union_edge: marks.facet,
                constant: marks.constant,
                call: marks.call,
            }
        })
        .collect()
}

// Returns the text span for the comment at `address` in `code`.
//
// The printer emits one token per comment line, all anchored at the comment's address. The first
// token starts with `/* `, and the last one ends with ` */`.
fn comment_span(
    code: &str,
    starts: &[usize],
    tokens: &[CodeToken],
    address: u64,
    text: &str,
) -> Result<CommentSpan, String> {
    let lines: Vec<&str> = text.split('\n').collect();
    let first = format!(
        "/* {}{}",
        lines[0],
        if lines.len() == 1 { " */" } else { "" }
    );
    let at = tokens
        .iter()
        .position(|token| {
            token.kind == prettyprint::TokenKind::Comment
                && token.address == Some(address)
                && token.text == first
        })
        .ok_or_else(|| format!("the comment at 0x{address:x} is not in the code"))?;
    // An empty line of the text has no token, so the last line is found by its text.
    let last = format!("{} */", lines[lines.len() - 1]);
    let last = tokens[at..]
        .iter()
        .find(|token| token.address == Some(address) && token.text.ends_with(&last))
        .expect("the printer closes every comment it opens");
    let first = byte_range(code, starts, &tokens[at]);
    let last = byte_range(code, starts, last);
    Ok(CommentSpan {
        address,
        range: first.start + "/* ".len()..last.end - " */".len(),
        kind: Default::default(),
    })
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
