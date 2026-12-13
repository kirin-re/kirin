//! Model for a bound panel that edits one image's project at a time.

use kirin_app::context::ProgramContext;
use zgui::prelude::*;
use zgui::reactive::{Mounted, Owner, RenderEffect};

use super::binding::Bound;

/// Invariant for [`ImageModel`] tasks, which run under the panel's owner.
const ALIVE: &str = "a task of a panel runs only while the panel model exists";

/// Model for a bound panel that edits one image's project at a time.
///
/// Built for the retained context's image and rebuilt under a new reactive owner only when the
/// retained program belongs to a different image. Edits in progress are kept while the selection
/// moves or a newer program for the same image arrives.
pub struct ImageModel<M: 'static> {
    /// Model for the retained context's image, or `None` when no context is retained.
    pub current: RwSignal<Option<M>, LocalStorage>,
    state: StoredValue<ImageState<M>, LocalStorage>,
}

impl<M> Clone for ImageModel<M> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<M> Copy for ImageModel<M> {}

struct ImageState<M> {
    /// Image for the current model and the owner of its reactive values.
    built: Option<(String, Mounted)>,
    /// Requests waiting for an image's model to be built.
    pending: Vec<Pending<M>>,
}

/// Request waiting for an image's model, paired with that image.
struct Pending<M> {
    image: String,
    apply: Box<dyn FnOnce(M)>,
}

impl<M: Copy + 'static> ImageModel<M> {
    /// Creates the panel model for `bound`.
    ///
    /// `build` creates an image's model from a program context, and `update` is called with each
    /// later context for the same image. The model follows `bound` until the current reactive
    /// owner is cleaned up.
    pub fn new(
        bound: Bound,
        build: impl Fn(ProgramContext) -> M + 'static,
        update: impl Fn(M, ProgramContext) + 'static,
    ) -> Self {
        let this = Self {
            current: RwSignal::new_local(None),
            state: StoredValue::new_local(ImageState {
                built: None,
                pending: Vec::new(),
            }),
        };
        let owner =
            Owner::current().expect("a panel model is created under the owner of its panel");
        let build = std::rc::Rc::new(build);
        let update = std::rc::Rc::new(update);
        let effect = RenderEffect::new(move |_| {
            let context = bound.retained.get();
            let (build, update) = (build.clone(), update.clone());
            // A task runs without tracking so that reads in `build`, `update`, and queued requests
            // do not subscribe this effect to the model. The model is owned by the panel rather
            // than this effect so that the next run of the effect does not dispose it.
            let owner = owner.clone();
            owner
                .clone()
                .with(|| spawn_local(async move { this.show(&owner, context, &*build, &*update) }));
        });
        on_cleanup_local(move || drop(effect));
        this
    }

    /// Runs `apply` with the model for `image` once that model is built.
    ///
    /// The request is dropped if the panel builds a model for another image first.
    pub fn request(self, image: &str, apply: impl FnOnce(M) + 'static) {
        let built = self
            .state
            .with_value(|s| s.built.as_ref().is_some_and(|(own, _)| own == image));
        match self.current.get_untracked().filter(|_| built) {
            Some(model) => apply(model),
            None => self.state.update_value(|s| {
                s.pending.push(Pending {
                    image: image.to_owned(),
                    apply: Box::new(apply),
                });
            }),
        }
    }

    /// Shows `context`, building a model if its image differs from the current one.
    fn show(
        self,
        owner: &Owner,
        context: Option<ProgramContext>,
        build: &dyn Fn(ProgramContext) -> M,
        update: &dyn Fn(M, ProgramContext),
    ) {
        let Some(context) = context else {
            self.current.set(None);
            let old = self.state.try_update_value(|s| s.built.take());
            drop(old.expect(ALIVE));
            return;
        };
        let image = context.program.image.clone();
        let same = self
            .state
            .with_value(|s| s.built.as_ref().is_some_and(|(own, _)| *own == image));
        if same && let Some(model) = self.current.get_untracked() {
            update(model, context);
        } else {
            let scope = owner.with(Mounted::new);
            let model = scope.with(|| build(context));
            let old = self
                .state
                .try_update_value(|s| s.built.replace((image.clone(), scope)));
            self.current.set(Some(model));
            // The old model is disposed only once `current` no longer stores it.
            drop(old.expect(ALIVE));
        }
        let pending = self
            .state
            .try_update_value(|s| std::mem::take(&mut s.pending))
            .expect(ALIVE);
        for request in pending {
            if request.image == image {
                (request.apply)(
                    self.current
                        .get_untracked()
                        .expect("a model was just shown"),
                );
            }
        }
    }
}
