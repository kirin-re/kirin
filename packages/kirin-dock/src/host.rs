//! Defines what the host application supplies for each panel, which the dock does not know.

use std::rc::Rc;

use zgui::prelude::*;

use crate::PanelId;

/// Callback for a press on the empty space of a tab bar.
pub type BarPressed = Rc<dyn Fn(&mut EventCx<'_, events::PointerDown>)>;

/// Callbacks through which a dock asks its host about panels and reports what the user did.
///
/// The dock only knows panels by id, so the host describes them. `title`, `tooltip`, `detail` and
/// `modified` are called inside tracked closures, so any signals they read keep the tab bars up to
/// date. `content` and `menu` build views. The other callbacks are notifications and run without
/// tracking.
pub struct DockHost {
    /// A panel's tab title.
    pub title: Rc<dyn Fn(PanelId) -> String>,
    /// Returns the explanation shown when hovering a panel's tab, if any.
    pub tooltip: Rc<dyn Fn(PanelId) -> Option<String>>,
    /// A second line for a panel in the tab search ("in project.kirin").
    pub detail: Rc<dyn Fn(PanelId) -> Option<String>>,
    /// Returns true if a panel has unsaved changes, so its tab shows a dot instead of a close
    /// button.
    pub modified: Rc<dyn Fn(PanelId) -> bool>,
    /// Builds a panel's view.
    ///
    /// It is built when the panel is first shown in this dock and kept while the panel moves within
    /// it. Moving it to another dock builds it again, so a panel keeps its state outside its view.
    pub content: Rc<dyn Fn(PanelId) -> AnyView>,
    /// Asks the host to close a panel, which may first ask about unsaved changes.
    ///
    /// The close button, a middle click, the group menu and the tab search all ask for it. The host
    /// then calls [`Dock::remove`] to take the panel out.
    ///
    /// [`Dock::remove`]: crate::Dock::remove
    pub close: Rc<dyn Fn(PanelId)>,
    /// Builds the host's items for the menu of a panel's group. They appear above the dock's own
    /// items.
    ///
    /// The items are `zgui_ui` `MenuItem`s and `MenuSeparator`s, built each time the menu opens.
    /// The dock puts a separator after them, so they neither start nor end with one.
    pub menu: Rc<dyn Fn(PanelId) -> AnyView>,
    /// The focused panel changed: a click inside it, a tab chosen, a panel activated.
    pub focused: Rc<dyn Fn(PanelId)>,
    /// Called when a tab is dragged out of the window and released there.
    ///
    /// The position is in CSS pixels relative to the window, and lies outside its bounds. The host
    /// may detach the panel into a new window.
    pub dropped_outside: Rc<dyn Fn(PanelId, (f32, f32))>,
    /// Handles a press on a tab bar outside its tabs and controls.
    ///
    /// A window with no title bar moves from there.
    pub bar_pressed: Option<BarPressed>,
    /// Handles a panel being shown and given the focus.
    ///
    /// This happens when a tab is chosen, or a panel is added or moved. The host moves the keyboard
    /// focus into its content.
    pub activated: Rc<dyn Fn(PanelId)>,
    /// Returns true if a panel may be closed right now.
    ///
    /// A panel that may not be closed has no close button, and Close is disabled in its group menu.
    pub closable: Rc<dyn Fn(PanelId) -> bool>,
    /// Builds what starts the tab bar in the dock's top left corner.
    ///
    /// A window with no title bar puts the window buttons the desktop places first there.
    pub start_corner: Option<Rc<dyn Fn() -> AnyView>>,
    /// Builds what ends the controls in the dock's top right corner.
    ///
    /// A window with no title bar puts the window buttons the desktop places last there.
    pub end_corner: Option<Rc<dyn Fn() -> AnyView>>,
}

impl DockHost {
    /// Creates a host that names, builds and closes panels.
    ///
    /// `title` names panels, `content` builds their views and `close` closes them. The other
    /// callbacks do nothing until set with the `with_*` methods.
    pub fn new(
        title: impl Fn(PanelId) -> String + 'static,
        content: impl Fn(PanelId) -> AnyView + 'static,
        close: impl Fn(PanelId) + 'static,
    ) -> Self {
        Self {
            title: Rc::new(title),
            tooltip: Rc::new(|_| None),
            detail: Rc::new(|_| None),
            modified: Rc::new(|_| false),
            content: Rc::new(content),
            close: Rc::new(close),
            menu: Rc::new(|_| AnyView::new(())),
            focused: Rc::new(|_| {}),
            dropped_outside: Rc::new(|_, _| {}),
            bar_pressed: None,
            start_corner: None,
            end_corner: None,
            closable: Rc::new(|_| true),
            activated: Rc::new(|_| {}),
        }
    }

    /// Sets [`DockHost::tooltip`].
    #[must_use]
    pub fn with_tooltip(mut self, tooltip: impl Fn(PanelId) -> Option<String> + 'static) -> Self {
        self.tooltip = Rc::new(tooltip);
        self
    }

    /// Sets [`DockHost::detail`].
    #[must_use]
    pub fn with_detail(mut self, detail: impl Fn(PanelId) -> Option<String> + 'static) -> Self {
        self.detail = Rc::new(detail);
        self
    }

    /// Sets [`DockHost::modified`].
    #[must_use]
    pub fn with_modified(mut self, modified: impl Fn(PanelId) -> bool + 'static) -> Self {
        self.modified = Rc::new(modified);
        self
    }

    /// Sets [`DockHost::menu`].
    #[must_use]
    pub fn with_menu(mut self, menu: impl Fn(PanelId) -> AnyView + 'static) -> Self {
        self.menu = Rc::new(menu);
        self
    }

    /// Sets [`DockHost::focused`].
    #[must_use]
    pub fn with_focused(mut self, focused: impl Fn(PanelId) + 'static) -> Self {
        self.focused = Rc::new(focused);
        self
    }

    /// Sets [`DockHost::bar_pressed`].
    #[must_use]
    pub fn with_bar_pressed(
        mut self,
        pressed: impl Fn(&mut EventCx<'_, events::PointerDown>) + 'static,
    ) -> Self {
        self.bar_pressed = Some(Rc::new(pressed));
        self
    }

    /// Sets [`DockHost::activated`].
    #[must_use]
    pub fn with_activated(mut self, activated: impl Fn(PanelId) + 'static) -> Self {
        self.activated = Rc::new(activated);
        self
    }

    /// Sets [`DockHost::closable`].
    #[must_use]
    pub fn with_closable(mut self, closable: impl Fn(PanelId) -> bool + 'static) -> Self {
        self.closable = Rc::new(closable);
        self
    }

    /// Sets [`DockHost::start_corner`].
    #[must_use]
    pub fn with_start_corner(mut self, corner: impl Fn() -> AnyView + 'static) -> Self {
        self.start_corner = Some(Rc::new(corner));
        self
    }

    /// Sets [`DockHost::end_corner`].
    #[must_use]
    pub fn with_end_corner(mut self, corner: impl Fn() -> AnyView + 'static) -> Self {
        self.end_corner = Some(Rc::new(corner));
        self
    }

    /// Sets [`DockHost::dropped_outside`].
    #[must_use]
    pub fn with_dropped_outside(mut self, dropped: impl Fn(PanelId, (f32, f32)) + 'static) -> Self {
        self.dropped_outside = Rc::new(dropped);
        self
    }
}
