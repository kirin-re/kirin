//! Memory regions window: project edits compose over immutable loader facts.
use crate::{
    knowledge_ui, panel_hub,
    program_panel::ProgramPanel,
    region_editor::{Options, RegionEditor, RegionEvent},
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    component::{
        ActiveTheme, Disableable, IconName, Sizable, TitleBar,
        button::{Button, ButtonVariants},
    },
    *,
};
use kirin_application::{context::ProgramContext, memory_layout::Layout};
use std::{collections::BTreeMap, path::PathBuf, sync::Arc};
actions!(memory, [CloseMemory]);
#[derive(Default)]
struct Windows(BTreeMap<String, (AnyWindowHandle, WeakEntity<Manager>)>);
impl Global for Windows {}
pub fn init(cx: &mut App) {
    cx.set_global(Windows::default());
    cx.bind_keys([KeyBinding::new("escape", CloseMemory, Some("MemoryWindow"))]);
}
/// Open or raise the program's Memory regions window on the region containing
/// the context address; `edit` also opens that region's edit page.
pub fn open(
    context: ProgramContext,
    source: Option<PathBuf>,
    source_view: WeakEntity<ProgramPanel>,
    edit: bool,
    cx: &mut App,
) {
    let image = context.program.image.clone();
    let space = context.program.address_space.clone();
    let address = context.address();
    if let Some((handle, manager)) = cx.global::<Windows>().0.get(&image).cloned()
        && handle
            .update(cx, |_, window, cx| {
                window.activate_window();
                let _ = manager.update(cx, |manager, cx| {
                    manager.editor.update(cx, |editor, cx| {
                        editor.reveal(&space, address, edit, window, cx)
                    })
                });
            })
            .is_ok()
    {
        return;
    }
    let title = format!("Memory regions: {}", context.program.name);
    let result = gpui_kit::open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(980.), px(620.)),
                cx,
            ))),
            window_min_size: Some(size(px(640.), px(420.))),
            kind: WindowKind::Floating,
            focus: true,
            is_minimizable: false,
            titlebar: None,
            window_decorations: Some(WindowDecorations::Client),
            window_background: WindowBackgroundAppearance::Transparent,
            ..TitleBar::window_options()
        },
        cx,
        |window, cx| {
            window.set_window_title(&title);
            cx.new(|cx| {
                let focus = cx.focus_handle();
                window.focus(&focus, cx);
                let layout = knowledge_ui::snapshot(&image, cx)
                    .and_then(|d| d.memory_layout(&context.program).ok().flatten())
                    .unwrap_or_else(|| Layout::from_program(&context.program));
                let selected = layout.blocks.iter().position(|b| {
                    b.space == context.program.address_space
                        && b.start <= context.address()
                        && b.end().is_some_and(|end| context.address() < end)
                });
                cx.observe(&panel_hub::hub(cx), |this: &mut Manager, _, cx| {
                    this.refresh(cx);
                    cx.notify();
                })
                .detach();
                let primary = context.program.address_space.clone();
                let editor = cx.new(|_| {
                    RegionEditor::new(
                        layout,
                        primary.clone(),
                        selected,
                        Options {
                            structure: true,
                            spaces: true,
                            inspect: true,
                        },
                    )
                });
                let subscription = cx.subscribe_in(
                    &editor,
                    window,
                    |this: &mut Manager, _, event, window, cx| match event {
                        RegionEvent::Commit(layout) => {
                            this.commit(Some(layout.clone()), window, cx)
                        }
                        RegionEvent::Inspect(index) => this.inspect(*index, window, cx),
                    },
                );
                if edit {
                    editor.update(cx, |editor, cx| {
                        editor.reveal(&primary, address, true, window, cx)
                    });
                }
                Manager {
                    title,
                    image: image.clone(),
                    primary,
                    source,
                    source_view,
                    context,
                    editor,
                    focus,
                    busy: false,
                    revision: knowledge_ui::snapshot(&image, cx).map_or(0, |d| d.revision()),
                    _subscription: subscription,
                }
            })
        },
    );
    match result {
        Ok((handle, manager)) => {
            cx.global_mut::<Windows>()
                .0
                .insert(image, (handle, manager.downgrade()));
        }
        Err(error) => eprintln!("Could not open memory manager: {error}"),
    }
}
struct Manager {
    title: String,
    image: String,
    primary: String,
    source: Option<PathBuf>,
    source_view: WeakEntity<ProgramPanel>,
    context: ProgramContext,
    editor: Entity<RegionEditor>,
    focus: FocusHandle,
    busy: bool,
    revision: u64,
    _subscription: Subscription,
}
impl Manager {
    fn source_open(&self, cx: &App) -> bool {
        panel_hub::hub(cx)
            .read(cx)
            .contexts
            .values()
            .any(|context| context.program.image == self.image)
    }
    fn baseline(&self, cx: &App) -> Option<Arc<kirin_domain::program::Program>> {
        panel_hub::hub(cx)
            .read(cx)
            .expanded
            .get(&self.image)
            .map(|entry| entry.0.program.clone())
    }
    /// Show the project's current layout after another window or undo changed it.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.busy || self.editor.read(cx).editing() {
            return;
        }
        let Some(document) = knowledge_ui::snapshot(&self.image, cx) else {
            return;
        };
        if document.revision() == self.revision {
            return;
        }
        let Some(baseline) = self.baseline(cx) else {
            return;
        };
        let result = document.memory_layout(&baseline);
        self.revision = document.revision();
        self.editor.update(cx, |editor, cx| match result {
            Ok(layout) => editor.set_layout(
                layout.unwrap_or_else(|| Layout::from_program(&baseline)),
                cx,
            ),
            Err(error) => editor.show_error(Some(error), cx),
        });
    }
    /// Save a layout to the project, or `None` to restore the loader's.
    fn commit(&mut self, layout: Option<Layout>, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let fail = |this: &mut Self, error: &str, window: &mut Window, cx: &mut Context<Self>| {
            let error = error.to_owned();
            this.editor
                .update(cx, |editor, cx| editor.finished(Err(error), window, cx));
        };
        let (Some(baseline), true) = (self.baseline(cx), self.source_open(cx)) else {
            return fail(
                self,
                "Reopen the program to edit its memory regions.",
                window,
                cx,
            );
        };
        let Some(document) = knowledge_ui::snapshot(&self.image, cx) else {
            return;
        };
        if !knowledge_ui::ready(&self.image, cx) || document.revision() != self.revision {
            return fail(
                self,
                "The project changed. Cancel and try again.",
                window,
                cx,
            );
        }
        self.busy = true;
        let image = self.image.clone();
        let source = self.source.clone();
        let revision = self.revision;
        let hub = panel_hub::hub(cx);
        hub.update(cx, |hub, cx| {
            hub.knowledge.get_mut(&image).unwrap().busy = true;
            cx.notify();
        });
        let work = cx.background_executor().spawn(async move {
            document.edit_memory_layout(revision, &baseline, source.as_deref(), layout)
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = work.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let error = knowledge_ui::finish(&image, result, false, cx);
                this.busy = false;
                this.refresh(cx);
                this.editor.update(cx, |editor, cx| {
                    editor.finished(error.map_or(Ok(()), Err), window, cx)
                });
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    fn inspect(&self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(block) = self.editor.read(cx).layout().blocks.get(index).cloned() else {
            return;
        };
        let Some(view) = panel_hub::hub(cx)
            .read(cx)
            .classifications
            .get(&self.image)
            .and_then(|state| state.view_for_revision(self.revision))
            .cloned()
        else {
            return;
        };
        let mut context = self.context.clone();
        if block.space == self.primary {
            context.program = view.program;
        } else {
            let Some(overlay) = view
                .program
                .overlays
                .iter()
                .find(|o| o.address_space == block.space)
            else {
                return;
            };
            let program = kirin_domain::program::Program {
                raw_image: None,
                image: view.program.image.clone(),
                name: view.program.name.clone(),
                architecture: view.program.architecture.clone(),
                layout: view.program.layout,
                revision: view.program.revision,
                address_space: overlay.address_space.clone(),
                regions: overlay.regions.clone(),
                memory: overlay.memory.clone(),
                evidence: Default::default(),
                functions: Vec::new(),
                instructions: Vec::new(),
                data: Vec::new(),
                types: view.program.types.clone(),
                overlays: Vec::new(),
                analysis_exclusions: Vec::new(),
            };
            context.program = Arc::new(program);
        }
        context.selection = kirin_domain::Selection::Object(context.program.location(block.start));
        context.references = Arc::new(kirin_application::references::Index::new(&context.program));
        crate::bytes_ui::open(self.source_view.clone(), context, window, cx);
    }
}
impl Render for Manager {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ready = self.source_open(cx)
            && knowledge_ui::ready(&self.image, cx)
            && self.baseline(cx).is_some();
        let busy = self.busy;
        self.editor
            .update(cx, |editor, cx| editor.set_state(ready, busy, cx));
        let editing = self.editor.read(cx).editing();
        let document = knowledge_ui::snapshot(&self.image, cx);
        let customized = document.as_ref().is_some_and(|d| {
            d.memory_layout(&self.context.program)
                .ok()
                .flatten()
                .is_some()
        });
        let undo = document.as_ref().and_then(|d| d.undo_label());
        let radii = gpui_kit::component::window_corner_radii(window, cx);
        div()
            .key_context("MemoryWindow")
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .rounded_tl(radii.top_left)
            .rounded_tr(radii.top_right)
            .rounded_bl(radii.bottom_left)
            .rounded_br(radii.bottom_right)
            .on_action(cx.listener(|this, _: &CloseMemory, window, cx| {
                if this.editor.read(cx).editing() {
                    this.editor
                        .update(cx, |editor, cx| editor.cancel(window, cx));
                    this.refresh(cx);
                } else {
                    window.remove_window();
                }
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .h_8()
                    .px_2()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(
                        div()
                            .id("memory-drag")
                            .flex_1()
                            .text_sm()
                            .child(self.title.clone())
                            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                                window.start_window_move();
                                cx.stop_propagation();
                            }),
                    )
                    .child(
                        Button::new("close-memory")
                            .small()
                            .ghost()
                            .icon(IconName::Close)
                            .tooltip("Close")
                            .on_click(|_, window, _| window.remove_window()),
                    ),
            )
            .child(div().flex_1().min_h_0().child(self.editor.clone()))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .items_center()
                    .p_2()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .child(
                        Button::new("memory-restore")
                            .ghost()
                            .label("Restore loader layout")
                            .tooltip("Discard all region edits for this program")
                            .disabled(!ready || busy || editing || !customized)
                            .on_click(
                                cx.listener(|this, _, window, cx| this.commit(None, window, cx)),
                            ),
                    )
                    .child(
                        Button::new("memory-undo")
                            .ghost()
                            .icon(IconName::Undo)
                            .label("Undo")
                            .when_some(undo, |button, label| {
                                button.tooltip(format!("Undo {}", label.to_lowercase()))
                            })
                            .disabled(!ready || busy || editing || undo.is_none())
                            .on_click(cx.listener(|this, _, _, cx| {
                                knowledge_ui::undo(this.context.clone(), cx);
                            })),
                    )
                    .child(div().flex_1())
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(if busy {
                                "Saving…"
                            } else {
                                "Edits are saved to the project. The file is never changed."
                            }),
                    ),
            )
    }
}
