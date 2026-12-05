//! Renders the program and address segments of the status bar.
//!
//! The program segment searches the programs of the project, such as the members of a
//! static library. The address segment opens Go to.

use crate::{
    keybindings, panel_hub,
    widgets::{alerts, search_popover},
    workspace::Workspace,
};
use gpui_kit::{
    component::{
        ActiveTheme, Icon, IconName, Sizable,
        button::{Button, ButtonCustomVariant, ButtonRounded, ButtonVariants},
        tooltip::Tooltip,
    },
    prelude::FluentBuilder,
    *,
};
use kirin_app::analysis::open::OpenRequest;

impl Workspace {
    /// Renders the name of the active program.
    ///
    /// When the project has several programs, the name opens a search over them, like the
    /// tab search.
    pub(super) fn program_segment(
        &self,
        image: &str,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let programs: Vec<(String, String)> = panel_hub::hub(cx)
            .read(cx)
            .knowledge
            .get(image)
            .filter(|project| project.images.len() > 1)
            .map(|project| {
                project
                    .images
                    .iter()
                    .map(|image| {
                        let label = project
                            .names
                            .get(image)
                            .cloned()
                            .unwrap_or_else(|| project.title());
                        (image.clone(), label)
                    })
                    .collect()
            })
            .unwrap_or_default();
        // Uses the name from the project, which tells apart files with the same name.
        let name = programs
            .iter()
            .find(|(program, _)| program == image)
            .map_or(name, |(_, label)| label.clone());
        let base = div()
            .h_full()
            .flex()
            .border_r_1()
            .border_color(cx.theme().status_bar_border)
            .max_w(px(260.))
            .min_w_0()
            .overflow_hidden()
            .text_color(cx.theme().foreground);
        if programs.is_empty() {
            return base.items_center().px_3().child(name).into_any_element();
        }

        // Programs that are not open are marked, and they open when picked.
        let open: std::collections::HashSet<String> = panel_hub::hub(cx)
            .read(cx)
            .contexts
            .values()
            .map(|context| context.program.image.clone())
            .collect();
        let workspace = cx.entity().downgrade();
        let entries = programs
            .into_iter()
            .enumerate()
            .map(|(key, (program, label))| {
                let workspace = workspace.clone();
                let checked = program == image;
                let detail = (!open.contains(&program)).then(|| "Not open".into());
                search_popover::Entry::new(key as u64, label, move |window, cx| {
                    let program = program.clone();
                    let _ = workspace.update(cx, |this, cx| this.show_program(program, window, cx));
                })
                .detail(detail)
                .checked(checked)
            })
            .collect();
        // Styled like the neighboring segments instead of a button: the text size, padding
        // and colors of the bar, the full height, and the hover of the address segment.
        let look = ButtonCustomVariant::new(cx)
            .foreground(cx.theme().foreground)
            .hover(cx.theme().muted)
            .active(cx.theme().muted);
        let trigger = Button::new("status-program")
            .custom(look)
            .xsmall()
            .rounded(ButtonRounded::None)
            .h_full()
            .px_3()
            .min_w_0()
            .label(name)
            .child(
                Icon::new(IconName::ChevronUp)
                    .size_3()
                    .text_color(cx.theme().muted_foreground),
            )
            .tooltip("Switch to another file of this project");
        // Stretched instead of centered, so the popover trigger wrapper takes the full height
        // and the hover and click area of the button fill the cell.
        base.items_stretch()
            .child(search_popover::render(
                search_popover::Options {
                    id: "status-program-search".into(),
                    // Opens above the cell, because the status bar is at the bottom of the window.
                    anchor: Anchor::BottomLeft,
                    placeholder: "Search files in this project",
                    empty: "No file matches this search.",
                    close_label: "",
                },
                trigger,
                entries,
                window,
                cx,
            ))
            .into_any_element()
    }

    /// Renders the cursor address and selection. Clicking the segment opens Go to.
    pub(super) fn address_segment(
        &self,
        text: String,
        wide: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let tooltip = match keybindings::first_text("kirin.find", cx) {
            Some(key) => format!("Go to address or symbol ({key})"),
            None => "Go to address or symbol".into(),
        };
        div()
            .id("status-address")
            .h_full()
            .flex()
            .items_center()
            .px_3()
            .border_r_1()
            .border_color(cx.theme().status_bar_border)
            .font_family(cx.theme().mono_font_family.clone())
            .min_w_0()
            .overflow_hidden()
            .when(wide, |segment| segment.flex_shrink_0())
            .cursor_pointer()
            .hover(|segment| segment.bg(cx.theme().muted))
            .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
            .on_click(
                cx.listener(|this, _, window, cx| this.execute_command("kirin.find", window, cx)),
            )
            .child(text)
            .into_any_element()
    }

    /// Focuses a view of the program `image` from the active project.
    ///
    /// If no view of that program is open, loads the program and opens a view for it.
    pub(super) fn show_program(
        &mut self,
        image: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let open = panel_hub::hub(cx)
            .read(cx)
            .contexts
            .values()
            .any(|context| context.program.image == image);
        if open {
            self.reveal_project(&image, window, cx);
            return;
        }
        let Some((program, file)) =
            panel_hub::hub(cx)
                .read(cx)
                .knowledge
                .get(&image)
                .and_then(|project| {
                    Some((
                        kirin_app::project::ProjectProgram {
                            image: image.clone(),
                            name: project.names.get(&image).cloned().unwrap_or_default(),
                            source: project.sources.get(&image)?.clone(),
                            raw: None,
                            member: project.members.get(&image).cloned(),
                            analysis: project.analyses.get(&image).cloned(),
                            manual: project.manual.contains(&image),
                        },
                        project.file.clone(),
                    ))
                })
        else {
            return;
        };
        let request = OpenRequest::default();
        let work = cx.background_executor().spawn(async move {
            let (opened, pending) = request.load_program(&program)?;
            Ok::<_, String>((opened.prepare()?, pending))
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = work.await;
            let _ = this.update_in(cx, |this, window, cx| match result {
                Ok((prepared, pending)) => {
                    let target = super::import_target::imported(&prepared);
                    this.open_analyzed(prepared, file, window, cx);

                    if let Some(options) = pending {
                        crate::project::analysis::start(
                            vec![target],
                            crate::project::analysis::Choice {
                                options,
                                scan_folder: false,
                            },
                            cx,
                        );
                    }
                }
                Err(error) => alerts::toast(window, alerts::Tone::Error, error, cx),
            });
        })
        .detach();
    }
}
