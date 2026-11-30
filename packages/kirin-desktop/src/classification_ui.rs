//! Publish classification snapshots separately from replaceable automatic analysis.
use crate::{knowledge_ui, panel_hub, program_panel::ProgramPanel};
use gpui_kit::*;
use kirin_application::{
    classification::ClassificationRequest, knowledge::ClassifiedRange, program_view::ProgramView,
};

#[derive(Default)]
pub struct State {
    key: Option<(u64, u64)>,
    ranges: Vec<ClassifiedRange>,
    functions: std::collections::BTreeMap<u64, kirin_application::knowledge::FunctionEdit>,
    layout: Option<kirin_application::memory_layout::Layout>,
    types: kirin_domain::types::TypeTable,
    revision: u64,
    pub running: bool,
    result: Option<(ProgramView, Vec<String>)>,
}
impl State {
    fn reuse(
        &mut self,
        key: (u64, u64),
        ranges: &[ClassifiedRange],
        functions: &std::collections::BTreeMap<u64, kirin_application::knowledge::FunctionEdit>,
        layout: &Option<kirin_application::memory_layout::Layout>,
        types: &kirin_domain::types::TypeTable,
    ) -> bool {
        if !self.running
            && self.result.is_some()
            && self.key.is_some_and(|old| old.0 == key.0)
            && self.ranges == ranges
            && &self.functions == functions
            && &self.layout == layout
            && &self.types == types
        {
            self.key = Some(key);
            true
        } else {
            false
        }
    }
}
impl ProgramPanel {
    pub(super) fn refresh_classification(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let hub = panel_hub::hub(cx);
        let image = self.view.program.image.clone();
        let Some(document) = knowledge_ui::snapshot(&image, cx) else {
            return false;
        };
        let baseline = hub.read(cx).expanded[&image].0.program.clone();
        let key = (baseline.revision, document.revision());
        // The common case shares the worker-built view directly. Rebuilding
        // an identical listing/index on every publication is expensive on large images.
        let layout = document.memory_layout(&baseline);
        if layout.as_ref().is_ok_and(|layout| layout.is_none())
            && document
                .classifications(&baseline)
                .is_ok_and(|ranges| ranges.is_empty())
            && document
                .function_edits(&baseline)
                .is_ok_and(|edits| edits.is_empty())
            && document.types(&baseline).is_empty()
        {
            let (mut view, notes) = hub.read(cx).expanded[&image].clone();
            let changed = !std::sync::Arc::ptr_eq(&self.view.program, &view.program);
            hub.update(cx, |hub, cx| {
                let state = hub.classifications.entry(image.clone()).or_default();
                if !state.running {
                    state.key = Some(key);
                    state.ranges.clear();
                    state.functions.clear();
                    state.layout = None;
                    state.types = Default::default();
                    if let Some((old, _)) = state.result.replace((view.clone(), notes.clone())) {
                        crate::retire::retire(crate::retire::parts(old), cx);
                    }
                }
                for context in hub
                    .contexts
                    .values_mut()
                    .filter(|context| context.program.image == image)
                {
                    crate::retire::retire(
                        [
                            std::mem::replace(&mut context.program, view.program.clone()) as _,
                            std::mem::replace(&mut context.references, view.references.clone())
                                as _,
                        ],
                        cx,
                    );
                }
            });
            if changed {
                view.restore_navigation(self.snapshot());
                view.keep_padding(&self.view);
                crate::retire::retire(
                    crate::retire::parts(std::mem::replace(&mut self.view, view)),
                    cx,
                );
                self.record_decode_notes(notes);
                self.restore_scroll();
                cx.notify();
            }
            return true;
        }
        if hub
            .read(cx)
            .classifications
            .get(&image)
            .is_some_and(|state| !state.running && state.key != Some(key))
            && layout.is_ok()
            && let Ok(ranges) = document.classifications(&baseline)
            && let Ok(functions) = document.function_edits(&baseline)
        {
            hub.update(cx, |hub, _| {
                hub.classifications.get_mut(&image).unwrap().reuse(
                    key,
                    &ranges,
                    &functions,
                    &layout.clone().unwrap_or_default(),
                    &document.types(&baseline),
                );
            });
        }
        let state = hub.read(cx).classifications.get(&image);
        if let Some(state) = state {
            if state.running {
                return false;
            }
            if state.key == Some(key) {
                if let Some((mut view, notes)) = state.result.clone() {
                    if view.program.revision != self.view.program.revision {
                        view.restore_navigation(self.snapshot());
                        view.keep_padding(&self.view);
                        crate::retire::retire(
                            crate::retire::parts(std::mem::replace(&mut self.view, view)),
                            cx,
                        );
                        self.record_decode_notes(notes);
                        self.restore_scroll();
                        cx.notify();
                    }
                    return true;
                }
                return false;
            }
        }
        hub.update(cx, |hub, cx| {
            let state = hub.classifications.entry(image.clone()).or_default();
            state.running = true;
            cx.notify();
        });
        let source = self.source().cloned();
        let request = ClassificationRequest::default();
        let work = cx.background_executor().spawn(async move {
            let ranges = document.classifications(&baseline)?;
            let functions = document.function_edits(&baseline)?;
            let (program, notes) = request.run(source.as_deref(), &baseline, &document)?;
            Ok::<_, String>((
                program,
                notes,
                (ranges, functions, document.types(&baseline)),
                document.memory_layout(&baseline)?,
            ))
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = work.await;
            hub.update(cx, |hub, cx| {
                let baseline_revision = hub
                    .expanded
                    .get(&image)
                    .map(|(view, _)| view.program.revision);
                let knowledge_revision = hub
                    .knowledge
                    .get(&image)
                    .and_then(|s| s.document.as_ref())
                    .map(|d| d.revision());
                let state = hub.classifications.entry(image.clone()).or_default();
                state.running = false;
                if baseline_revision != Some(key.0) || knowledge_revision != Some(key.1) {
                    cx.notify();
                    return;
                }
                state.key = Some(key);
                let result = result.and_then(|(mut program, mut notes, ranges, layout)| {
                    program.revision = state
                        .revision
                        .max(key.0)
                        .checked_add(1)
                        .ok_or("Analysis revision overflow")?;
                    if let Some((_, initial_notes)) = hub.expanded.get(&image) {
                        notes.extend(initial_notes.clone());
                    }
                    Ok((
                        ProgramView::new(program).map_err(str::to_owned)?,
                        notes,
                        ranges,
                        layout,
                    ))
                });
                match result {
                    Ok((view, notes, (ranges, functions, types), layout)) => {
                        state.layout = layout;
                        state.types = types;
                        state.revision = view.program.revision;
                        state.ranges = ranges;
                        state.functions = functions;
                        let result = (view, notes);
                        for context in hub
                            .contexts
                            .values_mut()
                            .filter(|context| context.program.image == image)
                        {
                            crate::retire::retire(
                                [
                                    std::mem::replace(
                                        &mut context.program,
                                        result.0.program.clone(),
                                    ) as _,
                                    std::mem::replace(
                                        &mut context.references,
                                        result.0.references.clone(),
                                    ) as _,
                                ],
                                cx,
                            );
                        }
                        if let Some((old, _)) = state.result.replace(result) {
                            crate::retire::retire(crate::retire::parts(old), cx);
                        }
                    }
                    Err(error) => {
                        state.result = None;
                        if let Some(panel) = this.upgrade() {
                            panel.update(cx, |panel, cx| panel.record_decode_error(0, error, cx));
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
        false
    }
}

#[cfg(test)]
mod tests {
    use super::State;
    use kirin_application::{
        knowledge::{Classification, ClassifiedRange},
        program_view::ProgramView,
    };
    #[test]
    fn annotation_revisions_reuse_analysis_but_classification_and_baseline_changes_do_not() {
        let view = ProgramView::new(kirin_domain::program::sample()).unwrap();
        let snapshot = view.program.clone();
        let ranges = vec![ClassifiedRange {
            range: 0x1000..0x1004,
            classification: Classification::Code,
        }];
        let none = Default::default();
        let types = kirin_domain::types::TypeTable::default();
        let mut state = State {
            key: Some((1, 2)),
            ranges: ranges.clone(),
            functions: Default::default(),
            layout: None,
            types: Default::default(),
            revision: 7,
            running: false,
            result: Some((view, vec![])),
        };
        assert!(state.reuse((1, 3), &ranges, &none, &None, &types));
        assert_eq!(state.key, Some((1, 3)));
        assert_eq!(state.revision, 7);
        assert!(std::sync::Arc::ptr_eq(
            &snapshot,
            &state.result.as_ref().unwrap().0.program
        ));
        assert!(!state.reuse(
            (1, 3),
            &ranges,
            &none,
            &Some(kirin_application::memory_layout::Layout::from_program(
                &kirin_domain::program::sample()
            )),
            &types
        ));
        assert!(!state.reuse((2, 3), &ranges, &none, &None, &types));
        // A types-only edit recomposes: typed data reads differently.
        let mut typed = types.clone();
        typed.insert(
            kirin_domain::types::TypeId(1),
            kirin_domain::types::TypeDef {
                name: "T".into(),
                kind: kirin_domain::types::TypeKind::Opaque { size: None },
                comment: String::new(),
                provenance: Default::default(),
            },
        );
        assert!(!state.reuse((1, 4), &ranges, &none, &None, &typed));
        let mut edited = std::collections::BTreeMap::new();
        edited.insert(
            0x1000,
            kirin_application::knowledge::FunctionEdit::default(),
        );
        assert!(!state.reuse((1, 4), &ranges, &edited, &None, &types));
        assert!(!state.reuse((1, 4), &[], &none, &None, &types)); // Undo removes the code override.
        let mut changed = ranges.clone();
        changed[0].classification = Classification::Undefined;
        assert!(!state.reuse((1, 4), &changed, &none, &None, &types));
        state.running = true;
        assert!(!state.reuse((1, 4), &ranges, &none, &None, &types));
        state.running = false;
        state.result = None;
        assert!(!state.reuse((1, 4), &ranges, &none, &None, &types)); // Failed analysis must not be reused.
        assert_eq!(state.revision, 7); // Failure does not reset publication history.
    }
}
