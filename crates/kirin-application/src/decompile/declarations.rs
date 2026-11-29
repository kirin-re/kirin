//! Declarations as draft regions: the function's prototype and each local's
//! declaration can be edited as text in the decompiler, types and names
//! together, and saved as one change.
//!
//! The edited text is split with the output-language parser, which needs no
//! type knowledge, so renaming a variable whose type only the engine knows
//! (`struct_2 *v1`) still works. Only when the type text itself changed is it
//! parsed as a Kirin type.
use super::fields::LocalField;
use crate::types::c;
use kirin_domain::{
    data::DataLayout,
    decompiler::DecompilerOutput,
    types::{Signature, TypeExpr, TypeTable},
};
use std::ops::Range;
use tree_sitter::Node;

/// An editable declaration in a result's text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Region {
    /// The prototype, rather than a local's declaration.
    pub prototype: bool,
    /// From the first type word to the end of the declarator, excluding `;`.
    pub range: Range<usize>,
    /// The names in it, in order: the function's then each parameter's for a
    /// prototype, the variable's for a local. `None` for an unnamed parameter.
    pub names: Vec<Option<Range<usize>>>,
    /// The local each name is, where it is one, aligned with `names`.
    pub fields: Vec<Option<LocalField>>,
}

/// What an edited region changes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Plan {
    pub function_name: Option<String>,
    pub signature: Option<Signature>,
    pub retype: Option<(LocalField, TypeExpr)>,
    pub renames: Vec<(LocalField, String)>,
}

impl Plan {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

/// The editable declarations of a C result: its prototype and every local
/// declared alone on one line (`long v1;`, not `int a, b;` or `int a = 0;`).
pub fn regions(result: &DecompilerOutput) -> Vec<Region> {
    if result.language != "c" {
        return Vec::new();
    }
    let Ok(tree) = super::syntax::parse(result, []) else {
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

/// The names of an edited region's text, as `Region::names` has them.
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
    // A function label need not be a C identifier (`read_line.part.0`).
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

/// Collapse spacing that C does not need, so `char*p` matches `char *p`.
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

/// What saving `text` in place of `region` of `result` changes.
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
    // The types are unchanged when the original with the new names in place
    // reads the same as the text.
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
        // The function's own name may not be a C identifier; parse with a
        // stand-in.
        let function = names[0].clone().ok_or("The function needs a name")?;
        let mut stand_in = text.to_owned();
        stand_in.replace_range(function, "__kirin_function");
        let (_, ty) = c::parse_declaration(&stand_in, table, layout)?;
        let TypeExpr::Function(mut signature) = ty else {
            return Err("Write a prototype, such as long walk(struct Node *list)".into());
        };
        // Parameters that are variables keep their names as local names, so
        // one name has one home.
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
    use kirin_domain::{decompiler::Variable, program::sample};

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
        DecompilerOutput {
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
        }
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
        // `int i = 0` has an initializer and stays protected.
        assert_eq!(texts, ["long walk(struct_2 *a0, int a1)", "long v1"]);
        assert_eq!(regions[0].names.len(), 3);
        assert!(regions[0].fields[0].is_none());
        assert!(regions[0].fields[1].is_some() && regions[1].fields[0].is_some());
    }

    #[test]
    fn renames_alone_need_no_type_knowledge() {
        let result = result();
        let regions = regions(&result);
        // `struct_2` is only the engine's; renaming still works.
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
        // Existing parameters keep their names as local names; a new one
        // has no variable, so its name stays in the signature.
        assert_eq!(signature.params[0].name, "");
        assert_eq!(signature.params[2].name, "flags");
        assert_eq!(plan.renames[0].1, "list");
        assert!(edit(&result, &regions[1], "u32 a, b").is_err());
        assert!(edit(&result, &regions[1], "nonsense type here").is_err());
        assert!(edit(&result, &regions[0], "long v1").is_err());
    }
}
