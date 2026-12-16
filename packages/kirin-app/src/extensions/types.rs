//! Service for the `types` extension API interface.

use crate::{
    extensions::session::{PAGE, Session},
    knowledge::types::TypeEdit,
    types::c,
};
use kirin_core::types::{
    Provenance, Spelling, TypeDef, TypeExpr, TypeId, TypeKind as CoreTypeKind, TypeTable,
};
use kirin_extension_protocol::{
    CallError, Permission,
    types::{
        Call, EnumBody, EnumMember, MAX_TYPE_SOURCE_BYTES, RecordBody, Return, StructField,
        TypeBody, TypeDefinition, TypeKind, TypeSummary,
    },
};

impl Session<'_> {
    pub(crate) fn answer_types(&mut self, call: Call) -> Return {
        match call {
            Call::Types { after, limit } => {
                let table = self.knowledge.types_with_batch(self.program, &self.batch);
                let mut entries: Vec<(TypeId, &TypeDef)> = table
                    .iter()
                    .filter(|(_, def)| def.name.as_str() > after.as_str())
                    .collect();
                entries.sort_by(|a, b| a.1.name.cmp(&b.1.name));
                entries.truncate(limit.min(PAGE) as usize);
                let layout = self.program.layout;
                let summaries = entries
                    .into_iter()
                    .map(|(id, def)| TypeSummary {
                        name: def.name.clone(),
                        kind: proto_kind(&def.kind),
                        size: table.def_size(id, layout).ok(),
                        align: Some(table.align_of(&TypeExpr::Named(id), layout)),
                    })
                    .collect();
                Return::Types(summaries)
            }
            Call::GetType(name) => {
                let table = self.knowledge.types_with_batch(self.program, &self.batch);
                let def = table
                    .by_name(&name)
                    .and_then(|id| table.get(id).map(|def| (id, def)))
                    .map(|(id, def)| proto_definition(&table, id, def, self.program.layout));
                Return::Type(def)
            }
            Call::DefineTypes(c_source) => {
                if !self.has_permission(Permission::EditProject) {
                    return Return::Defined(Err(CallError::Denied(Permission::EditProject)));
                }
                if c_source.len() > MAX_TYPE_SOURCE_BYTES {
                    return Return::Defined(Err(CallError::Invalid(format!(
                        "type source exceeds the {} KiB limit",
                        MAX_TYPE_SOURCE_BYTES / 1024
                    ))));
                }
                let table = self.knowledge.types_with_batch(self.program, &self.batch);
                let parsed =
                    match c::parse(&c_source, &table, self.program.layout, Provenance::User) {
                        Ok(parsed) => parsed,
                        Err(err) => {
                            return Return::Defined(Err(CallError::Invalid(err.to_string())));
                        }
                    };
                if parsed.types.is_empty() {
                    return Return::Defined(Ok(Vec::new()));
                }
                let names: Vec<String> = parsed
                    .types
                    .iter()
                    .map(|(_, def)| def.name.clone())
                    .collect();
                let edits: Vec<TypeEdit> = parsed
                    .types
                    .into_iter()
                    .map(|(id, def)| TypeEdit::Set(id, def))
                    .collect();
                match self
                    .knowledge
                    .batch_types(&mut self.batch, self.program, &edits)
                {
                    Ok(()) => Return::Defined(Ok(names)),
                    Err(err) => Return::Defined(Err(CallError::Invalid(err))),
                }
            }
            Call::RemoveType(name) => {
                if !self.has_permission(Permission::EditProject) {
                    return Return::Removed(Err(CallError::Denied(Permission::EditProject)));
                }
                let table = self.knowledge.types_with_batch(self.program, &self.batch);
                let Some(id) = table.by_name(&name) else {
                    return Return::Removed(Err(CallError::Invalid(format!(
                        "type `{name}` does not exist"
                    ))));
                };
                // Refuse removal if any classification (snapshot + batch) still uses this type.
                let classifications = match self
                    .knowledge
                    .classifications_with_batch(self.program, &self.batch)
                {
                    Ok(c) => c,
                    Err(err) => return Return::Removed(Err(CallError::Invalid(err))),
                };
                if classifications.iter().any(|entry| {
                    matches!(
                        entry.classification,
                        crate::knowledge::Classification::Data(
                            kirin_core::data::DataType::Typed { id: used,.. }
                        ) if used == id
                    )
                }) {
                    return Return::Removed(Err(CallError::Invalid(format!(
                        "type `{name}` is still used by classified data"
                    ))));
                }
                // Refuse removal if any function signature (snapshot + batch) still uses this type.
                for (start, _) in self.knowledge.signatures(self.program) {
                    let loc = self.program.location(start);
                    if let Some(sig) = self.knowledge.signature_with_batch(&loc, &self.batch)
                        && crate::knowledge::signatures::named_types(&TypeExpr::Function(Box::new(
                            sig,
                        )))
                        .contains(&id)
                    {
                        return Return::Removed(Err(CallError::Invalid(format!(
                            "type `{name}` is still used by a function signature"
                        ))));
                    }
                }
                for (addr, present) in self.batch.staged_addresses_for_property(
                    &self.program.image,
                    &self.program.address_space,
                    "analysis.signature",
                ) {
                    if !present {
                        continue;
                    }
                    let loc = self.program.location(addr);
                    if let Some(sig) = self.knowledge.signature_with_batch(&loc, &self.batch)
                        && crate::knowledge::signatures::named_types(&TypeExpr::Function(Box::new(
                            sig,
                        )))
                        .contains(&id)
                    {
                        return Return::Removed(Err(CallError::Invalid(format!(
                            "type `{name}` is still used by a function signature"
                        ))));
                    }
                }
                match self.knowledge.batch_types(
                    &mut self.batch,
                    self.program,
                    &[TypeEdit::Remove(id)],
                ) {
                    Ok(()) => Return::Removed(Ok(())),
                    Err(err) => Return::Removed(Err(CallError::Invalid(err))),
                }
            }
        }
    }
}

