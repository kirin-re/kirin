//! Shared declarative UI field and view-tree types for dialogs (RFC 0009) and panels (RFC 0011).

use serde::{Deserialize, Serialize};

/// Maximum number of nodes allowed in a panel [`ViewTree`] (RFC 0011).
pub const MAX_TREE_NODES: usize = 10_000;

/// Maximum nesting depth allowed in a panel [`ViewTree`] (RFC 0011).
pub const MAX_TREE_DEPTH: usize = 64;

/// One selectable option in a [`ChoiceField`] or [`SelectNode`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChoiceOption {
    pub value: String,
    pub label: String,
}

/// Single-line text field.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextField {
    pub initial: String,
    pub placeholder: Option<String>,
}

/// Integer number field with optional inclusive bounds.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NumberField {
    pub initial: i64,
    pub min: Option<i64>,
    pub max: Option<i64>,
}

/// Choice (select) field with an initial value and list of options.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChoiceField {
    pub initial: String,
    pub options: Vec<ChoiceOption>,
}

/// Input kind and initial value of a form [`Field`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum FieldKind {
    Text(TextField),
    Number(NumberField),
    Checkbox(bool),
    Choice(ChoiceField),
}

/// Declarative field shown in a dialog form.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Field {
    pub label: String,
    pub description: Option<String>,
    pub kind: FieldKind,
}

/// Submitted value of a form field, matching the order and kind of its [`Field`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum FieldValue {
    Text(String),
    Number(i64),
    Checkbox(bool),
    Choice(String),
}

//
// MARK: Panel View Trees (RFC 0011)
//

/// Visual emphasis of a [`TextNode`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TextStyle {
    Normal,
    Muted,
    Monospace,
    Error,
}

/// Visual emphasis of a [`ButtonNode`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ButtonStyle {
    Normal,
    Primary,
    Destructive,
}

/// Address link that navigates the active program view when clicked.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AddressLink {
    pub address: u64,
    pub label: Option<String>,
}

/// Column definition of a virtualized panel table.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableColumn {
    pub label: String,
    pub sortable: bool,
}

/// Sort order of a virtualized panel table.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableSort {
    pub column: u32,
    pub descending: bool,
}

/// One cell of a [`TableRow`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TableCell {
    Text(String),
    AddressLink(AddressLink),
}

/// One row returned by `panel-rows`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableRow {
    pub key: String,
    pub cells: Vec<TableCell>,
}

/// Virtualized table declaration in a [`ViewTree`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableNode {
    pub columns: Vec<TableColumn>,
    pub row_count: u32,
    pub sort: Option<TableSort>,
}

/// One expandable item in a [`TreeNode`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TreeItem {
    pub key: String,
    pub label: String,
    pub detail: Option<String>,
    pub address: Option<u64>,
    pub children: Vec<u32>,
}

/// Expandable tree widget represented as an indexed list of items and root indexes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TreeNode {
    pub roots: Vec<u32>,
    pub items: Vec<TreeItem>,
}

/// Text node with visual style.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextNode {
    pub text: String,
    pub style: TextStyle,
}

/// Button node that emits `PanelEvent::Button(key)`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ButtonNode {
    pub label: String,
    pub style: ButtonStyle,
    pub disabled: bool,
}

/// Text input node that emits `PanelEvent::TextChanged { key, value }`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextInputNode {
    pub label: Option<String>,
    pub value: String,
    pub placeholder: Option<String>,
}

/// Number input node that emits `PanelEvent::NumberChanged { key, value }`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NumberInputNode {
    pub label: Option<String>,
    pub value: i64,
    pub min: Option<i64>,
    pub max: Option<i64>,
}

/// Checkbox node that emits `PanelEvent::CheckboxChanged { key, checked }`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckboxNode {
    pub label: String,
    pub checked: bool,
}

/// Select input node that emits `PanelEvent::ChoiceChanged { key, value }`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SelectNode {
    pub label: Option<String>,
    pub value: String,
    pub options: Vec<ChoiceOption>,
}

/// Empty-state placeholder node.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EmptyStateNode {
    pub title: String,
    pub description: Option<String>,
}

/// Progress indicator node (`total == 0` renders an indeterminate indicator).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProgressNode {
    pub done: u64,
    pub total: u64,
    pub message: String,
}

/// Kind of one node in a [`ViewTree`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum NodeKind {
    Column(Vec<u32>),
    Row(Vec<u32>),
    Heading(String),
    Text(TextNode),
    AddressLink(AddressLink),
    Table(TableNode),
    Tree(TreeNode),
    Button(ButtonNode),
    TextField(TextInputNode),
    NumberField(NumberInputNode),
    CheckBox(CheckboxNode),
    Select(SelectNode),
    Code(String),
    EmptyState(EmptyStateNode),
    Progress(ProgressNode),
}

/// One node in a [`ViewTree`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ViewNode {
    pub key: Option<String>,
    pub kind: NodeKind,
}

/// Declarative view tree returned by a panel (RFC 0011).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ViewTree {
    pub root: u32,
    pub nodes: Vec<ViewNode>,
}

