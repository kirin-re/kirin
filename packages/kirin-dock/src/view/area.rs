//! State shared by all the views of one shown dock, including any drag in progress.

use std::collections::HashMap;

use zgui::prelude::*;

use crate::PanelId;
use crate::dock::Dock;
use crate::model::targets::Px;
use crate::model::tree::NodeId;
use crate::view::drag::Drag;

/// The elements a drag is aimed at, by what they show.
#[derive(Default)]
pub(crate) struct Refs {
    pub tabs: HashMap<PanelId, NodeRef>,
    pub strips: HashMap<NodeId, NodeRef>,
    pub frames: HashMap<NodeId, NodeRef>,
}

/// One dock as shown in one window.
///
/// Every field is a handle, so the area is `Copy` and passed to every part of it.
#[derive(Copy, Clone)]
pub(crate) struct Area {
    pub dock: Dock,
    /// The element everything is placed in.
    pub field: NodeRef,
    /// The empty center's placeholder.
    pub empty: NodeRef,
    pub refs: StoredValue<Refs, LocalStorage>,
    pub drag: RwSignal<Option<Drag>, LocalStorage>,
    /// A divider is being dragged, so nothing glides meanwhile.
    pub gesture: RwSignal<bool, LocalStorage>,
    /// Size of the dock in CSS pixels, as last measured by layout. The arrangement is resolved
    /// against it.
    pub size: Signal<(f64, f64), LocalStorage>,
    /// The layout changed since the field last resized, so placed elements glide.
    pub glide: RwSignal<bool, LocalStorage>,
    /// The window's size in CSS pixels, to tell a release outside it.
    pub window: Option<Signal<(f32, f32), LocalStorage>>,
}

impl Area {
    pub fn new(dock: Dock) -> Self {
        let window = try_use_window().map(|window| {
            let size = window.size();
            Signal::derive_local(move || {
                let size = size.get();
                (size.width.0, size.height.0)
            })
        });
        let field = NodeRef::new();
        let observed = field.observe_border_size();
        // Before the first layout, the window's size stands in.
        let guess = window.unwrap_or_else(|| Signal::stored_local((1280.0, 800.0)));
        let size = Signal::derive_local(move || {
            let scale = field.scale().max(0.1);
            match observed.get() {
                Some(size) => (
                    f64::from(size.width.0 / scale),
                    f64::from(size.height.0 / scale),
                ),
                None => {
                    let (w, h) = guess.get();
                    (f64::from(w), f64::from(h))
                }
            }
        });
        Self {
            dock,
            field,
            empty: NodeRef::new(),
            refs: StoredValue::new_local(Refs::default()),
            drag: RwSignal::new_local(None),
            gesture: RwSignal::new_local(false),
            size,
            glide: RwSignal::new_local(false),
            window,
        }
    }

    /// Returns the field's rectangle in window CSS pixels, from the last frame.
    pub fn field_px(self) -> Option<Px> {
        px_of(self.field)
    }

    /// Registers `node` under `key` in one of the maps of [`Refs`].
    ///
    /// The registration lasts as long as the calling component lives.
    pub fn register<K: std::hash::Hash + Eq + Copy + 'static>(
        self,
        key: K,
        node: NodeRef,
        map: fn(&mut Refs) -> &mut HashMap<K, NodeRef>,
    ) {
        self.refs.update_value(|r| {
            map(r).insert(key, node);
        });
        let refs = self.refs;
        on_cleanup_local(move || {
            refs.try_update_value(|r| {
                let map = map(r);
                if map.get(&key) == Some(&node) {
                    map.remove(&key);
                }
            });
        });
    }

    /// Returns the registered element under `key`, measured.
    pub fn measure<K: std::hash::Hash + Eq>(
        self,
        key: &K,
        map: fn(&Refs) -> &HashMap<K, NodeRef>,
    ) -> Option<Px> {
        self.refs
            .with_value(|r| map(r).get(key).copied())
            .and_then(px_of)
    }
}

/// Returns an element's rectangle in window CSS pixels, from the last frame.
pub(crate) fn px_of(node: NodeRef) -> Option<Px> {
    let scale = node.scale().max(0.1);
    node.window_bounds().map(|b| Px {
        x: b.origin.x.0 / scale,
        y: b.origin.y.0 / scale,
        w: b.size.width.0 / scale,
        h: b.size.height.0 / scale,
    })
}

/// Returns a flag as a selector-visible attribute, present when true.
pub(crate) fn flag(on: bool) -> Option<String> {
    on.then(|| "true".to_owned())
}
