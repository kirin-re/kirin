//! The in-window menubar (Linux and Windows): its sizing and styling, and
//! collapsing it into one button when the title bar has no room for it.
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    component::{
        Icon, IconName, Sizable,
        button::{Button, ButtonVariants},
        menu::{AppMenuBar, DropdownMenu, PopupMenu, PopupMenuItem},
    },
    *,
};
use std::{cell::Cell, rc::Rc};

/// Whether the menus fit beside the wordmark, from the last frame's layout:
/// the menus' own width (measured from a hidden copy, so it is known while
/// collapsed too) and the room the title bar leaves them.
#[derive(Default)]
pub struct Fit {
    natural: Cell<f32>,
    available: Cell<f32>,
    collapsed: Cell<bool>,
}

impl Fit {
    fn decide(&self) -> bool {
        let (natural, available) = (self.natural.get(), self.available.get());
        // Nothing measured yet: show the bar.
        natural > 0. && available > 0. && natural > available
    }
}

impl Fit {
    /// Whether the menus collapse into [`overflow`] this frame. Collapsing
    /// moves that button to the start of the title bar, so the menus have
    /// a little less room while collapsed: a window has to grow past the
    /// point where they collapsed to show them again, never flickering
    /// between the two.
    pub fn collapsed(&self) -> bool {
        let collapsed = self.decide();
        self.collapsed.set(collapsed);
        collapsed
    }
}

/// The button holding every menu, for a title bar too narrow for them. Put
/// it first: from there, a submenu has room beside its menu even in the
/// narrowest window.
pub fn overflow(menus: &[OwnedMenu]) -> impl IntoElement {
    let menus: Rc<[OwnedMenu]> = menus.into();
    // In the menubar's key context, so the menus show their keys, and at
    // its size.
    div()
        .key_context(crate::keybindings::MENU_CONTEXT)
        .flex_shrink_0()
        .child(MenuScale {
            child: Button::new("menubar-overflow")
                .small()
                .ghost()
                .compact()
                .icon(Icon::new(IconName::Menu))
                .tooltip("Menus")
                .accessibility_label("Menus")
                .dropdown_menu(move |mut popup, window, cx| {
                    for menu in menus.iter() {
                        let items = menu.items.clone();
                        popup = popup.submenu(
                            menu.name.clone(),
                            window,
                            cx,
                            move |popup, window, cx| with_items(popup, &items, window, cx),
                        );
                    }
                    popup
                })
                .into_any_element(),
        })
}

/// The menubar's place in the title bar: the menubar unless `collapsed`,
/// and always the measurements that decide it.
pub fn render(
    menu_bar: Entity<AppMenuBar>,
    menus: &[OwnedMenu],
    fit: &Rc<Fit>,
    collapsed: bool,
) -> impl IntoElement {
    let available = {
        let fit = fit.clone();
        canvas(
            move |bounds, _, _| fit.available.set(f32::from(bounds.size.width)),
            |_, _, _, _| {},
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
    };
    // Command keys are bound in this context too, so the menus show them
    // wherever focus is (`keybindings::MENU_CONTEXT`).
    div()
        .key_context(crate::keybindings::MENU_CONTEXT)
        .size_full()
        .relative()
        .opacity(0.9)
        .child(available)
        .child(MenuScale {
            child: div()
                .size_full()
                .relative()
                .child(measure(menus, fit))
                .when(!collapsed, |this| this.child(menu_bar))
                .into_any_element(),
        })
}

/// A copy of the menubar's titles, laid out as `AppMenuBar` lays them out
/// but clipped away, whose width is the bar's. Once both widths are known,
/// a change of mind draws again.
fn measure(menus: &[OwnedMenu], fit: &Rc<Fit>) -> impl IntoElement {
    let fit = fit.clone();
    div()
        .absolute()
        .top_0()
        .left_0()
        .size_0()
        .overflow_hidden()
        .child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .flex()
                .gap_x_1()
                .whitespace_nowrap()
                .children(menus.iter().enumerate().map(|(index, menu)| {
                    Button::new(("menubar-measure", index))
                        .small()
                        .py_0p5()
                        .compact()
                        .ghost()
                        .label(menu.name.clone())
                }))
                .child(
                    canvas(
                        move |bounds, window, _| {
                            fit.natural.set(f32::from(bounds.size.width));
                            if fit.decide() != fit.collapsed.get() {
                                window.on_next_frame(|window, _| window.refresh());
                            }
                        },
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full(),
                ),
        )
}

/// `items` as popup menu items: what `AppMenuBar` shows, in one menu.
fn with_items(
    mut popup: PopupMenu,
    items: &[OwnedMenuItem],
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    for item in items {
        popup = match item {
            OwnedMenuItem::Action {
                name,
                action,
                checked,
                disabled,
                ..
            } => popup.item(
                PopupMenuItem::new(name.clone())
                    .action(action.boxed_clone())
                    .disabled(*disabled)
                    .checked(*checked),
            ),
            OwnedMenuItem::Separator => popup.separator(),
            OwnedMenuItem::Submenu(menu) => {
                let items = menu.items.clone();
                popup.submenu(menu.name.clone(), window, cx, move |popup, window, cx| {
                    with_items(popup, &items, window, cx)
                })
            }
            OwnedMenuItem::SystemMenu(_) => popup,
        };
    }
    popup
}

// AppMenuBar's Small buttons use 0.875rem text and expose no style override.
// Scope their rem units locally: the normal 14px labels become 13px, while
// panel typography and the rest of the application's scale remain independent.
struct MenuScale {
    child: AnyElement,
}

impl Element for MenuScale {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let size = window.rem_size() * (13. / 14.);
        (
            window.with_rem_size(Some(size), |window| self.child.request_layout(window, cx)),
            (),
        )
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let size = window.rem_size() * (13. / 14.);
        window.with_rem_size(Some(size), |window| {
            self.child.prepaint(window, cx);
        });
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let size = window.rem_size() * (13. / 14.);
        window.with_rem_size(Some(size), |window| self.child.paint(window, cx));
    }
}