impl ViewTree {
    /// Validates that the tree is non-empty, acyclic, has valid indices, and stays within the
    /// RFC 0011 caps ([`MAX_TREE_NODES`] and [`MAX_TREE_DEPTH`]).
    ///
    /// # Errors
    ///
    /// Returns a human-readable reason if the tree is malformed or exceeds a cap.
    pub fn validate(&self) -> Result<(), String> {
        if self.nodes.is_empty() {
            return Err("panel view tree is empty".into());
        }
        if self.nodes.len() > MAX_TREE_NODES {
            return Err(format!(
                "panel view tree has {} nodes (maximum is {MAX_TREE_NODES})",
                self.nodes.len()
            ));
        }
        let root = self.root as usize;
        if root >= self.nodes.len() {
            return Err(format!(
                "panel view tree root index {root} is out of bounds ({} nodes)",
                self.nodes.len()
            ));
        }

        // Walk reachable nodes to verify indices, acyclicity, visited count, and nesting depth.
        let mut on_stack = vec![false; self.nodes.len()];
        let mut visited = 0usize;
        self.walk_node(root, 1, &mut on_stack, &mut visited)
    }

    fn walk_node(
        &self,
        index: usize,
        depth: usize,
        on_stack: &mut [bool],
        visited: &mut usize,
    ) -> Result<(), String> {
        if depth > MAX_TREE_DEPTH {
            return Err(format!(
                "panel view tree exceeds maximum nesting depth of {MAX_TREE_DEPTH}"
            ));
        }
        if index >= self.nodes.len() {
            return Err(format!(
                "panel view tree child index {index} is out of bounds ({} nodes)",
                self.nodes.len()
            ));
        }
        if on_stack[index] {
            return Err("panel view tree contains a cycle".into());
        }
        *visited += 1;
        if *visited > MAX_TREE_NODES {
            return Err(format!(
                "panel view tree expands to more than {MAX_TREE_NODES} nodes"
            ));
        }

        on_stack[index] = true;
        match &self.nodes[index].kind {
            NodeKind::Column(children) | NodeKind::Row(children) => {
                for &child in children {
                    self.walk_node(child as usize, depth + 1, on_stack, visited)?;
                }
            }
            NodeKind::Tree(tree) => {
                validate_tree_items(tree, depth, visited)?;
            }
            _ => {}
        }
        on_stack[index] = false;
        Ok(())
    }
}

fn validate_tree_items(tree: &TreeNode, base_depth: usize, visited: &mut usize) -> Result<(), String> {
    if tree.items.len() > MAX_TREE_NODES {
        return Err(format!(
            "panel tree widget has {} items (maximum is {MAX_TREE_NODES})",
            tree.items.len()
        ));
    }
    let mut on_stack = vec![false; tree.items.len()];
    for &root in &tree.roots {
        walk_tree_item(tree, root as usize, base_depth + 1, &mut on_stack, visited)?;
    }
    Ok(())
}

fn walk_tree_item(
    tree: &TreeNode,
    index: usize,
    depth: usize,
    on_stack: &mut [bool],
    visited: &mut usize,
) -> Result<(), String> {
    if depth > MAX_TREE_DEPTH {
        return Err(format!(
            "panel tree widget exceeds maximum nesting depth of {MAX_TREE_DEPTH}"
        ));
    }
    if index >= tree.items.len() {
        return Err(format!(
            "panel tree item index {index} is out of bounds ({} items)",
            tree.items.len()
        ));
    }
    if on_stack[index] {
        return Err("panel tree widget contains a cycle".into());
    }
    *visited += 1;
    if *visited > MAX_TREE_NODES {
        return Err(format!(
            "panel view tree expands to more than {MAX_TREE_NODES} nodes"
        ));
    }
    on_stack[index] = true;
    for &child in &tree.items[index].children {
        walk_tree_item(tree, child as usize, depth + 1, on_stack, visited)?;
    }
    on_stack[index] = false;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn valid_tree_passes() {
        let tree = ViewTree {
            root: 0,
            nodes: vec![
                ViewNode {
                    key: Some("root".into()),
                    kind: NodeKind::Column(vec![1]),
                },
                ViewNode {
                    key: None,
                    kind: NodeKind::Heading("Findings".into()),
                },
            ],
        };
        assert!(tree.validate().is_ok());
    }

    #[test]
    fn rejects_cycle_depth_and_node_cap() {
        let cyclic = ViewTree {
            root: 0,
            nodes: vec![ViewNode {
                key: None,
                kind: NodeKind::Column(vec![0]),
            }],
        };
        assert!(cyclic.validate().is_err());

        let mut deep_nodes = Vec::new();
        for i in 0..=(MAX_TREE_DEPTH as u32) {
            deep_nodes.push(ViewNode {
                key: None,
                kind: NodeKind::Column(vec![i + 1]),
            });
        }
        deep_nodes.push(ViewNode {
            key: None,
            kind: NodeKind::Heading("too deep".into()),
        });
        let deep = ViewTree {
            root: 0,
            nodes: deep_nodes,
        };
        assert!(deep.validate().is_err());

        let oversized = ViewTree {
            root: 0,
            nodes: (0..=MAX_TREE_NODES)
                .map(|_| ViewNode {
                    key: None,
                    kind: NodeKind::Heading("x".into()),
                })
                .collect(),
        };
        assert!(oversized.validate().is_err());
    }
}
