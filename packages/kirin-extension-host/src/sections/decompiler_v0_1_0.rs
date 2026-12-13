//! Adapter for `kirin:extension/decompiler@0.1.0` (RFC 0014).

use crate::{
    State,
    sections::{common_v0_1_0::error_of, unexpected},
    worlds::v0_1_0::kirin::extension::{common, decompiler},
};
use kirin_extension_protocol::{Call, Return, decompiler as proto};

fn lang_to_proto(l: decompiler::OutputLanguage) -> proto::OutputLanguage {
    match l {
        decompiler::OutputLanguage::C => proto::OutputLanguage::C,
        decompiler::OutputLanguage::Rust => proto::OutputLanguage::Rust,
        decompiler::OutputLanguage::Go => proto::OutputLanguage::Go,
    }
}

fn lang_from_proto(l: proto::OutputLanguage) -> decompiler::OutputLanguage {
    match l {
        proto::OutputLanguage::C => decompiler::OutputLanguage::C,
        proto::OutputLanguage::Rust => decompiler::OutputLanguage::Rust,
        proto::OutputLanguage::Go => decompiler::OutputLanguage::Go,
    }
}

fn token_kind_from_proto(k: proto::TokenKind) -> decompiler::TokenKind {
    match k {
        proto::TokenKind::Syntax => decompiler::TokenKind::Syntax,
        proto::TokenKind::Variable => decompiler::TokenKind::Variable,
        proto::TokenKind::Op => decompiler::TokenKind::Op,
        proto::TokenKind::Function => decompiler::TokenKind::Function,
        proto::TokenKind::TypeName => decompiler::TokenKind::TypeName,
        proto::TokenKind::Field => decompiler::TokenKind::Field,
        proto::TokenKind::Comment => decompiler::TokenKind::Comment,
        proto::TokenKind::Label => decompiler::TokenKind::Label,
        proto::TokenKind::Value => decompiler::TokenKind::Value,
    }
}

fn decl_kind_from_proto(d: proto::DeclarationKind) -> decompiler::DeclarationKind {
    match d {
        proto::DeclarationKind::Local => decompiler::DeclarationKind::Local,
        proto::DeclarationKind::Param => decompiler::DeclarationKind::Param,
        proto::DeclarationKind::ReturnValue => decompiler::DeclarationKind::ReturnValue,
        proto::DeclarationKind::Function => decompiler::DeclarationKind::Function,
    }
}

fn decompilation_from_proto(d: proto::Decompilation) -> decompiler::Decompilation {
    decompiler::Decompilation {
        entry: d.entry,
        name: d.name,
        language: lang_from_proto(d.language),
        code: d.code,
        body: d
            .body
            .into_iter()
            .map(|r| common::AddressRange {
                start: r.start,
                end: r.end,
            })
            .collect(),
        line_mappings: d
            .line_mappings
            .into_iter()
            .map(|m| decompiler::LineMapping {
                line: m.line,
                addresses: m.addresses,
            })
            .collect(),
        variables: d
            .variables
            .into_iter()
            .map(|v| decompiler::Variable {
                selector: v.selector,
                name: v.name,
                kind: v.kind,
                arg_index: v.arg_index,
                stack_offset: v.stack_offset,
                size: v.size,
                line_numbers: v.line_numbers,
                addresses: v.addresses,
                type_name: v.type_name,
            })
            .collect(),
        tokens: d
            .tokens
            .into_iter()
            .map(|t| decompiler::Token {
                start: t.start,
                end: t.end,
                kind: token_kind_from_proto(t.kind),
                address: t.address,
                callee: t.callee,
                variable: t.variable,
                declaration: t.declaration.map(decl_kind_from_proto),
                type_name: t.type_name,
                field: t.field,
                global: t.global,
                constant: t.constant.map(|c| decompiler::ConstantValue {
                    address: c.address,
                    value: c.value,
                    size: c.size,
                }),
                call: t.call.map(|c| decompiler::CallSite {
                    address: c.address,
                    prototype: c.prototype,
                }),
            })
            .collect(),
        recovered_types: d
            .recovered_types
            .into_iter()
            .map(|rt| decompiler::RecoveredType {
                name: rt.name,
                definition: rt.definition,
                size: rt.size,
            })
            .collect(),
        warnings: d.warnings,
    }
}

