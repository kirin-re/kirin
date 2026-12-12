//! Small reactive helpers.
//!
//! These are small reactive helpers: snapshots compared by identity, event channels, and memos for
//! values that are not `Send`.

use std::cell::{Cell, RefCell};
use std::ops::Deref;
use std::rc::Rc;
use std::sync::Arc;

use zgui::prelude::*;
use zgui::reactive::RenderEffect;

/// `Arc` that compares equal only when both values point to the same allocation.
///
/// Programs, knowledge, and listings are replaced instead of changed, so comparing them by pointer
/// is cheap. A memo then stops propagating when its value is still the same snapshot.
#[derive(Debug)]
pub struct Shared<T: ?Sized>(pub Arc<T>);

impl<T: ?Sized> Shared<T> {
    pub fn new(value: Arc<T>) -> Self {
        Self(value)
    }
}

impl<T: ?Sized> Clone for Shared<T> {
    fn clone(&self) -> Self {
        Self(Arc::clone(&self.0))
    }
}

impl<T: ?Sized> PartialEq for Shared<T> {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl<T: ?Sized> Deref for Shared<T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.0
    }
}

type Listener<T> = Rc<dyn Fn(&T)>;

/// Stream of events (e.g. reveal requests or views closing). Unlike state, an event is not
/// kept.
///
/// When an event is emitted, subscribers are called on the UI thread in subscription order.
pub struct Channel<T: 'static> {
    listeners: StoredValue<Vec<(u64, Listener<T>)>, LocalStorage>,
    next: StoredValue<Cell<u64>, LocalStorage>,
}

impl<T: 'static> Clone for Channel<T> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<T: 'static> Copy for Channel<T> {}

impl<T: 'static> Default for Channel<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T: 'static> Channel<T> {
    pub fn new() -> Self {
        Self {
            listeners: StoredValue::new_local(Vec::new()),
            next: StoredValue::new_local(Cell::new(0)),
        }
    }

    /// Calls every listener with `event`. A listener may subscribe or emit again in the meantime.
    pub fn emit(self, event: &T) {
        let listeners = self
            .listeners
            .try_with_value(|l| l.iter().map(|(_, f)| Rc::clone(f)).collect::<Vec<_>>())
            .unwrap_or_default();
        for listener in listeners {
            listener(event);
        }
    }

    /// Subscribes `listener` until the current owner is disposed.
    pub fn listen(self, listener: impl Fn(&T) + 'static) {
        let id = self.next.with_value(|n| {
            let id = n.get();
            n.set(id + 1);
            id
        });
        self.listeners
            .update_value(|l| l.push((id, Rc::new(listener))));
        on_cleanup_local(move || {
            self.listeners
                .try_update_value(|l| l.retain(|(own, _)| *own != id));
        });
    }
}

/// Creates a memo of a value that is not `Send` for as long as the current owner lives.
///
/// `compute` runs again whenever a signal that it reads changes. The signal is written only when
/// the result differs, so readers wake only for a new value.
pub fn local_memo<T: PartialEq + 'static>(
    compute: impl Fn() -> T + 'static,
) -> ReadSignal<T, LocalStorage> {
    // The first run of an effect is synchronous, so it passes its value over before the signal
    // exists.
    let first: Rc<RefCell<Option<T>>> = Rc::new(RefCell::new(None));
    let target: Rc<Cell<Option<RwSignal<T, LocalStorage>>>> = Rc::new(Cell::new(None));
    let effect = {
        let (first, target) = (Rc::clone(&first), Rc::clone(&target));
        RenderEffect::new(move |_| {
            let next = compute();
            match target.get() {
                None => *first.borrow_mut() = Some(next),
                Some(signal) => {
                    if signal.try_with_untracked(|current| *current != next) == Some(true) {
                        signal.set(next);
                    }
                }
            }
        })
    };
    let initial = first
        .borrow_mut()
        .take()
        .expect("a render effect runs once when it is created");
    let signal = RwSignal::new_local(initial);
    target.set(Some(signal));
    on_cleanup_local(move || drop(effect));
    signal.read_only()
}
