//! Renders the type list, the header of the selected type, its layout or C body, and the
//! window frame.

use super::*;
use kirin_app::keybindings::COMMAND_KEY;

impl TypesWindow {
    fn sidebar(&self, types: &[(TypeId, TypeDef)], ready: bool, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme().clone();
        let weak = cx.entity().downgrade();
        let new_menu = Button::new("types-new")
            .small()
            .ghost()
            .icon(IconName::Plus)
            .label("New")
            .disabled(!ready)
            .dropdown_menu(move |mut menu, _, _| {
                for (kind, label) in NewKind::ALL {
                    let weak = weak.clone();
                    menu = menu.item(PopupMenuItem::new(label).on_click(move |_, window, cx| {
                        let _ = weak.update(cx, |this, cx| this.create(kind, window, cx));
                    }));
                }
                let weak = weak.clone();
                menu.separator()
                    .item(
                        PopupMenuItem::new("Import C…").on_click(move |_, window, cx| {
                            let _ = weak.update(cx, |this, cx| this.open_import(window, cx));
                        }),
                    )
            });
        let layout = self.layout();
        let table = self.table(cx);
        let mut list = div().flex().flex_col().p_1();

        for (index, (id, def)) in types.iter().enumerate() {
            let id = *id;
            let size = table
                .def_size(id, layout)
                .map_or(String::new(), |size| format!("0x{size:x}"));
            let selected = self.selected == Some(id);
            let row = Button::new(("type-row", index))
                .small()
                .ghost()
                .w_full()
                .selected(selected)
                .when(selected, |b| b.bg(theme.selection))
                .accessibility_label(format!("{} {}", kind_label(def), def.name))
                .child(crate::widgets::sidebar_row::content(
                    None,
                    Some(kind_label(def).into()),
                    def.name.clone(),
                    true,
                    size,
                    cx,
                ))
                .on_click(
                    cx.listener(move |this, _, window, cx| this.select(Some(id), window, cx)),
                );
            let weak = cx.entity().downgrade();
            let kind = kind_label(def);
            let context = self.context.clone();
            list = list.child(div().id(("type-row-menu", index)).child(row).context_menu(
                move |menu, _, _| {
                    let run = |action: fn(
                        &mut TypesWindow,
                        TypeId,
                        &mut Window,
                        &mut Context<TypesWindow>,
                    )| {
                        let weak = weak.clone();
                        move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                            let _ = weak.update(cx, |this, cx| action(this, id, window, cx));
                        }
                    };
                    let copy = context.program.clone();
                    let delete_context = context.clone();
                    menu.item(
                        PopupMenuItem::new(format!("Rename {kind}…"))
                            .disabled(!ready)
                            .on_click(run(|this, id, window, cx| {
                                this.select(Some(id), window, cx);
                                this.name.update(cx, |input, cx| {
                                    input.focus(window, cx);
                                    input.select_all(window, cx);
                                });
                            })),
                    )
                    .item(
                        PopupMenuItem::new(format!("Duplicate {kind}"))
                            .disabled(!ready)
                            .on_click(run(|this, id, window, cx| this.duplicate(id, window, cx))),
                    )
                    .item(
                        PopupMenuItem::new(format!("Copy {kind} as C"))
                            .on_click(move |_, _, cx| copy_as_c(&copy, id, cx)),
                    )
                    .separator()
                    .item(
                        PopupMenuItem::new(format!("Delete {kind}"))
                            .danger()
                            .disabled(!ready)
                            .on_click(move |_, window, cx| {
                                delete(delete_context.clone(), id, window, cx)
                            }),
                    )
                },
            ));
        }
        if types.is_empty() {
            list = list.child(
                div()
                    .p_3()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child("No types yet. Create one with New, or import a C header."),
            );
        }
        div()
            .w(px(self.widths.0))
            .flex_shrink_0()
            .flex()
            .flex_col()
            .border_r_1()
            .border_color(theme.border)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .h_9()
                    .px_1()
                    .border_b_1()
                    .border_color(theme.border)
                    .child(new_menu)
                    .child(div().flex_1())
                    .when(self.widths.0 >= 220., |bar| {
                        bar.child(
                            Button::new("types-import")
                                .small()
                                .ghost()
                                .icon(IconName::FileText)
                                .label("Import C…")
                                .disabled(!ready)
                                .on_click(
                                    cx.listener(|this, _, window, cx| this.open_import(window, cx)),
                                ),
                        )
                    }),
            )
            .child(
                div()
                    .id("types-list")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(list),
            )
    }

    /// Renders the identity, kind, name, size and description of the type, with the view
    /// switch and the less common actions for the type.
    fn header(&self, def: &TypeDef, ready: bool, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme().clone();
        let sized = matches!(
            def.kind,
            TypeKind::Struct { .. }
                | TypeKind::Union { .. }
                | TypeKind::Enum { .. }
                | TypeKind::Opaque { .. }
        );
        let view = self.view;
        let tabs = TabBar::new("types-view")
            .small()
            .segmented()
            .selected_index(match view {
                View::Layout => 0,
                View::C => 1,
            })
            .child(Tab::new().label("Layout"))
            .child(Tab::new().label("C"))
            .on_click(cx.listener(|this, index: &usize, window, cx| {
                let target = if *index == 0 { View::Layout } else { View::C };

                if this.view != target {
                    if this.editing.is_some() {
                        this.commit_edit(grid::Move::Stay, window, cx);
                    }
                    this.view = target;
                    this.error = None;
                    this.load(window, cx);
                    cx.notify();
                }
            }));
        let weak = cx.entity().downgrade();
        let record = matches!(def.kind, TypeKind::Struct { .. } | TypeKind::Union { .. });
        let kind = kind_label(def);
        let selected = self.selected;
        let context = self.context.clone();
        let more = Button::new("types-more")
            .small()
            .ghost()
            .icon(IconName::Ellipsis)
            .tooltip("More")
            .dropdown_menu(move |menu, _, _| {
                let Some(id) = selected else {
                    return menu;
                };
                let copy = context.program.clone();
                let delete_context = context.clone();
                let pack = weak.clone();
                let duplicate = weak.clone();
                menu.item(
                    PopupMenuItem::new(format!("Copy {kind} as C"))
                        .on_click(move |_, _, cx| copy_as_c(&copy, id, cx)),
                )
                .item(
                    PopupMenuItem::new(format!("Duplicate {kind}"))
                        .disabled(!ready)
                        .on_click(move |_, window, cx| {
                            let _ = duplicate.update(cx, |this, cx| this.duplicate(id, window, cx));
                        }),
                )
                .when(record, |menu| {
                    menu.item(PopupMenuItem::new("Pack fields").disabled(!ready).on_click(
                        move |_, window, cx| {
                            let _ = pack.update(cx, |this, cx| this.pack(window, cx));
                        },
                    ))
                })
                .separator()
                .item(
                    PopupMenuItem::new(format!("Delete {kind}"))
                        .danger()
                        .disabled(!ready)
                        .on_click(move |_, window, cx| {
                            delete(delete_context.clone(), id, window, cx)
                        }),
                )
            });
        let muted = |text: &'static str| {
            div()
                .flex_shrink_0()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(text)
        };
        div()
            .flex()
            .flex_col()
            .gap_1p5()
            .px_3()
            .pt_2p5()
            .pb_2()
            .border_b_1()
            .border_color(theme.border)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .w(px(52.))
                            .flex_shrink_0()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(kind),
                    )
                    .child(
                        Input::new(&self.name)
                            .small()
                            .flex_1()
                            .min_w(px(96.))
                            .max_w(px(360.))
                            .disabled(!ready),
                    )
                    .when(sized, |row| {
                        row.child(muted("Size"))
                            .child(Input::new(&self.size).small().w(px(76.)).disabled(!ready))
                    })
                    .when_some(
                        match def.kind {
                            TypeKind::Enum { flags, .. } => Some(flags),
                            _ => None,
                        },
                        |row, flags| {
                            row.child(
                                Checkbox::new("type-flags")
                                    .label("Flags")
                                    .checked(flags)
                                    .disabled(!ready)
                                    .tooltip("Values combine members with |")
                                    .on_click(cx.listener(|this, checked: &bool, window, cx| {
                                        this.set_flags(*checked, window, cx)
                                    })),
                            )
                        },
                    )
                    .child(div().flex_1())
                    .child(tabs)
                    .child(more),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .w(px(52.))
                            .flex_shrink_0()
                            .text_xs()
                            .font_family(cx.theme().mono_font_family.clone())
                            .text_color(theme.muted_foreground)
                            .child("//"),
                    )
                    .child(Input::new(&self.comment).small().flex_1().disabled(!ready)),
            )
    }

    fn notices(
        &self,
        table: &TypeTable,
        id: TypeId,
        def: &TypeDef,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let problems = table.problems(id, def, self.layout());
        let message = match (&self.error, problems.first()) {
            (Some(error), _) => Some((alerts::Tone::Error, error.clone())),
            (None, Some(problem)) => {
                let at = problem
                    .field
                    .and_then(|i| def.kind.fields().get(i))
                    .map(|f| format!("{}: ", f.name))
                    .unwrap_or_default();
                let more = match problems.len() {
                    1 => String::new(),
                    n => format!(" ({} more)", n - 1),
                };
                Some((
                    alerts::Tone::Warning,
                    format!("{at}{}{more}", problem.message),
                ))
            }
            _ => None,
        }?;
        Some(div().child(alerts::strip(
            message.0,
            None,
            message.1,
            alerts::Density::Compact,
            cx,
        )))
    }

    fn layout_view(
        &self,
        table: &TypeTable,
        id: TypeId,
        def: &TypeDef,
        ready: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let theme = cx.theme().clone();
        let mut body = div().flex().flex_col().flex_1().min_h_0();

        match &def.kind {
            TypeKind::Struct { .. } | TypeKind::Union { .. } | TypeKind::Enum { .. } => {
                if let Some(bar) = self.layout_bar(table, def, cx) {
                    body = body.child(bar);
                }
                body = body.child(self.grid(table, id, def, window, cx));
                let summary = match &def.kind {
                    TypeKind::Enum { members, .. } => count(members.len(), "member"),
                    kind => count(kind.fields().len(), "field"),
                };
                let provenance = match &def.provenance {
                    Provenance::User => None,
                    Provenance::Adopted(from) => Some(format!("Adopted from engine type {from}")),
                    Provenance::Imported(from) => Some(format!("Imported from {from}")),
                };
                body.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_3()
                        .h(px(26.))
                        .px_3()
                        .border_t_1()
                        .border_color(theme.border)
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_ellipsis()
                                .whitespace_nowrap()
                                .child("Type or double-click to edit a cell"),
                        )
                        .when_some(provenance, |bar, note| {
                            bar.child(div().flex_shrink_0().child(note))
                        })
                        .child(div().flex_shrink_0().child(summary)),
                )
            }
            TypeKind::Typedef(_) => body.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .py_3()
                    .child(
                        div()
                            .w(px(52.))
                            .flex_shrink_0()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child("Aliases"),
                    )
                    .child(self.target_field(ready, cx)),
            ),
            kind => body.child(
                div()
                    .p_3()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(match kind {
                        TypeKind::Function(_) => "Edit function signatures in the C view.",
                        _ => "An opaque type has a name and, optionally, a size. Give it fields in the C view.",
                    }),
            ),
        }
    }

    fn c_view(&self, ready: bool, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme().clone();
        let changed = self.code.read(cx).value().as_ref() != self.code_shown;
        div()
            .key_context("TypesCode")
            .on_action(cx.listener(move |this, _: &ApplyCode, window, cx| {
                if ready && changed {
                    this.apply_c(window, cx);
                }
            }))
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .child(Editor::new(&self.code).h_full().bordered(false)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .py_1p5()
                    .border_t_1()
                    .border_color(theme.border)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child("// lines above a type describe it; /* 0x10 */ fixes a field's offset"),
                    )
                    .child(
                        Button::new("types-c-revert")
                            .small()
                            .ghost()
                            .label("Revert")
                            .disabled(!changed)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.error = None;
                                this.code_shown.clear();
                                this.loaded = None;
                                this.load(window, cx);
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("types-c-apply")
                            .small()
                            .primary()
                            .label("Apply")
                            .tooltip(format!("Apply ({COMMAND_KEY}S)"))
                            .disabled(!ready || !changed)
                            .on_click(cx.listener(|this, _, window, cx| this.apply_c(window, cx))),
                    ),
            )
    }
}