fn decompile_error_from_proto(e: proto::DecompileError) -> decompiler::DecompileError {
    match e {
        proto::DecompileError::NotAFunction => decompiler::DecompileError::NotAFunction,
        proto::DecompileError::Unavailable(s) => decompiler::DecompileError::Unavailable(s),
        proto::DecompileError::Failed(s) => decompiler::DecompileError::Failed(s),
    }
}

impl decompiler::Host for State {
    fn decompile(
        &mut self,
        entry: common::Address,
        options: decompiler::DecompileOptions,
    ) -> wasmtime::Result<Result<decompiler::Decompilation, decompiler::DecompileError>> {
        match self.call(Call::Decompiler(proto::Call::Decompile {
            entry,
            options: proto::DecompileOptions {
                language: options.language.map(lang_to_proto),
                include_tokens: options.include_tokens,
            },
        }))? {
            Return::Decompiler(proto::Return::Decompiled(result)) => Ok(result
                .map(decompilation_from_proto)
                .map_err(decompile_error_from_proto)),
            other => Err(unexpected(other)),
        }
    }

    fn language(
        &mut self,
        entry: common::Address,
    ) -> wasmtime::Result<Option<decompiler::OutputLanguage>> {
        match self.call(Call::Decompiler(proto::Call::Language(entry)))? {
            Return::Decompiler(proto::Return::Language(lang)) => Ok(lang.map(lang_from_proto)),
            other => Err(unexpected(other)),
        }
    }

    fn rename_local(
        &mut self,
        entry: common::Address,
        selector: String,
        name: String,
    ) -> wasmtime::Result<Result<(), common::Error>> {
        match self.call(Call::Decompiler(proto::Call::RenameLocal {
            entry,
            selector,
            name,
        }))? {
            Return::Decompiler(proto::Return::Edited(result)) => Ok(result.map_err(error_of)),
            other => Err(unexpected(other)),
        }
    }

    fn set_local_type(
        &mut self,
        entry: common::Address,
        selector: String,
        c_type: Option<String>,
    ) -> wasmtime::Result<Result<(), common::Error>> {
        match self.call(Call::Decompiler(proto::Call::SetLocalType {
            entry,
            selector,
            c_type,
        }))? {
            Return::Decompiler(proto::Return::Edited(result)) => Ok(result.map_err(error_of)),
            other => Err(unexpected(other)),
        }
    }

    fn set_local_comment(
        &mut self,
        entry: common::Address,
        selector: String,
        comment: String,
    ) -> wasmtime::Result<Result<(), common::Error>> {
        match self.call(Call::Decompiler(proto::Call::SetLocalComment {
            entry,
            selector,
            comment,
        }))? {
            Return::Decompiler(proto::Return::Edited(result)) => Ok(result.map_err(error_of)),
            other => Err(unexpected(other)),
        }
    }

    fn set_call_signature(
        &mut self,
        entry: common::Address,
        call_address: common::Address,
        prototype: Option<String>,
    ) -> wasmtime::Result<Result<(), common::Error>> {
        match self.call(Call::Decompiler(proto::Call::SetCallSignature {
            entry,
            call_address,
            prototype,
        }))? {
            Return::Decompiler(proto::Return::Edited(result)) => Ok(result.map_err(error_of)),
            other => Err(unexpected(other)),
        }
    }

    fn set_language(
        &mut self,
        entry: common::Address,
        language: Option<decompiler::OutputLanguage>,
    ) -> wasmtime::Result<Result<(), common::Error>> {
        match self.call(Call::Decompiler(proto::Call::SetLanguage {
            entry,
            language: language.map(lang_to_proto),
        }))? {
            Return::Decompiler(proto::Return::Edited(result)) => Ok(result.map_err(error_of)),
            other => Err(unexpected(other)),
        }
    }
}
