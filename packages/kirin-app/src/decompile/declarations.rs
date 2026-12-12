//! Editable declarations in decompiled C.
//!
//! The user can edit the declarations in decompiled C as draft regions.
//!
//! The function prototype and each local declaration can be edited as text in the decompiler. One
//! edit can change types and names together, and saving it makes one change.
//!
//! The edited text is split with the parser of the output language, which needs no type knowledge.
//! A variable whose type exists only in the engine (`struct_2 *v1`) can therefore still be renamed.
//! The type text is parsed as a Kirin type only if it changed.

use super::fields::LocalField;
use crate::types::c;
use kirin_core::{
    data::DataLayout,
    decompiler::DecompilerOutput,
    types::{Signature, TypeExpr, TypeTable},
};
use std::ops::Range;
use tree_sitter::Node;

/// Editable declaration in the code of a decompiler result.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Region {
    /// If true, the region is the function prototype rather than a local declaration.
    pub prototype: bool,

    /// Byte range from the first type word to the end of the declarator. The `;` is not included.
    pub range: Range<usize>,

    /// Byte ranges of the names in the region. The ranges follow the order of the names.
    ///
    /// For a prototype, the names are the function name and then each parameter name. For a local,
    /// the name is its variable name. Unnamed parameters are `None`.
    pub names: Vec<Option<Range<usize>>>,

    /// Local variable of each entry of `names`. It is `None` where the name is not a local.
    pub fields: Vec<Option<LocalField>>,
}

/// Changes that are made when an edited declaration region is saved.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Plan {
    /// New function name. It is `None` unless the prototype renames the function.
    pub function_name: Option<String>,

    /// New signature. It is `None` unless the types of the prototype changed.
    ///
    /// Parameters that are locals have empty names, because their names are saved as local names.
    pub signature: Option<Signature>,

    /// Local and its new type. It is `None` unless a local declaration changed the type.
    pub retype: Option<(LocalField, TypeExpr)>,

    /// Locals that the edit renames and their new names.
    pub renames: Vec<(LocalField, String)>,
}

