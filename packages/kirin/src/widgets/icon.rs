//! Lucide icons in the color of the surrounding text.
//!
//! Kirin draws Lucide icons in the color of the surrounding text. The icons are under the ISC
//! license, whose text is in `icons/LICENSE`.

use zgui::prelude::*;
use zgui_ui_icons::{IconSize, IconStyle, IconVariants};

/// Vendored icons, one constant per `icons/*.svg` file.
///
/// `square-function.svg` becomes `icons::SQUARE_FUNCTION`.
#[allow(
    dead_code,
    reason = "the vendored set is kept whole for the interface to draw from"
)]
pub mod icons {
    include!(concat!(env!("OUT_DIR"), "/icons.rs"));
}

/// Draws one of the vendored [`icons`].
///
/// Icons are hidden from assistive technology, so a label beside an icon must give the same
/// meaning.
#[component]
pub fn Icon(
    #[prop(into)] icon: Signal<&'static str, LocalStorage>,
    #[prop(into, optional)] class: Classes,
) -> impl IntoView {
    install_stylesheet("zui-icon", IconStyle::CSS);
    install_stylesheet(
        "kirin-icon",
        ".kirin-icon { --zgui-fill: none; --zgui-stroke: currentColor; --zgui-stroke-width: 2px; flex-shrink: 0; }",
    );
    let variants = IconVariants { size: IconSize::Sm };
    let semantics = Attrs::new().a11y_from(A11yBinding::new(Role::Image).hidden(true));
    view! {
        vector(
            class = variants.classes(),
            class = IconStyle::CLASS,
            class = "kirin-icon",
            attr:data-size = variants.data_attributes()[0].1,
            prop:svg = move || PropValue::from(icon.get()),
            {..semantics},
            class = class
        )
    }
}