impl TypesWindow {
    /// Renders the target of a typedef, with type-name completion under it.
    fn target_field(&self, ready: bool, cx: &mut Context<Self>) -> Div {
        div().flex_1().max_w(px(420.)).child(
            Input::new(&self.target)
                .small()
                .w_full()
                .font_family(cx.theme().mono_font_family.clone())
                .disabled(!ready)
                .list(&self.target_types),
        )
    }
}

impl Render for TypesWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // A narrow window shrinks the sidebar before the editor.
        let total = f32::from(window.viewport_size().width);
        let sidebar = (total * 0.28).clamp(160., 260.);
        self.widths = (sidebar, total - sidebar);

        if std::mem::take(&mut self.stale) {
            cx.defer_in(window, |this, window, cx| this.reload(window, cx));
        }
        let types = self.sorted(cx);
        let ready = self.ready(cx);
        let table = self.table(cx);
        let radii = gpui_kit::component::window_corner_radii(window, cx);
        let theme = cx.theme().clone();
        let current = self.current(cx);
        let main =
            match &current {
                _ if self.import.is_some() => self.import_view(cx),
                Some((id, def)) => {
                    let body = match self.view {
                        View::Layout => self.layout_view(&table, *id, def, ready, window, cx),
                        View::C => self.c_view(ready, cx),
                    };
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(self.header(def, ready, cx))
                        .children(self.notices(&table, *id, def, cx))
                        .child(body)
                }
                None => div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .when_some(self.error.clone(), |main, error| {
                        main.child(alerts::strip(
                            alerts::Tone::Error,
                            None,
                            error,
                            alerts::Density::Compact,
                            cx,
                        ))
                    })
                    .child(div().flex_1().flex().items_center().justify_center().child(
                        div().text_sm().text_color(theme.muted_foreground).child(
                            if types.is_empty() {
                                "Create a type with New."
                            } else {
                                "Select a type."
                            },
                        ),
                    )),
            };
        let undo = knowledge::snapshot(&self.image, cx)
            .and_then(|d| d.undo_label().map(|l| l.to_string()));
        div()
            .key_context("TypesWindow")
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .bg(theme.background)
            .text_color(theme.foreground)
            .rounded_tl(radii.top_left)
            .rounded_tr(radii.top_right)
            .rounded_bl(radii.bottom_left)
            .rounded_br(radii.bottom_right)
            .on_action(cx.listener(|this, _: &CloseTypes, window, cx| {
                // Escape undoes the nearest thing first: a multiple selection,
                // then the Import page, then the window.
                if !this.marked.is_empty() {
                    this.marked.clear();
                    this.anchor = None;
                    cx.notify();
                } else if this.import.take().is_some() {
                    this.error = None;
                    cx.notify();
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
                    .border_color(theme.border)
                    .child(
                        div()
                            .id("types-drag")
                            .flex_1()
                            .text_sm()
                            .child(self.title.clone())
                            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                                window.start_window_move();
                                cx.stop_propagation();
                            }),
                    )
                    .child(
                        Button::new("types-undo")
                            .small()
                            .ghost()
                            .icon(IconName::Undo)
                            .when_some(undo.clone(), |button, label| {
                                button.tooltip(format!("Undo {}", label.to_lowercase()))
                            })
                            .disabled(!ready || undo.is_none())
                            .on_click(cx.listener(|this, _, _, cx| {
                                knowledge::undo(this.context.clone(), cx);
                            })),
                    )
                    .child(
                        Button::new("close-types")
                            .small()
                            .ghost()
                            .icon(IconName::Close)
                            .tooltip("Close")
                            .on_click(|_, window, _| window.remove_window()),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .child(self.sidebar(&types, ready, cx))
                    .child(main),
            )
    }
}