impl Plan {
    /// Returns `true` if the plan changes nothing.
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

/// Returns the editable declarations of a C result.
///
/// The regions are sorted by position. They are the prototype and every local that is declared
/// alone on a single line. `long v1;` has a region, but `int a, b;` and `int a = 0;` do not. Other
/// languages have no regions.
pub fn regions(result: &DecompilerOutput) -> Vec<Region> {
    if result.language != "c" {
        return Vec::new();
    }

    let Ok(tree) = super::syntax::parse(result) else {
        return Vec::new();
    };
    let Ok(function) = super::syntax::function(result, &tree) else {
        return Vec::new();
    };
    let fields = super::fields::local_fields(result).unwrap_or_default();
    let field_at = |range: &Range<usize>| fields.iter().find(|f| f.range == *range).cloned();
    let one_line = |range: &Range<usize>| !result.code[range.clone()].contains('\n');
    let mut regions = Vec::new();

    if let (Some(declarator), Ok(name)) = (
        function.child_by_field_name("declarator"),
        super::labels::declaration_name(result),
    ) && let Some(parameters) = function_declarator(declarator)
        .and_then(|declarator| declarator.child_by_field_name("parameters"))
    {
        let range = function.start_byte()..declarator.end_byte();
        let mut names = vec![Some(name)];
        names.extend(
            parameter_names(parameters)
                .into_iter()
                .map(|n| n.map(|n| n.byte_range())),
        );
        if one_line(&range) {
            regions.push(Region {
                prototype: true,
                fields: names
                    .iter()
                    .enumerate()
                    .map(|(i, n)| n.as_ref().filter(|_| i > 0).and_then(field_at))
                    .collect(),
                names,
                range,
            });
        }
    }

    let Some(body) = function.child_by_field_name("body") else {
        return regions;
    };
    let mut pending = vec![body];

    while let Some(node) = pending.pop() {
        let mut cursor = node.walk();
        pending.extend(node.named_children(&mut cursor));
        if node.kind() != "declaration" {
            continue;
        }
        let mut cursor = node.walk();
        let declarators: Vec<_> = node
            .children_by_field_name("declarator", &mut cursor)
            .collect();
        let [declarator] = declarators[..] else {
            continue;
        };
        if declarator.kind() == "init_declarator" {
            continue;
        }
        let Some(name) = super::syntax::c_identifier(declarator) else {
            continue;
        };
        let range = node.start_byte()..declarator.end_byte();
        let name = name.byte_range();
        let Some(field) = field_at(&name) else {
            continue;
        };
        if one_line(&range) {
            regions.push(Region {
                prototype: false,
                range,
                names: vec![Some(name)],
                fields: vec![Some(field)],
            });
        }
    }

    regions.sort_by_key(|region| region.range.start);

    regions
}

fn function_declarator(mut node: Node<'_>) -> Option<Node<'_>> {
    while node.kind() != "function_declarator" {
        node = node.child_by_field_name("declarator")?;
    }
    Some(node)
}

fn parameter_names(parameters: Node<'_>) -> Vec<Option<Node<'_>>> {
    let mut cursor = parameters.walk();
    parameters
        .named_children(&mut cursor)
        .filter(|p| p.kind() == "parameter_declaration")
        .map(|p| {
            p.child_by_field_name("declarator")
                .and_then(super::syntax::c_identifier)
        })
        .collect()
}

// Parses the names in edited region text. The result has the same layout as `Region::names`.
fn names_in(
    text: &str,
    prototype: bool,
    function: &str,
) -> Result<Vec<Option<Range<usize>>>, String> {
    let example = if prototype {
        "Write a prototype, such as long walk(struct Node *list)"
    } else {
        "Write a declaration, such as struct Node *list"
    };

    // A function label need not be a C identifier (e.g. `read_line.part.0`).
    let source = format!("{};", super::syntax::project_c_names(text, [function]));
    let mut parser = tree_sitter::Parser::new();
    parser
        .set_language(&tree_sitter_c::LANGUAGE.into())
        .map_err(|_| "Output parser unavailable".to_owned())?;
    let tree = parser.parse(&source, None).ok_or(example)?;
    let root = tree.root_node();
    let declaration = root
        .named_child(0)
        .filter(|node| node.kind() == "declaration" && root.named_child_count() == 1)
        .filter(|_| !root.has_error())
        .ok_or(example)?;
    let mut cursor = declaration.walk();
    let declarators: Vec<_> = declaration
        .children_by_field_name("declarator", &mut cursor)
        .collect();
    let [declarator] = declarators[..] else {
        return Err(example.into());
    };
    if declarator.kind() == "init_declarator" {
        return Err(example.into());
    }
    let name = super::syntax::c_identifier(declarator).ok_or(example)?;
    let mut names = vec![Some(name.byte_range())];
    let function = function_declarator(declarator);

    match (prototype, function) {
        (true, Some(function)) => {
            let parameters = function.child_by_field_name("parameters").ok_or(example)?;
            names.extend(
                parameter_names(parameters)
                    .into_iter()
                    .map(|n| n.map(|n| n.byte_range())),
            );
        }
        (false, None) => {}
        _ => return Err(example.into()),
    }
    Ok(names)
}

// Collapses spacing that C does not need, so that `char*p` matches `char *p`.
fn normalize(text: &str) -> String {
    let word = |c: char| c.is_alphanumeric() || c == '_';
    let mut out = String::with_capacity(text.len());
    let mut space = false;

    for c in text.chars() {
        if c.is_whitespace() {
            space = true;
            continue;
        }
        if space && out.chars().last().is_some_and(word) && word(c) {
            out.push(' ');
        }
        space = false;
        out.push(c);
    }
    out
}

/// Computes the changes that saving `text` in place of `region` in `result` would make.
///
/// # Errors
///
/// Returns a user-facing message in these cases:
///
/// - `text` is not a single declaration of the right kind.
/// - The types in `text` cannot be parsed.
/// - The region is no longer in `result`.
pub fn plan(
    result: &DecompilerOutput,
    region: &Region,
    text: &str,
    table: &TypeTable,
    layout: DataLayout,
) -> Result<Plan, String> {
    let original = result
        .code
        .get(region.range.clone())
        .ok_or("The declaration is no longer in this result")?;
    let names = names_in(text, region.prototype, &result.name)?;
    let name = |range: &Range<usize>| text[range.clone()].to_owned();
    let mut plan = Plan::default();

    for (index, (old, new)) in region.names.iter().zip(&names).enumerate() {
        let (Some(old), Some(new)) = (old, new) else {
            continue;
        };
        let (old, new) = (&result.code[old.clone()], name(new));
        if old == new {
            continue;
        }
        if region.prototype && index == 0 {
            plan.function_name = Some(new);
        } else if let Some(Some(field)) = region.fields.get(index) {
            plan.renames.push((field.clone(), new));
        }
    }

    // The types are unchanged if the original text with the new names substituted is the same as
    // the edited text.
    let same_shape = names.len() == region.names.len()
        && names
            .iter()
            .zip(&region.names)
            .all(|(a, b)| a.is_some() == b.is_some());
    let unchanged = same_shape && {
        let mut renamed = original.to_owned();

        for (old, new) in region.names.iter().zip(&names).rev() {
            if let (Some(old), Some(new)) = (old, new) {
                let old = old.start - region.range.start..old.end - region.range.start;
                renamed.replace_range(old, &text[new.clone()]);
            }
        }
        normalize(&renamed) == normalize(text)
    };
    if unchanged {
        return Ok(plan);
    }
    if region.prototype {
        // The function name might not be a C identifier, so a stand-in is parsed in its place.
        let function = names[0].clone().ok_or("The function needs a name")?;
        let mut stand_in = text.to_owned();
        stand_in.replace_range(function, "__kirin_function");
        let (_, ty) = c::parse_declaration(&stand_in, table, layout)?;
        let TypeExpr::Function(mut signature) = ty else {
            return Err("Write a prototype, such as long walk(struct Node *list)".into());
        };

        // Names of parameters that are locals are saved as local names, so each name is
        // stored in one place.
        for (index, parameter) in signature.params.iter_mut().enumerate() {
            if region.fields.get(index + 1).is_some_and(Option::is_some) {
                parameter.name.clear();
            }
        }
        plan.signature = Some(*signature);
    } else {
        let field = region.fields[0]
            .clone()
            .ok_or("This variable cannot be retyped")?;
        let (_, ty) = c::parse_declaration(text, table, layout)?;
        plan.retype = Some((field, ty));
    }
    Ok(plan)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kirin_core::{decompiler::Variable, program::sample};

    const LP64: DataLayout = DataLayout {
        pointer_bytes: 8,
        big_endian: false,
    };

    fn variable(name: &str, arg: Option<u64>) -> Variable {
        Variable {
            ty: None,
            name: name.into(),
            kind: if arg.is_some() { "arg" } else { "register" }.into(),
            arg_index: arg,
            stack_offset: None,
            size: 8,
            line_numbers: vec![],
            addresses: vec![0x1000],
        }
    }

    fn result() -> DecompilerOutput {
        crate::decompile::fixtures::c_tokens(DecompilerOutput {
            tokens: Vec::new(),
            rejected: Vec::new(),
            types: Vec::new(),
            body: Vec::new(),
            identifiers: Default::default(),
            function: sample().location(0x1000),
            revision: 0,
            name: "walk".into(),
            language: "c".into(),
            code: "long walk(struct_2 *a0, int a1)\n{\n  long v1; // rax\n  int i = 0;\n\n  v1 = a1;\n  return v1;\n}\n".into(),
            mappings: vec![],
            warnings: vec![],
            comments: vec![],
            variables: vec![
                variable("a0", Some(0)),
                variable("a1", Some(1)),
                variable("v1", None),
                variable("i", None),
            ],
        })
    }

    fn edit(result: &DecompilerOutput, region: &Region, text: &str) -> Result<Plan, String> {
        plan(result, region, text, &TypeTable::default(), LP64)
    }

    #[test]
    fn prototypes_and_lone_declarations_are_regions() {
        let result = result();
        let regions = regions(&result);
        let texts: Vec<_> = regions
            .iter()
            .map(|r| &result.code[r.range.clone()])
            .collect();
        // `int i = 0` has an initializer, so it gets no region.
        assert_eq!(texts, ["long walk(struct_2 *a0, int a1)", "long v1"]);
        assert_eq!(regions[0].names.len(), 3);
        assert!(regions[0].fields[0].is_none());
        assert!(regions[0].fields[1].is_some() && regions[1].fields[0].is_some());
    }

    #[test]
    fn renames_alone_need_no_type_knowledge() {
        let result = result();
        let regions = regions(&result);

        // `struct_2` exists only in the engine, but renaming still works.
        let plan = edit(
            &result,
            &regions[0],
            "long  walk_list(struct_2* list, int a1)",
        )
        .unwrap();
        assert_eq!(plan.function_name.as_deref(), Some("walk_list"));
        assert_eq!(plan.renames.len(), 1);
        assert_eq!(plan.renames[0].1, "list");
        assert!(plan.signature.is_none());
        let plan = edit(&result, &regions[1], "long count").unwrap();
        assert_eq!(plan.renames[0].1, "count");
        assert!(plan.retype.is_none());
        assert!(edit(&result, &regions[1], "long v1").unwrap().is_empty());
    }

    #[test]
    fn type_changes_compose_with_renames() {
        let result = result();
        let regions = regions(&result);
        let plan = edit(&result, &regions[1], "u32 *count").unwrap();
        assert_eq!(plan.renames[0].1, "count");
        let (_, ty) = plan.retype.unwrap();
        assert!(matches!(ty, TypeExpr::Pointer(_)));
        let plan = edit(
            &result,
            &regions[0],
            "int walk(char *list, int a1, u8 flags)",
        )
        .unwrap();
        let signature = plan.signature.unwrap();
        assert_eq!(signature.params.len(), 3);

        // Existing parameters have their names saved as local names. A new one has no variable,
        // so its name is saved in the signature.
        assert_eq!(signature.params[0].name, "");
        assert_eq!(signature.params[2].name, "flags");
        assert_eq!(plan.renames[0].1, "list");
        assert!(edit(&result, &regions[1], "u32 a, b").is_err());
        assert!(edit(&result, &regions[1], "nonsense type here").is_err());
        assert!(edit(&result, &regions[0], "long v1").is_err());
    }
}
