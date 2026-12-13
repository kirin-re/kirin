//! Model of a bound panel that edits the project of one image at a time.

use kirin_app::context::ProgramContext;
use zgui::prelude::*;
use zgui::reactive::{Mounted, Owner, RenderEffect};

use super::binding::Bound;

/// Invariant of the tasks of an [`ImageModel`], which run under the owner of the panel.
const ALIVE: &str = "a task of a panel runs only while the panel model exists";

/// Model of a bound panel that edits the project of one image at a time.
///
/// The model is built for the image of the retained context. It is built again, under a new
/// reactive owner, only when the retained program belongs to another image. Edits in progress are
/// therefore kept while the selection moves or a newer program of the same image arrives.
pub struct ImageModel<M: 'static> {
    /// Model of the image of the retained context, or `None` while the panel retains none.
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
    /// Image of the current model, and the owner of its reactive values.
    built: Option<(String, Mounted)>,
    /// Requests that wait for the model of an image to be built.
    pending: Vec<Pending<M>>,
}

/// Request that waits for the model of an image, and the image whose model it needs.
struct Pending<M> {
    image: String,
    apply: Box<dyn FnOnce(M)>,
}

impl<M: Copy + 'static> ImageModel<M> {
    /// Creates the model of the panel of `bound`.
    ///
    /// `build` creates the model of an image from a context of its program. `update` is called with
    /// each later context of the same image. The model follows `bound` until the current reactive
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
            // A task runs without tracking, so the reads of `build`, `update`, and the requests
            // do not subscribe this effect to the model. The model is owned by the panel, not by
            // this effect, so that the next run of the effect does not dispose it.
            let owner = owner.clone();
            owner
                .clone()
                .with(|| spawn_local(async move { this.show(&owner, context, &*build, &*update) }));
        });
        on_cleanup_local(move || drop(effect));
        this
    }

    /// Runs `apply` with the model of `image` once that model is built.
    ///
    /// A request is dropped if the panel builds the model of another image first.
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
            // The old model is disposed only once `current` no longer holds it.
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
