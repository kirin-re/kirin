//! The status bar's program and address segments: the program segment
//! searches the project's programs (a static library's members), the address
//! segment opens Go to.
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
use kirin_application::analysis::open::OpenRequest;

impl Workspace {
    /// The active program's name; a search over the project's programs
    /// when it has several, like the tab search.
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
        // The name the project gives it, which tells apart files of one name.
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
        // Open programs say so; the others open when picked.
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
        // A segment like its neighbours, not a button: the bar's text size,
        // padding and colours, the whole height, and a hover like the address.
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
        // Stretched, not centred: the popover's trigger wrapper takes the full
        // height, so the button's hover and click area fill the cell.
        base.items_stretch()
            .child(search_popover::render(
                search_popover::Options {
                    id: "status-program-search".into(),
                    // Above the cell, as the status bar sits at the window's bottom.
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

    /// The cursor's address (and selection); clicking it opens Go to.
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

    /// Focuses a view of the program `image`, opening one when none is
    /// open: another member of the active project.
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
                        kirin_application::project::ProjectProgram {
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
