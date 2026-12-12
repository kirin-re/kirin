//! Step indicator of the raw-import wizard (Processor or Memory map).

use zgui::prelude::*;

use super::wizard::{Step, Wizard};
use crate::widgets::{IconProps, icons};

const STEPS: [Step; 2] = [Step::Processor, Step::Memory];

#[component]
pub fn Steps(wizard: Wizard) -> impl IntoView {
    view! {
        row(class = "ki-steps") {
            for index in move || vec![0_usize, 1], key = |index: &usize| *index {
                {step(wizard, index)}
            }
        }
    }
}

fn step(wizard: Wizard, index: usize) -> impl IntoView {
    let step = STEPS[index];
    let label = match step {
        Step::Processor => tr!("form-raw-processor-step"),
        Step::Memory => tr!("form-raw-memory-step"),
    };
    let position = move || {
        STEPS
            .iter()
            .position(|s| *s == wizard.step.get())
            .unwrap_or(0)
    };
    let current = move || position() == index;
    let done = move || index < position();
    view! {
        if move || index > 0 {
            box(class = "ki-step__line") {}
        } else {}
        row(
            class = "ki-step",
            class:ki-step-current = current,
            class:ki-step-reached = move || current() || done(),
            a11y:label = label.clone(),
            a11y:selected = move || wizard.step.get() == step
        ) {
            box(class = "ki-step__dot") {
                if move || done() {
                    Icon(icon = icons::CHECK)
                } else {
                    text {{(index + 1).to_string()}}
                }
            }
            text {{label}}
        }
    }
}
