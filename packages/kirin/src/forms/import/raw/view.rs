//! Draws the wizard dialog, with the file's description, the list of steps, the current step,
//! and the buttons.

use zgui::prelude::*;
use zgui_ui::prelude::*;

use super::memory::MemoryStepProps;
use super::processor::ProcessorStepProps;
use super::steps::StepsProps;
use super::wizard::{Step, Wizard};
use crate::widgets::controls::ErrorLineProps;
use crate::widgets::{IconProps, icons};

#[component]
pub fn RawWizard(wizard: Wizard) -> impl IntoView {
    crate::widgets::controls::install();
    let root = NodeRef::new();
    let search = NodeRef::new();
    let title = StoredValue::new_local(format!("Import {} as raw binary", wizard.name()));
    let summary = move || match wizard.step.get() {
        Step::Processor if wizard.detected => format!(
            "{} bytes with no executable header. Select the architecture of your binary.",
            wizard.length
        ),
        Step::Processor => format!("{} bytes", wizard.length),
        Step::Memory => {
            let target = wizard
                .chosen()
                .expect("the memory step follows a chosen processor");
            format!("{} bytes, {}", wizard.length, target.description)
        }
    };
    let editing = move || wizard.step.get() == Step::Memory && wizard.regions.editing();
    // On the processor step, typing goes to the search field. On the memory step, the wizard's own
    // root takes focus, so Enter reaches its key handler.
    let focus = zgui::reactive::RenderEffect::new(move |_| {
        let step = wizard.step.get();
        // A region's page takes focus itself and gives it back here when it closes.
        if wizard.regions.editing() {
            return;
        }
        let node = if step == Step::Processor {
            search
        } else {
            root
        };
        if node.get().is_some() {
            node.focus();
        }
    });
    on_cleanup_local(move || drop(focus));
    view! {
        DialogContent(
            dismiss_on_outside_press = false,
            // Escape backs out of an open region page first.
            dismiss_on_escape = Signal::derive_local(move || !wizard.regions.editing()),
            class = "ki-dialog-wide"
        ) {
            column(
                class = "ki-wizard",
                node_ref = root,
                tabindex = {Focus::Programmatic},
                on:key_down = move |ev| {
                    let target = Some(ev.target);
                    if matches!(ev.key, Key::Named(NamedKey::Enter))
                        && (target == root.get_untracked() || target == search.get_untracked())
                    {
                        ev.prevent_default();
                        ev.stop_propagation();
                        wizard.next();
                    }
                }
            ) {
                DialogHeader {
                    DialogTitle {{move || title.get_value()}}
                    DialogDescription {{summary}}
                }
                Steps(wizard)
                if move || wizard.step.get() == Step::Processor {
                    ProcessorStep(wizard, search_ref = search)
                } else {
                    MemoryStep(wizard)
                }
                ErrorLine(error = wizard.error)
                row(class = "ki-dialog-actions") {
                    Button(variant = ButtonVariant::Ghost, on:click = move |_| wizard.cancel()) {"Cancel"}
                    box(class = "kirin-spacer") {}
                    Button(
                        variant = ButtonVariant::Ghost,
                        disabled = Signal::derive_local(move || wizard.step.get() == Step::Processor || editing()),
                        on:click = move |_| wizard.back()
                    ) {
                        Icon(icon = icons::CHEVRON_LEFT)
                        "Back"
                    }
                    Button(
                        disabled = Signal::derive_local(editing),
                        on:click = move |_| wizard.next()
                    ) {{move || if wizard.step.get() == Step::Memory { "Import" } else { "Next" }}}
                }
            }
        }
    }
}
