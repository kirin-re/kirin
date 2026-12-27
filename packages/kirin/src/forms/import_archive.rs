//! Static library import.
//!
//! The user chooses which members to import. The chosen members are imported as the programs of one
//! project, each with its own program view.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use crate::state::App;
use crate::widgets::dialogs::{Modal, show_modal};
use kirin_app::analysis::open::{Member, OpenRequest, PreparedProgram};
use kirin_app::knowledge::Knowledge;
use kirin_app::project::{self, ProjectProgram};
use zgui::prelude::*;
use zgui_ui::prelude::*;

use crate::widgets::controls::ErrorLineProps;
use crate::widgets::search_bar::SearchBarProps;

/// Prompts the user to choose which members of the static library at `path` to import.
///
/// `on_import` is called with the selectors of the chosen members. It is not called on Cancel or
/// when no member is chosen.
pub fn pick(
    window: Option<WindowId>,
    path: PathBuf,
    members: Vec<Member>,
    on_import: impl Fn(Vec<String>) + 'static,
) {
    let app = App::get();
    let _ = app;
    show_modal(window, move |modal| {
        let picker = Picker::new(path, members, modal, on_import);
        view! { MemberPicker(picker) }
    });
}

/// Result of [`import_members`]. The caller shows it as program views.
pub struct Imported {
    /// Knowledge of the new untitled project, or `None` if the members are added to an existing
    /// project.
    pub knowledge: Option<Knowledge>,
    /// Programs to show, one for each member that was imported.
    pub programs: Vec<PreparedProgram>,
}

/// Imports the members selected by `selectors` from the static library at `path`.
///
/// Without `adding`, the imported members form one new untitled project. With `adding`, they are
/// only loaded. The caller adds them to its project. Members that are already open in a project
/// are skipped.
///
/// This runs the engine, so call it on a worker. If the import has been superseded, the caller
/// discards the knowledge with `project::discard`.
pub fn import_members(
    request: &OpenRequest,
    path: &Path,
    selectors: &[String],
    open: &[String],
    adding: bool,
) -> Result<Imported, String> {
    let mut programs = Vec::new();
    for selector in selectors {
        let program = request
            .load(kirin_app::analysis::open::Target::ArchiveMember {
                archive: path,
                selector,
            })
            .map_err(|e| {
                tr!(
                    "form-archive-member-failed",
                    member = selector.as_str(),
                    error = e
                )
            })?;
        let prepared = program.prepare()?;
        if !open.contains(&prepared.view.program.id) {
            programs.push(prepared);
        }
    }
    if adding {
        return Ok(Imported {
            knowledge: None,
            programs,
        });
    }
    let [first, rest @ ..] = programs.as_slice() else {
        return Err(tr!("members-already-open"));
    };
    let mut knowledge = project::create(&first.view.program, Some(&first.source))?;
    for program in rest {
        match project::add_program(&knowledge, &program.view.program, &program.source) {
            Ok(added) => knowledge = added,
            Err(error) => {
                project::discard(&knowledge);
                return Err(error);
            }
        }
    }
    Ok(Imported {
        knowledge: Some(knowledge),
        programs,
    })
}

/// Returns the project records of programs imported from a static library.
///
/// Archive members keep the name of the member. Other programs (the files of a thin archive, for
/// example) are named by `project::distinct_names` so that files with the same name in different
/// folders are kept apart.
pub fn project_programs(programs: &[PreparedProgram]) -> Vec<ProjectProgram> {
    let names = project::distinct_names(
        &programs
            .iter()
            .map(|p| p.source.as_path())
            .collect::<Vec<_>>(),
    );
    programs
        .iter()
        .zip(names)
        .map(|(p, name)| ProjectProgram {
            name: match &p.view.program.member {
                Some(_) => p.view.program.name.clone(),
                None => name,
            },
            ..ProjectProgram::new(&p.view.program, Some(p.source.clone()))
        })
        .collect()
}

type Chosen = Rc<dyn Fn(Vec<String>)>;

#[derive(Copy, Clone)]
struct Picker {
    path: StoredValue<PathBuf, LocalStorage>,
    members: StoredValue<Vec<Member>, LocalStorage>,
    /// Filter text as typed. Matching ignores case.
    filter: RwSignal<String, LocalStorage>,
    /// Indices into `members` of the chosen members.
    chosen: RwSignal<BTreeSet<usize>, LocalStorage>,
    error: RwSignal<Option<String>, LocalStorage>,
    modal: Modal,
    on_import: StoredValue<Chosen, LocalStorage>,
}

impl Picker {
    fn new(
        path: PathBuf,
        members: Vec<Member>,
        modal: Modal,
        on_import: impl Fn(Vec<String>) + 'static,
    ) -> Self {
        // Every object starts chosen, so the whole library is imported unless members are cleared.
        let chosen = (0..members.len()).filter(|&i| members[i].object).collect();
        Self {
            path: StoredValue::new_local(path),
            members: StoredValue::new_local(members),
            filter: RwSignal::new_local(String::new()),
            chosen: RwSignal::new_local(chosen),
            error: RwSignal::new_local(None),
            modal,
            on_import: StoredValue::new_local(Rc::new(on_import)),
        }
    }

    /// Returns the indices of the members that match the filter.
    fn shown(self) -> Vec<usize> {
        let filter = self.filter.get().to_lowercase();
        self.members.with_value(|members| shown(members, &filter))
    }

    fn import(self) {
        let selectors: Vec<String> = self.members.with_value(|members| {
            self.chosen
                .get_untracked()
                .iter()
                .map(|&i| members[i].selector.clone())
                .collect()
        });
        if selectors.is_empty() {
            self.error.set(Some(tr!("form-archive-none-chosen")));
            return;
        }
        let on_import = self.on_import.get_value();
        self.modal.close();
        on_import(selectors);
    }

