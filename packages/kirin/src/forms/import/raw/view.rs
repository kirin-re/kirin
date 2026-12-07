//! Draws the wizard dialog, with the file's description, the list of steps, the current step and
//! the buttons.

use kirin_core::raw_image::TARGETS;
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
            let processor = TARGETS[wizard.target.get()].0;
            let name = processor.split_once(" — ").map_or(processor, |(n, _)| n);
            format!("{} bytes, {name}", wizard.length)
        }
    };
    let editing = move || wizard.step.get() == Step::Memory && wizard.regions.editing();
    // Typing goes to the search at once; on the memory step the wizard holds focus, so Enter
    // reaches it.
    let focus = zgui::reactive::RenderEffect::new(move |_| {
        let step = wizard.step.get();
        // A region's page takes focus itself, and gives it back here when it closes.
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
