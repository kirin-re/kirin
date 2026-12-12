//! Confirms a record shrink that would remove some of its fields. Shrinking past a field deletes
//! it, so the user confirms first. Ghidra shows the same confirmation.

use zgui::prelude::*;
use zgui_ui::prelude::*;

use super::model::{Model, Truncation};

/// Returns the title, description, and label of the confirming button for `t`.
fn wording(t: &Truncation) -> (String, String, String) {
    let count = t.names.len();
    let listed = if count <= 4 {
        t.names.join(", ")
    } else {
        format!("{}, and {} more", t.names[..3].join(", "), count - 3)
    };
    let description = format!(
        "{} no longer fit{} in 0x{:x} bytes and will be removed: {listed}. You can undo this.",
        if count == 1 {
            "One field"
        } else {
            "These fields"
        },
        if count == 1 { "s" } else { "" },
        t.size,
    );
    let title = format!("Truncate {} to 0x{:x} bytes?", t.def.name, t.size);
    let ok = if count == 1 {
        "Remove field".to_owned()
    } else {
        format!("Remove {count} fields")
    };
    (title, description, ok)
}

#[component]
pub(crate) fn TruncateDialog(model: Model) -> impl IntoView {
    let words = move || {
        model
            .truncating
            .with(|t| t.as_ref().map(wording))
            .unwrap_or_default()
    };
    let open = Binding::controlled(
        Signal::derive_local(move || model.truncating.with(Option::is_some)),
        move |open: bool| {
            if !open {
                model.keep_size();
            }
        },
    );
    view! {
        AlertDialog(open = open) {
            AlertDialogContent {
                AlertDialogHeader {
                    AlertDialogTitle {{move || words().0}}
                    AlertDialogDescription {{move || words().1}}
                }
                AlertDialogFooter {
                    AlertDialogCancel {"Cancel"}
                    AlertDialogAction(variant = ButtonVariant::Destructive, on:click = move |_| model.truncate()) {
                        {move || words().2}
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kirin_core::types::{Provenance, TypeDef, TypeId, TypeKind};

    #[core::prelude::v1::test]
    fn long_lists_name_three_and_count_the_rest() {
        let t = Truncation {
            id: TypeId(1),
            def: TypeDef {
                name: "S".into(),
                kind: TypeKind::Struct {
                    size: 8,
                    fields: Vec::new(),
                },
                comment: String::new(),
                provenance: Provenance::User,
            },
            size: 8,
            names: ["a", "b", "c", "d", "e"].map(String::from).to_vec(),
        };
        let (title, description, ok) = wording(&t);
        assert_eq!(title, "Truncate S to 0x8 bytes?");
        assert!(description.starts_with("These fields no longer fit in 0x8 bytes"));
        assert!(description.contains("a, b, c, and 2 more"));
        assert_eq!(ok, "Remove 5 fields");
    }
}
