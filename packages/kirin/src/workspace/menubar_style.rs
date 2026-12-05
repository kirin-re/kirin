//! Sizes and styles the in-window menubar used on Linux and Windows.
//!
//! When the title bar has no room for the menus, they collapse into a single button.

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

/// Measurements that decide whether the menus fit beside the wordmark.
///
/// Both widths come from the layout of the previous frame:
///
/// - `natural` is the width of the menus, measured from a hidden copy so it is known while
///   collapsed too.
/// - `available` is the room that the title bar leaves for them.
#[derive(Default)]
pub struct Fit {
    natural: Cell<f32>,
    available: Cell<f32>,
    collapsed: Cell<bool>,
}

impl Fit {
    fn decide(&self) -> bool {
        let (natural, available) = (self.natural.get(), self.available.get());

        // Shows the bar until both widths have been measured.
        natural > 0. && available > 0. && natural > available
    }
}

impl Fit {
    /// Returns `true` if the menus collapse into [`overflow`] this frame.
    ///
    /// Collapsing puts that button at the start of the title bar, which leaves the menus a
    /// little less room. A window therefore has to grow past the width where the menus
    /// collapsed before they show again, so the bar never flickers between the two states.
    pub fn collapsed(&self) -> bool {
        let collapsed = self.decide();
        self.collapsed.set(collapsed);
        collapsed
    }
}

/// Creates a single button holding every menu, for a title bar too narrow for the menubar.
///
/// Place it first in the title bar. From there, a submenu has room beside its menu even
/// in the narrowest window.
pub fn overflow(menus: &[OwnedMenu]) -> impl IntoElement {
    let menus: Rc<[OwnedMenu]> = menus.into();

    // Uses the key context and text scale of the menubar, so the menus show their keys and
    // match its size.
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

/// Renders the menubar slot of the title bar.
///
/// The slot holds the menubar unless `collapsed`, and always holds the measurements that
/// decide whether it collapses.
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

    // Command keys are also bound in this context, so the menus show them wherever focus is.
    // See `keybindings::MENU_CONTEXT`.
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

/// Renders a hidden copy of the menu titles that measures the natural menubar width.
///
/// The titles are laid out the same way as in `AppMenuBar`, but clipped away. When the
/// measurement changes the collapse decision, the window redraws on the next frame.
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

/// Adds `items` to `popup`, matching what `AppMenuBar` shows for a menu.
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

/// Element that scales its child to 13/14 of the window rem size.
///
/// The small buttons of `AppMenuBar` use 0.875rem text and expose no style override.
/// Scaling rem locally turns their 14 px labels into 13 px labels, while panel typography
/// and the rest of the application keep their own scale.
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
