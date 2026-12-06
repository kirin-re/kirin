//! Shows forms in popovers anchored at the item they edit, over the window that opens them.
//!
//! The focused panel publishes where its cursor item is with [`anchor`]. A form opens below
//! that item, or above it when there is more room there. Each window shows at most one form.
//! Opening another replaces it, unless the current form is saving.
//!
//! Escape, Cancel and moving focus out of the popover close it. After Escape, Cancel or a
//! save, focus returns to where it was when the form opened. [`field`] and [`buttons`] give the forms a common layout.

use gpui_kit::{
    component::{
        ActiveTheme, Disableable, ThemeStyled,
        button::{Button, ButtonVariants},
    },
    *,
};
use std::collections::HashMap;

actions!(form_popover, [CloseFormPopover]);

/// Place on screen that a form popover opens at.
#[derive(Clone, Copy, Debug)]
pub enum Anchor {
    /// Bounds of the item being edited. The popover opens below or above it.
    Item(Bounds<Pixels>),

    /// Bounds of a panel that has no item to point at. The popover opens near its top.
    Area(Bounds<Pixels>),
}

#[derive(Default)]
struct Forms {
    open: HashMap<WindowId, Entity<Frame>>,
    anchors: HashMap<WindowId, Anchor>,
}
impl Global for Forms {}

/// Installs the popover registry and the close key.
pub fn init(cx: &mut App) {
    cx.set_global(Forms::default());
    cx.bind_keys([KeyBinding::new(
        "escape",
        CloseFormPopover,
        Some("FormPopover"),
    )]);
}

/// Records `anchor` as the place where a form opened from `window` appears.
///
/// The focused panel calls this while it prepaints. A later call in the same frame wins, so a
/// panel can publish its area first and its cursor item after it.
pub fn anchor(anchor: Anchor, window: &Window, cx: &mut App) {
    cx.global_mut::<Forms>()
        .anchors
        .insert(window.window_handle().window_id(), anchor);
}

