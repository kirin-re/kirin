//! Adjusts menu bar sizing and styling.
use gpui_kit::{component::menu::AppMenuBar, *};

pub fn render(menu: Entity<AppMenuBar>) -> impl IntoElement {
    // Command keys are bound in this context too, so the menus show them
    // wherever focus is (`keybindings::MENU_CONTEXT`).
    div()
        .key_context(crate::keybindings::MENU_CONTEXT)
        .size_full()
        .opacity(0.9)
        .child(MenuScale {
            child: menu.into_any_element(),
        })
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