    /// Chooses every shown object, or clears the shown members.
    fn choose_shown(self, choose: bool) {
        let filter = self.filter.get_untracked().to_lowercase();
        let shown = self.members.with_value(|members| shown(members, &filter));
        let objects: Vec<bool> = self
            .members
            .with_value(|m| m.iter().map(|m| m.object).collect());
        self.chosen.update(|chosen| {
            for i in shown {
                if choose && objects[i] {
                    chosen.insert(i);
                } else if !choose {
                    chosen.remove(&i);
                }
            }
        });
        self.error.set(None);
    }
}

/// Returns the members whose selector contains `filter` (lowercase).
fn shown(members: &[Member], filter: &str) -> Vec<usize> {
    (0..members.len())
        .filter(|&i| filter.is_empty() || members[i].selector.to_lowercase().contains(filter))
        .collect()
}

#[component]
fn MemberPicker(picker: Picker) -> impl IntoView {
    crate::widgets::controls::install();
    let root = NodeRef::new();
    let search = NodeRef::new();
    let title = tr!(
        "form-archive-title",
        file = picker.path.with_value(|p| kirin_app::text::file_name(p)),
    );
    let title = StoredValue::new_local(title);
    let rows = Memo::new(move |_| picker.shown());
    let count = Signal::derive_local(move || rows.with(Vec::len));
    let objects = picker
        .members
        .with_value(|m| m.iter().filter(|m| m.object).count());
    let focus = zgui::reactive::RenderEffect::new(move |_| {
        if search.get().is_some() {
            search.focus();
        }
    });
    on_cleanup_local(move || drop(focus));
    view! {
        DialogContent(dismiss_on_outside_press = false, class = "ki-dialog-medium") {
            column(
                class = "ki-dialog-body",
                node_ref = root,
                on:key_down = move |ev| {
                    let target = Some(ev.target);
                    if matches!(ev.key, Key::Named(NamedKey::Enter))
                        && (target == root.get_untracked() || target == search.get_untracked())
                    {
                        ev.prevent_default();
                        ev.stop_propagation();
                        picker.import();
                    }
                }
            ) {
                DialogHeader {
                    DialogTitle {{move || title.get_value()}}
                    DialogDescription {{tr!("form-archive-description")}}
                }
                SearchBar(value = picker.filter, placeholder = tr!("form-archive-filter"), node_ref = search)
                box(class = "ki-panel ki-members") {
                    if move || count.get() == 0 {
                        text(class = "kirin-hint ki-list-empty") {{tr!("form-archive-no-match")}}
                    } else {
                        VirtualList(
                            count = count,
                            row_size = 28.0,
                            label = tr!("form-archive-members"),
                            class = "ki-pick-list",
                            row = move |row: usize| view! { MemberRow(picker, rows, row) }
                        )
                    }
                }
                ErrorLine(error = picker.error)
                row(class = "ki-dialog-actions") {
                    Button(variant = ButtonVariant::Ghost, size = ButtonSize::Sm, on:click = move |_| picker.choose_shown(true)) {{tr!("select-all")}}
                    Button(variant = ButtonVariant::Ghost, size = ButtonSize::Sm, on:click = move |_| picker.choose_shown(false)) {{tr!("select-none")}}
                    box(class = "kirin-spacer") {}
                    text(class = "kirin-hint") {{move || tr!("form-archive-selected", selected = picker.chosen.with(BTreeSet::len), total = objects)}}
                    Button(size = ButtonSize::Sm, on:click = move |_| picker.import()) {{tr!("import")}}
                }
            }
        }
    }
}

#[component]
fn MemberRow(picker: Picker, rows: Memo<Vec<usize>>, row: usize) -> impl IntoView {
    let index = move || rows.with(|r| r.get(row).copied());
    let member = move || index().and_then(|i| picker.members.with_value(|m| m.get(i).cloned()));
    let label = NodeRef::new();
    let checked = Binding::controlled(
        Signal::derive_local(move || {
            Checked::from(index().is_some_and(|i| picker.chosen.with(|c| c.contains(&i))))
        }),
        move |next: Checked| {
            let Some(i) = rows.with_untracked(|r| r.get(row).copied()) else {
                return;
            };
            picker.chosen.update(|chosen| {
                if next == Checked::Yes {
                    chosen.insert(i);
                } else {
                    chosen.remove(&i);
                }
            });
            picker.error.set(None);
        },
    );
    let object = move || member().is_some_and(|m| m.object);
    view! {
        row(class = "kirin-list-row ki-pick-row ki-member") {
            Checkbox(
                checked = checked,
                disabled = Signal::derive_local(move || !object()),
                labelled_by = label
            )
            text(class = "ki-pick-row__name kirin-ellipsis", node_ref = label) {{move || member().map(|m| m.selector).unwrap_or_default()}}
            text(class = "ki-pick-row__id") {{move || member().map(|m| {
                if m.object { kirin_app::text::byte_size(m.size) } else { tr!("form-archive-not-object") }
            }).unwrap_or_default()}}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn member(selector: &str, object: bool) -> Member {
        Member {
            selector: selector.into(),
            size: 10,
            object,
        }
    }

    #[test]
    fn the_filter_matches_anywhere_in_a_name() {
        let members = [
            member("printf.o", true),
            member("PUTS.o", true),
            member("__.SYMDEF", false),
        ];
        assert_eq!(shown(&members, ""), vec![0, 1, 2]);
        assert_eq!(shown(&members, "puts"), vec![1]);
        assert_eq!(shown(&members, ".o"), vec![0, 1]);
    }
}
