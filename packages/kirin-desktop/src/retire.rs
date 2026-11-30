//! Freeing large shared values off the GUI thread.
use gpui_kit::App;

type Shared = std::sync::Arc<dyn std::any::Any + Send + Sync>;

/// Values waiting to be freed, with when they were retired.
static RETIRED: std::sync::Mutex<Vec<(std::time::Instant, Shared)>> =
    std::sync::Mutex::new(Vec::new());

/// Frees shared values on a background thread once nothing else holds
/// them. A large program's snapshot takes long enough to free that the GUI
/// thread would stall wherever its last reference went: often an element
/// closure of a view that has not drawn again since. Retired values are
/// checked once a second; one still held elsewhere after half a minute is
/// let go of anyway.
pub fn retire(values: impl IntoIterator<Item = Shared>, cx: &App) {
    let mut retired = RETIRED.lock().unwrap();
    let sweeping = !retired.is_empty();
    let now = std::time::Instant::now();
    retired.extend(values.into_iter().map(|value| (now, value)));
    if sweeping || retired.is_empty() {
        return;
    }
    drop(retired);
    let executor = cx.background_executor().clone();
    cx.background_executor()
        .spawn(async move {
            loop {
                executor.timer(std::time::Duration::from_secs(1)).await;
                let freed = {
                    let mut retired = RETIRED.lock().unwrap();
                    // References held here, by allocation: a value retired
                    // twice (a view and its cached copy) is free when only
                    // these remain.
                    let mut here = std::collections::HashMap::<*const (), usize>::new();
                    for (_, value) in retired.iter() {
                        *here
                            .entry(std::sync::Arc::as_ptr(value).cast())
                            .or_default() += 1;
                    }
                    let (freed, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut *retired)
                        .into_iter()
                        .partition(|(at, value)| {
                            std::sync::Arc::strong_count(value)
                                <= here[&std::sync::Arc::as_ptr(value).cast()]
                                || at.elapsed() >= std::time::Duration::from_secs(30)
                        });
                    *retired = kept;
                    (freed, retired.is_empty())
                };
                let (freed, done) = freed;
                drop(freed);
                if done {
                    break;
                }
            }
        })
        .detach();
}

/// A view's shared parts, to retire.
pub fn parts(view: kirin_application::program_view::ProgramView) -> [Shared; 4] {
    [view.program, view.references, view.listing, view.overview]
}