fn proto_kind(kind: &CoreTypeKind) -> TypeKind {
    match kind {
        CoreTypeKind::Struct { .. } => TypeKind::Struct,
        CoreTypeKind::Union { .. } => TypeKind::Union,
        CoreTypeKind::Enum { .. } => TypeKind::Enum,
        CoreTypeKind::Typedef(_) | CoreTypeKind::Opaque { .. } => TypeKind::Typedef,
        CoreTypeKind::Function(_) => TypeKind::Function,
    }
}

fn proto_definition(
    table: &TypeTable,
    id: TypeId,
    def: &TypeDef,
    layout: kirin_core::data::DataLayout,
) -> TypeDefinition {
    let map_fields = |fields: &[kirin_core::types::Field]| -> Vec<StructField> {
        fields
            .iter()
            .map(|f| StructField {
                name: f.name.clone(),
                offset: f.offset,
                size: table.size_of(&f.ty, layout).ok(),
                type_name: table.declare(&f.ty, "", Spelling::C),
                comment: f.comment.clone(),
            })
            .collect()
    };
    let body = match &def.kind {
        CoreTypeKind::Struct { size, fields } => TypeBody::Struct(RecordBody {
            size: *size,
            fields: map_fields(fields),
        }),
        CoreTypeKind::Union { size, fields } => TypeBody::Union(RecordBody {
            size: *size,
            fields: map_fields(fields),
        }),
        CoreTypeKind::Enum {
            size,
            signed,
            flags,
            members,
        } => TypeBody::Enum(EnumBody {
            size: *size,
            signed: *signed,
            flags: *flags,
            members: members
                .iter()
                .map(|m| EnumMember {
                    name: m.name.clone(),
                    value: m.value,
                    comment: m.comment.clone(),
                })
                .collect(),
        }),
        CoreTypeKind::Typedef(expr) => TypeBody::Typedef(table.declare(expr, "", Spelling::C)),
        CoreTypeKind::Function(sig) => TypeBody::Function(table.declare(
            &TypeExpr::Function(Box::new(sig.clone())),
            &def.name,
            Spelling::C,
        )),
        CoreTypeKind::Opaque { .. } => TypeBody::Typedef(def.name.clone()),
    };
    TypeDefinition {
        name: def.name.clone(),
        size: table.def_size(id, layout).ok(),
        align: Some(table.align_of(&TypeExpr::Named(id), layout)),
        comment: def.comment.clone(),
        body,
        c_source: table.to_c(id, layout, false),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        knowledge::{
            Classification as KnowledgeClassification, FunctionEdit, Knowledge, Prototype,
            action::Action, types::TypeEdit,
        },
        references::Index,
    };
    use kirin_core::{
        data::{DataType as CoreDataType, Scalar as CoreScalar},
        program::Program,
    };
    use kirin_extension_protocol::{
        Call, Permission, Return as ProtoReturn,
        data::{
            Call as DataCall, Classification, DataType, Return as DataReturn, Scalar, TypedData,
        },
        functions::{Call as FnCall, Return as FnReturn},
        types::{Call as TypeCall, Return as TypeReturn, TypeBody},
    };
    use std::collections::BTreeMap;

    struct TempDir(std::path::PathBuf);
    impl TempDir {
        fn new(label: &str) -> Self {
            let unique = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let path = std::env::temp_dir().join(format!(
                "kirin-rfc0013-test-{label}-{}-{unique}",
                std::process::id()
            ));
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }
        fn path(&self) -> &std::path::Path {
            &self.0
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn fixtures(label: &str) -> (Program, Index, Knowledge, TempDir) {
        let dir = TempDir::new(label);
        let program = kirin_core::program::sample();
        let references = Index::new(&program);
        let knowledge = Knowledge::load_at(&program, None, dir.path().join("test.kirin")).unwrap();
        (program, references, knowledge, dir)
    }

    fn edit_session<'a>(
        program: &'a Program,
        references: &'a Index,
        knowledge: &'a Knowledge,
        dir: &TempDir,
    ) -> Session<'a> {
        Session::new(
            program,
            references,
            knowledge,
            "test.rfc0013",
            &[Permission::EditProject],
            &[Permission::EditProject],
            BTreeMap::new(),
            dir.path(),
        )
    }

    #[test]
    fn define_inspect_compose_commit_and_undo_atomically() {
        let (program, references, knowledge, dir) = fixtures("compose");
        let base_rev = knowledge.revision();
        let batch = {
            let mut session = edit_session(&program, &references, &knowledge, &dir);

            // 1. Define a struct, an enum, and a typedef in one C source block.
            let c_src = r#"
                struct VTable {
                    void *dtor;
                    void *run;
                };
                enum Mode {
                    MODE_IDLE = 0,
                    MODE_ACTIVE = 1,
                };
                typedef struct VTable *VTablePtr;
            "#;
            let defined = match session.answer(Call::Types(TypeCall::DefineTypes(c_src.into()))) {
                ProtoReturn::Types(TypeReturn::Defined(Ok(names))) => names,
                other => panic!("expected Defined(Ok), got {other:?}"),
            };
            assert!(defined.contains(&"VTable".to_string()));
            assert!(defined.contains(&"Mode".to_string()));
            assert!(defined.contains(&"VTablePtr".to_string()));

            // 2. Inspect structured TypeBody for struct and enum via batch-over-snapshot read.
            let vtable = match session.answer(Call::Types(TypeCall::GetType("VTable".into()))) {
                ProtoReturn::Types(TypeReturn::Type(Some(def))) => def,
                other => panic!("expected VTable def, got {other:?}"),
            };
            assert_eq!(vtable.size, Some(16));
            match &vtable.body {
                TypeBody::Struct(rec) => {
                    assert_eq!(rec.fields.len(), 2);
                    assert_eq!(rec.fields[0].name, "dtor");
                    assert_eq!(rec.fields[0].offset, 0);
                    assert_eq!(rec.fields[1].name, "run");
                    assert_eq!(rec.fields[1].offset, 8);
                }
                other => panic!("expected Struct body, got {other:?}"),
            }

            let mode = match session.answer(Call::Types(TypeCall::GetType("Mode".into()))) {
                ProtoReturn::Types(TypeReturn::Type(Some(def))) => def,
                other => panic!("expected Mode def, got {other:?}"),
            };
            match &mode.body {
                TypeBody::Enum(en) => {
                    assert_eq!(en.members.len(), 2);
                    assert_eq!(en.members[0].name, "MODE_IDLE");
                    assert_eq!(en.members[0].value, 0);
                    assert_eq!(en.members[1].name, "MODE_ACTIVE");
                    assert_eq!(en.members[1].value, 1);
                }
                other => panic!("expected Enum body, got {other:?}"),
            }

            // Paging over types lists all three.
            let items = match session.answer(Call::Types(TypeCall::Types {
                after: String::new(),
                limit: 10,
            })) {
                ProtoReturn::Types(TypeReturn::Types(items)) => items,
                other => panic!("expected Types list, got {other:?}"),
            };
            let listed_names: Vec<&str> = items.iter().map(|t| t.name.as_str()).collect();
            assert!(listed_names.contains(&"VTable"));
            assert!(listed_names.contains(&"Mode"));
            assert!(listed_names.contains(&"VTablePtr"));

            // 3. Classify 0x2000 as the newly staged VTable struct via data::DefineData.
            let span = match session.answer(Call::Data(DataCall::DefineData {
                address: 0x2000,
                kind: DataType::Typed(TypedData {
                    type_name: "VTable".into(),
                    count: 1,
                }),
            })) {
                ProtoReturn::Data(DataReturn::Defined(Ok(span))) => span,
                other => panic!("expected Defined(Ok), got {other:?}"),
            };
            assert_eq!(span, 0x2000..0x2010);

            // Read classification back within the same run.
            let at = match session.answer(Call::Data(DataCall::ClassificationAt(0x2008))) {
                ProtoReturn::Data(DataReturn::Classification(Some(item))) => item,
                other => panic!("expected Classification(Some), got {other:?}"),
            };
            assert_eq!(at.range, 0x2000..0x2010);
            assert_eq!(
                at.kind,
                Classification::Data(DataType::Typed(TypedData {
                    type_name: "VTable".into(),
                    count: 1,
                }))
            );

            // 4. Create a function at 0x1060..0x1070, set a signature referencing VTable, and mark noreturn.
            assert_eq!(
                session.answer(Call::Functions(FnCall::CreateFunction {
                    entry: 0x1060,
                    end: Some(0x1070),
                    name: Some("Foo_run".into()),
                })),
                ProtoReturn::Functions(FnReturn::Edited(Ok(())))
            );
            assert_eq!(
                session.answer(Call::Functions(FnCall::SetSignature {
                    entry: 0x1060,
                    prototype: "void Foo_run(struct VTable *vt)".into(),
                })),
                ProtoReturn::Functions(FnReturn::Edited(Ok(())))
            );
            assert_eq!(
                session.answer(Call::Functions(FnCall::SetNoreturn {
                    entry: 0x1060,
                    noreturn: true,
                })),
                ProtoReturn::Functions(FnReturn::Edited(Ok(())))
            );

            // Read back function, signature, noreturn, and blocks in the same run.
            let func = match session.answer(Call::Functions(FnCall::FunctionAt(0x1064))) {
                ProtoReturn::Functions(FnReturn::Function(Some(f))) => f,
                other => panic!("expected Function(Some), got {other:?}"),
            };
            assert_eq!(func.entry, 0x1060);
            assert_eq!(func.name, "Foo_run");
            assert_eq!(func.extent, 0x1060..0x1070);
            assert!(func.noreturn);

            let sig = match session.answer(Call::Functions(FnCall::Signature(0x1060))) {
                ProtoReturn::Functions(FnReturn::Signature(Some(s))) => s,
                other => panic!("expected Signature(Some), got {other:?}"),
            };
            assert!(
                sig.contains("VTable"),
                "signature should reference VTable: {sig}"
            );

            assert_eq!(
                session.answer(Call::Functions(FnCall::IsNoreturn(0x1060))),
                ProtoReturn::Functions(FnReturn::IsNoreturn(Some(true)))
            );
            assert_eq!(
                session.answer(Call::Functions(FnCall::FunctionBlocks(0x1060))),
                ProtoReturn::Functions(
                    FnReturn::Blocks(std::iter::once(0x1060..0x1070).collect(),)
                )
            );

            // 5. Removing VTable while referenced must fail.
            assert!(matches!(
                session.answer(Call::Types(TypeCall::RemoveType("VTable".into()))),
                ProtoReturn::Types(TypeReturn::Removed(Err(CallError::Invalid(_))))
            ));

            session.into_staged().0
        };

        // 6. Commit atomically as one undo step.
        let knowledge = knowledge
            .commit_batch_merging(
                base_rev,
                Action::RunExtension {
                    extension: "test.rfc0013".into(),
                    command: "RFC 0013 test".into(),
                },
                batch,
            )
            .expect("commit_batch_merging should succeed");

        // Verify persisted state in knowledge.
        assert!(knowledge.types(&program).by_name("VTable").is_some());
        assert_eq!(knowledge.classifications(&program).unwrap().len(), 1);
        assert!(
            knowledge
                .function_edits(&program)
                .unwrap()
                .contains_key(&0x1060)
        );
        assert!(knowledge.signature(&program.location(0x1060)).is_some());

        // 7. Single undo reverts everything atomically.
        let knowledge = knowledge
            .undo(knowledge.revision())
            .expect("undo should succeed");
        assert!(knowledge.types(&program).by_name("VTable").is_none());
        assert!(knowledge.classifications(&program).unwrap().is_empty());
        assert!(
            !knowledge
                .function_edits(&program)
                .unwrap()
                .contains_key(&0x1060)
        );
        assert!(knowledge.signature(&program.location(0x1060)).is_none());
    }

    #[test]
    fn remove_type_succeeds_once_references_cleared() {
        let (program, references, knowledge, dir) = fixtures("remove");
        let mut session = edit_session(&program, &references, &knowledge, &dir);

        assert!(matches!(
            session.answer(Call::Types(TypeCall::DefineTypes(
                "struct Pair { int a; int b; };".into(),
            ))),
            ProtoReturn::Types(TypeReturn::Defined(Ok(_)))
        ));
        assert!(matches!(
            session.answer(Call::Data(DataCall::DefineData {
                address: 0x2000,
                kind: DataType::Typed(TypedData {
                    type_name: "Pair".into(),
                    count: 1,
                }),
            })),
            ProtoReturn::Data(DataReturn::Defined(Ok(_)))
        ));

        // Still referenced by classified data -> refused.
        assert!(matches!(
            session.answer(Call::Types(TypeCall::RemoveType("Pair".into()))),
            ProtoReturn::Types(TypeReturn::Removed(Err(CallError::Invalid(_))))
        ));

        // Undefine the range -> reference cleared -> RemoveType succeeds.
        assert_eq!(
            session.answer(Call::Data(DataCall::Classify {
                range: 0x2000..0x2008,
                kind: Classification::Undefined,
            })),
            ProtoReturn::Data(DataReturn::Classified(Ok(())))
        );
        assert_eq!(
            session.answer(Call::Types(TypeCall::RemoveType("Pair".into()))),
            ProtoReturn::Types(TypeReturn::Removed(Ok(())))
        );
        assert_eq!(
            session.answer(Call::Types(TypeCall::GetType("Pair".into()))),
            ProtoReturn::Types(TypeReturn::Type(None))
        );
    }

    #[test]
    fn permission_and_size_caps_enforced() {
        let (program, references, knowledge, dir) = fixtures("perms");
        let mut readonly = Session::new(
            &program,
            &references,
            &knowledge,
            "test.readonly",
            &[Permission::EditProject],
            &[], // declared but not granted
            BTreeMap::new(),
            dir.path(),
        );

        assert_eq!(
            readonly.answer(Call::Types(TypeCall::DefineTypes(
                "struct S { int x; };".into(),
            ))),
            ProtoReturn::Types(TypeReturn::Defined(Err(CallError::Denied(
                Permission::EditProject
            ))))
        );
        assert_eq!(
            readonly.answer(Call::Types(TypeCall::RemoveType("S".into()))),
            ProtoReturn::Types(TypeReturn::Removed(Err(CallError::Denied(
                Permission::EditProject
            ))))
        );
        assert_eq!(
            readonly.answer(Call::Data(DataCall::Classify {
                range: 0x2000..0x2004,
                kind: Classification::Data(DataType::Scalar(Scalar::U32)),
            })),
            ProtoReturn::Data(DataReturn::Classified(Err(CallError::Denied(
                Permission::EditProject
            ))))
        );
        assert_eq!(
            readonly.answer(Call::Data(DataCall::DefineData {
                address: 0x2000,
                kind: DataType::Scalar(Scalar::U32),
            })),
            ProtoReturn::Data(DataReturn::Defined(Err(CallError::Denied(
                Permission::EditProject
            ))))
        );
        assert_eq!(
            readonly.answer(Call::Functions(FnCall::CreateFunction {
                entry: 0x1060,
                end: Some(0x1070),
                name: None,
            })),
            ProtoReturn::Functions(FnReturn::Edited(Err(CallError::Denied(
                Permission::EditProject
            ))))
        );
        assert_eq!(
            readonly.answer(Call::Functions(FnCall::DeleteFunction(0x1040))),
            ProtoReturn::Functions(FnReturn::Edited(Err(CallError::Denied(
                Permission::EditProject
            ))))
        );
        assert_eq!(
            readonly.answer(Call::Functions(FnCall::SetSignature {
                entry: 0x1000,
                prototype: "int main(void)".into(),
            })),
            ProtoReturn::Functions(FnReturn::Edited(Err(CallError::Denied(
                Permission::EditProject
            ))))
        );
        assert_eq!(
            readonly.answer(Call::Functions(FnCall::SetNoreturn {
                entry: 0x1000,
                noreturn: true,
            })),
            ProtoReturn::Functions(FnReturn::Edited(Err(CallError::Denied(
                Permission::EditProject
            ))))
        );

        // Oversized C source rejected even with permission.
        let mut writable = edit_session(&program, &references, &knowledge, &dir);
        let huge = " ".repeat(MAX_TYPE_SOURCE_BYTES + 1);
        assert!(matches!(
            writable.answer(Call::Types(TypeCall::DefineTypes(huge))),
            ProtoReturn::Types(TypeReturn::Defined(Err(CallError::Invalid(_))))
        ));
    }

    #[test]
    fn structural_conflicts_reject_stale_batches() {
        // 1. Concurrent classification overlap.
        {
            let (program, references, knowledge, dir) = fixtures("conflict-data");
            let base_rev = knowledge.revision();
            let batch = {
                let mut session = edit_session(&program, &references, &knowledge, &dir);
                assert!(matches!(
                    session.answer(Call::Data(DataCall::Classify {
                        range: 0x2000..0x2010,
                        kind: Classification::Data(DataType::Scalar(Scalar::U32)),
                    })),
                    ProtoReturn::Data(DataReturn::Classified(Ok(())))
                ));
                session.into_staged().0
            };
            // Concurrent edit overlaps 0x2004..0x2008.
            let knowledge = knowledge
                .classify(
                    base_rev,
                    &program,
                    0x2004..0x2008,
                    Some(KnowledgeClassification::Data(CoreDataType::Scalar(
                        CoreScalar::Unsigned(4),
                    ))),
                )
                .unwrap();
            assert!(
                knowledge
                    .commit_batch_merging(
                        base_rev,
                        Action::RunExtension {
                            extension: "test.rfc0013".into(),
                            command: "stale data".into()
                        },
                        batch,
                    )
                    .is_err(),
                "overlapping concurrent classification must fail commit"
            );
        }

        // 2. Concurrent function overlap.
        {
            let (program, references, knowledge, dir) = fixtures("conflict-fn");
            let base_rev = knowledge.revision();
            let batch = {
                let mut session = edit_session(&program, &references, &knowledge, &dir);
                assert_eq!(
                    session.answer(Call::Functions(FnCall::CreateFunction {
                        entry: 0x1060,
                        end: Some(0x1070),
                        name: Some("ext_fn".into()),
                    })),
                    ProtoReturn::Functions(FnReturn::Edited(Ok(())))
                );
                session.into_staged().0
            };
            // Concurrent edit creates an overlapping function at 0x1064..0x106c.
            let knowledge = knowledge
                .edit_function(
                    base_rev,
                    &program,
                    0x1064,
                    Some(FunctionEdit {
                        deleted: false,
                        end: Some(0x106c),
                        isa: None,
                        noreturn: Some(false),
                    }),
                    Prototype::default(),
                    &[],
                )
                .unwrap();
            assert!(
                knowledge
                    .commit_batch_merging(
                        base_rev,
                        Action::RunExtension {
                            extension: "test.rfc0013".into(),
                            command: "stale fn".into()
                        },
                        batch,
                    )
                    .is_err(),
                "overlapping concurrent function must fail commit"
            );
        }

        // 3. Concurrent deletion of a referenced user type.
        {
            let (program, references, knowledge, dir) = fixtures("conflict-type");
            let parsed = crate::types::c::parse(
                "struct Widget { int x; };",
                knowledge.types(&program).as_ref(),
                program.layout,
                kirin_core::types::Provenance::User,
            )
            .unwrap();
            let (widget_id, widget_def) = parsed.types.into_iter().next().unwrap();
            let knowledge = knowledge
                .edit_types(
                    knowledge.revision(),
                    &program,
                    Action::CreateType {
                        name: "Widget".into(),
                    },
                    &[TypeEdit::Set(widget_id, widget_def)],
                )
                .unwrap();

            let base_rev = knowledge.revision();
            let batch = {
                let mut session = edit_session(&program, &references, &knowledge, &dir);
                assert!(matches!(
                    session.answer(Call::Data(DataCall::DefineData {
                        address: 0x2010,
                        kind: DataType::Typed(TypedData {
                            type_name: "Widget".into(),
                            count: 1,
                        }),
                    })),
                    ProtoReturn::Data(DataReturn::Defined(Ok(_)))
                ));
                session.into_staged().0
            };

            // Concurrent edit deletes Widget before the extension batch commits.
            let knowledge = knowledge
                .edit_types(
                    base_rev,
                    &program,
                    Action::DeleteType {
                        name: "Widget".into(),
                        untyped: 0,
                    },
                    &[TypeEdit::Remove(widget_id)],
                )
                .unwrap();
            assert!(
                knowledge
                    .commit_batch_merging(
                        base_rev,
                        Action::RunExtension {
                            extension: "test.rfc0013".into(),
                            command: "dangling type".into()
                        },
                        batch,
                    )
                    .is_err(),
                "dangling user type reference must fail commit"
            );
        }
    }
}