/// Returns an element that publishes the bounds of its parent as an anchor.
///
/// The element fills its parent, which must be `relative`. It publishes only while `focus`
/// contains the focus, which keeps a context menu of the panel from moving the anchor.
pub fn publisher(focus: FocusHandle, kind: fn(Bounds<Pixels>) -> Anchor) -> impl IntoElement {
    canvas(
        move |bounds, window, cx| {
            if focus.contains_focused(window, cx) {
                anchor(kind(bounds), window, cx);
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// Anchors forms opened from `window` at the mouse position.
///
/// A button that opens a form calls this first, so the popover appears below the button.
pub fn anchor_at_mouse(window: &Window, cx: &mut App) {
    let at = window.mouse_position();
    anchor(
        Anchor::Item(Bounds::new(at, size(px(1.), px(16.)))),
        window,
        cx,
    );
}

type Footer = Box<dyn Fn(&mut Window, &mut App) -> AnyElement>;
type Busy = Box<dyn Fn(&App) -> bool>;

/// Content that a form puts in its popover.
pub struct Content {
    view: AnyView,

    /// Builds the buttons along the bottom on each frame.
    footer: Option<Footer>,

    /// Returns `true` while the popover must stay open, such as during a save.
    busy: Option<Busy>,
}

impl Content {
    /// Creates the content around `view`.
    pub fn new(view: impl Into<AnyView>) -> Self {
        Self {
            view: view.into(),
            footer: None,
            busy: None,
        }
    }

    /// Sets the element drawn below the view.
    pub fn footer(
        mut self,
        footer: impl Fn(&mut Window, &mut App) -> AnyElement + 'static,
    ) -> Self {
        self.footer = Some(Box::new(footer));
        self
    }

    /// Sets why the form is busy, which keeps the popover open.
    pub fn busy(mut self, busy: impl Fn(&App) -> bool + 'static) -> Self {
        self.busy = Some(Box::new(busy));
        self
    }
}

/// Opens a form titled `title` that is `width` wide, at the anchor of `window`.
///
/// `build` creates the form and focuses its first field. Without an anchor, the popover
/// opens near the top of the window.
pub fn open(
    title: impl Into<SharedString>,
    width: Pixels,
    window: &mut Window,
    cx: &mut App,
    build: impl FnOnce(&mut Window, &mut App) -> Content + 'static,
) {
    let id = window.window_handle().window_id();
    if let Some(open) = cx.global::<Forms>().open.get(&id)
        && open.read(cx).busy(cx)
    {
        return;
    }
    let title = title.into();
    let anchor = cx.global::<Forms>().anchors.get(&id).copied();

    // Build the form once the current update ends. The caller, often a panel, may still be
    // updating what the form reads.
    window.defer(cx, move |window, cx| {
        let previous = window.focused(cx);
        let content = build(window, cx);
        let frame = cx.new(|cx| Frame {
            title,
            width,
            anchor,
            content,
            focus: cx.focus_handle(),
            previous,
            _focus_out: None,
        });
        let focus = frame.read(cx).focus.clone();
        let watched = frame.downgrade();
        let subscription = window.on_focus_out(&focus, cx, move |_, window, cx| {
            if !watched
                .upgrade()
                .is_some_and(|frame| !frame.read(cx).busy(cx))
            {
                return;
            }
            // Focus that moved to what the user clicked stays there. A field that gives up
            // focus on Escape leaves nothing focused, so focus returns as after Cancel.
            if window.focused(cx).is_some() {
                remove(window, cx);
            } else {
                close(window, cx);
            }
        });
        frame.update(cx, |frame, _| frame._focus_out = Some(subscription));
        cx.global_mut::<Forms>().open.insert(id, frame);
        window.refresh();
    });
}

/// Closes the form popover of `window` and returns focus to where it was.
pub fn close(window: &mut Window, cx: &mut App) {
    if let Some(previous) = remove(window, cx).and_then(|frame| frame.read(cx).previous.clone()) {
        window.focus(&previous, cx);
    }
}

// Removes the form popover of `window` without moving focus.
fn remove(window: &mut Window, cx: &mut App) -> Option<Entity<Frame>> {
    let id = window.window_handle().window_id();
    let frame = cx.global_mut::<Forms>().open.remove(&id);
    window.refresh();
    frame
}

/// Returns the open form popover of `window`, which the window root draws over its content.
pub fn layer(window: &Window, cx: &App) -> Option<AnyElement> {
    let frame = cx
        .global::<Forms>()
        .open
        .get(&window.window_handle().window_id())?
        .clone();
    let (anchor, width) = {
        let frame = frame.read(cx);
        (frame.anchor, frame.width)
    };
    let placed = match anchor {
        Some(Anchor::Item(item)) => anchored().attach(item, gpui_kit::Anchor::BottomLeft),
        Some(Anchor::Area(area)) => {
            anchored().position(point(area.center().x - width / 2., area.top() + AREA_INSET))
        }
        None => {
            let viewport = window.viewport_size();
            anchored().position(point((viewport.width - width) / 2., viewport.height / 5.))
        }
    };
    Some(
        deferred(
            placed
                .snap_to_window_with_margin(px(8.))
                .child(div().mt_1().child(frame)),
        )
        .with_priority(1)
        .into_any_element(),
    )
}

// Distance from the top of an area anchor to the popover.
const AREA_INSET: Pixels = px(48.);

/// Lays out a form field: `label` above `control`, and `hint` below it in muted text.
pub fn field(
    label: impl Into<SharedString>,
    control: impl IntoElement,
    hint: Option<SharedString>,
    cx: &App,
) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_1p5()
        .child(
            div()
                .text_sm()
                .font_weight(FontWeight::MEDIUM)
                .child(label.into()),
        )
        .child(control)
        .children(hint.map(|hint| {
            div()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(hint)
        }))
}

/// Lays out the footer buttons of a form.
///
/// `secondary` sits at the start of the footer, and Cancel and `primary` at the end. Cancel
/// closes the popover and is disabled while the form is `busy`.
pub fn buttons(secondary: Option<Button>, primary: Button, busy: bool) -> AnyElement {
    div()
        .flex()
        .flex_1()
        .items_center()
        .gap_2()
        .children(secondary)
        .child(div().flex_1())
        .child(
            Button::new("form-popover-cancel")
                .ghost()
                .label("Cancel")
                .disabled(busy)
                .on_click(|_, window, cx| close(window, cx)),
        )
        .child(primary)
        .into_any_element()
}

struct Frame {
    title: SharedString,
    width: Pixels,
    anchor: Option<Anchor>,
    content: Content,
    focus: FocusHandle,

    /// Focus when the form opened, which returns when it closes.
    previous: Option<FocusHandle>,
    _focus_out: Option<Subscription>,
}

impl Frame {
    fn busy(&self, cx: &App) -> bool {
        self.content.busy.as_ref().is_some_and(|busy| busy(cx))
    }
}

impl Render for Frame {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let footer = self
            .content
            .footer
            .as_ref()
            .map(|footer| footer(window, cx));
        let frame = cx.entity().downgrade();
        div()
            .key_context("FormPopover")
            .track_focus(&self.focus)
            // `close` reads the frame, so the handler holds no update of it.
            .on_action(move |_: &CloseFormPopover, window, cx| {
                if frame
                    .upgrade()
                    .is_some_and(|frame| !frame.read(cx).busy(cx))
                {
                    close(window, cx);
                }
            })
            // The popover floats over the panels, so it keeps the mouse to itself.
            .occlude()
            .w(self.width)
            .max_h(window.viewport_size().height * 0.8)
            .flex()
            .flex_col()
            .popover_style(cx)
            .child(
                div()
                    .flex_shrink_0()
                    .px_4()
                    .pt_3()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .child(self.title.clone()),
            )
            .child(
                div()
                    .id("form-popover-body")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px_4()
                    .py_3()
                    .child(self.content.view.clone()),
            )
            .children(footer.map(|footer| div().flex().flex_shrink_0().px_4().pb_3().child(footer)))
    }
}
