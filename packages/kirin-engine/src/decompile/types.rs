//! Installation of Kirin types before the load-time passes run.
//!
//! Debug info and analysis then adopt them.
//!
//! The C parser lays out a record by the C rules, so a packed record, a misaligned field, or a
//! record padded past its fields cannot be declared in C. Each record is therefore sent with its
//! size, alignment, and every field offset. Only the field types are C declarators. The layout is
//! installed verbatim with `set_fields_struct_raw`, which Kuna's DWARF reader uses.
//!
//! Every record is declared first so that any declaration may point at one. Then the C declarations
//! (enums, typedefs, and function types) are parsed. Last, the records are completed in the order
//! given. `EngineTypes::build` orders them so that a record follows the records it contains by
//! value.

use kirin_engine_protocol::{EngineRecord, EngineTypes};
use kuna_base::types::{int4, uint4};
use kuna_console::grammar::{DataOrg, parse_c, parse_type};
use kuna_console::kirin_observer::Observer;
use kuna_decomp::architecture::Architecture;
use kuna_decomp::dtype::{Datatype, TypeBitField, TypeField, flags};
use std::cell::RefCell;
use std::rc::Rc;

/// Hook that installs a request's types during a program load.
///
/// Also records any declarations that the engine refused.
pub struct Installer {
    types: EngineTypes,
    overlay: Option<std::sync::Arc<crate::overlay::OverlayBytes>>,
    refused: RefCell<Option<Vec<(String, String)>>>,
}

impl Installer {
    pub fn new(
        types: EngineTypes,
        overlay: Option<std::sync::Arc<crate::overlay::OverlayBytes>>,
    ) -> Self {
        Installer {
            types,
            overlay,
            refused: RefCell::new(None),
        }
    }

    /// Returns the declarations that were refused, each with its reason, once the load is done.
    ///
    /// Installs the types in `arch` now if the load did not call `before_analyses`, which is
    /// the point where the load-time passes start.
    pub fn finish(&self, arch: &Architecture) -> Vec<(String, String)> {
        self.refused
            .take()
            .unwrap_or_else(|| install(arch, &self.types))
    }
}

impl Observer for Installer {
    fn before_analyses(&self, arch: &Architecture) {
        if let Some(overlay) = &self.overlay {
            crate::overlay::install_on_arch(arch, std::sync::Arc::clone(overlay));
        }
        *self.refused.borrow_mut() = Some(install(arch, &self.types));
    }
}

fn install(arch: &Architecture, types: &EngineTypes) -> Vec<(String, String)> {
    let factory = arch.types();
    let (addr_size, word_size) = arch.data_org();
    let org = DataOrg {
        addr_size,
        word_size,
    };
    let models: Vec<String> = arch.proto_model_names().map(str::to_string).collect();
    let mut refused = Vec::new();
    let mut shells = Vec::new();
    for record in &types.records {
        let shell = match factory.find_by_name(&record.name) {
            Ok(Some(_)) => Err("the name is already a type".to_owned()),
            _ => factory
                .kuna_declare_record(&record.name, record.union)
                .map_err(|e| e.explain().to_string()),
        };
        match shell {
            Ok(shell) => shells.push(Some(shell)),
            Err(error) => {
                refused.push((record.name.clone(), error));
                shells.push(None);
            }
        }
    }
    for text in &types.declarations {
        let text = text.trim();
        let text = if text.ends_with(';') {
            text.to_owned()
        } else {
            format!("{text};")
        };
        if let Err(e) = parse_c(&text, factory, org, &models, |_, _| Ok(())) {
            refused.push((text, e.explain().to_string()));
        }
    }
    for (record, shell) in types.records.iter().zip(shells) {
        let Some(shell) = shell else { continue };
        if let Err(error) = complete(arch, org, record, &shell) {
            refused.push((record.name.clone(), error));
        }
    }
    refused
}

fn field_type(arch: &Architecture, org: DataOrg, declarator: &str) -> Result<Rc<Datatype>, String> {
    parse_type(declarator, arch.types(), org)
        .map(|(ty, _)| ty)
        .map_err(|e| format!("{declarator}: {}", e.explain()))
}

fn int(value: impl TryInto<int4>, what: &str) -> Result<int4, String> {
    value
        .try_into()
        .map_err(|_| format!("the {what} is too large"))
}

fn complete(
    arch: &Architecture,
    org: DataOrg,
    record: &EngineRecord,
    shell: &Rc<Datatype>,
) -> Result<(), String> {
    let factory = arch.types();
    let size = int(record.size, "size")?;
    let align = int(record.align, "alignment")?;
    let mut extra: uint4 = 0;
    let mut fields = Vec::with_capacity(record.fields.len());
    for (index, field) in record.fields.iter().enumerate() {
        let ty = field_type(arch, org, &field.ty)?;
        if ty.is_incomplete() {
            return Err(format!("{} holds an incomplete type by value", field.name));
        }
        if ty.has_bitfields() {
            extra |= flags::has_bitfields;
        }
        // A union field is identified by its ordinal, a structure field by its offset.
        let (ident, offset) = if record.union {
            (int(index, "field count")?, 0)
        } else {
            let offset = int(field.offset, "field offset")?;
            (offset, offset)
        };
        fields.push(TypeField::new(ident, offset, field.name.clone(), ty));
    }
    if record.union {
        if !record.bits.is_empty() {
            return Err("a union's bit-fields are not supported".into());
        }
        return factory
            .set_fields_union_raw(shell, fields, size, align)
            .map(|_| ())
            .map_err(|e| e.explain().to_string());
    }
    fields.sort_by_key(|f| f.offset);
    let big_endian = factory.is_big_endian();
    let mut bits = Vec::with_capacity(record.bits.len());
    for b in &record.bits {
        bits.push(TypeBitField {
            name: b.name.clone(),
            field_type: field_type(arch, org, &b.ty)?,
            byte_offset: int(b.offset, "bit-field offset")?,
            byte_size: int(b.size, "bit-field unit")?,
            least_sig_bit: int(b.lsb, "bit-field position")?,
            num_bits: int(b.width, "bit-field width")?,
            is_big_endian: big_endian,
            ident: 0,
        });
    }
    // Bit-fields are ordered by storage unit, then from the low bit, with each run of a
    // big-endian unit reversed. This matches `Datatype::assign_contiguous_bitfields`.
    bits.sort_by_key(|b| (b.byte_offset, b.byte_size, b.least_sig_bit));
    if big_endian {
        for run in
            bits.chunk_by_mut(|a, b| (a.byte_offset, a.byte_size) == (b.byte_offset, b.byte_size))
        {
            run.reverse();
        }
    }
    for (index, bit) in bits.iter_mut().enumerate() {
        bit.ident = int(index, "bit-field count")?;
    }
    if !bits.is_empty() {
        extra |= flags::has_bitfields;
    }
    factory
        .set_fields_struct_raw(shell, fields, bits, size, align, extra)
        .map(|_| ())
        .map_err(|e| e.explain().to_string())
}
