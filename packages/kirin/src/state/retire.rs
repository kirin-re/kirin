//! Background freeing of large values.
//!
//! Kirin frees large shared values on a background thread.
//!
//! Dropping a large program snapshot on the UI thread can stall the interface, so this module
//! passes such values to a worker instead.
use std::{
    collections::HashMap,
    sync::{Arc, OnceLock, mpsc},
    time::Duration,
};

type Shared = Arc<dyn std::any::Any + Send + Sync>;
type Pending = HashMap<usize, Shared>;

/// Queue to the retirement worker. The first retirement starts the worker.
static RETIRED: OnceLock<mpsc::Sender<Vec<Shared>>> = OnceLock::new();

/// Retires `value`. The worker frees it once no other reference to it remains.
pub fn one<T: Send + Sync + 'static>(value: T) {
    retire([Arc::new(value) as Shared]);
}

/// Frees shared values on a background thread once nothing else refers to them.
///
/// Retirement has no deadline, since a snapshot to which a stale element still refers can stay
/// alive indefinitely. The worker keeps one reference per allocation until its last reader drops
/// it. Queueing never waits for a sweep of older snapshots.
pub fn retire(values: impl IntoIterator<Item = Shared>) {
    let values: Vec<_> = values.into_iter().collect();
    if values.is_empty() {
        return;
    }
    let sender = RETIRED.get_or_init(|| {
        let (sender, receiver) = mpsc::channel();
        std::thread::Builder::new()
            .name("kirin-retire".into())
            .spawn(move || sweep(receiver))
            .expect("start snapshot retirement worker");
        sender
    });
    sender
        .send(values)
        .expect("snapshot retirement worker stopped");
}

fn retain(pending: &mut Pending, values: Vec<Shared>) {
    for value in values {
        // A duplicate reference replaces the entry that is already pending, so the worker releases
        // that entry here.
        pending.insert(Arc::as_ptr(&value).cast::<()>() as usize, value);
    }
}

fn collect(pending: &mut Pending) {
    pending.retain(|_, value| Arc::strong_count(value) > 1);
}

fn sweep(receiver: mpsc::Receiver<Vec<Shared>>) {
    let mut pending = Pending::new();
    loop {
        let received = if pending.is_empty() {
            receiver
                .recv()
                .map_err(|_| mpsc::RecvTimeoutError::Disconnected)
        } else {
            receiver.recv_timeout(Duration::from_secs(1))
        };
        match received {
            Ok(values) => retain(&mut pending, values),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => return,
        }
        // Each drain is bounded so that producers cannot postpone collection forever.
        for values in receiver.try_iter().take(256) {
            retain(&mut pending, values);
        }
        collect(&mut pending);
    }
}

/// Returns the shared parts of `view` so that each one can be retired.
pub fn parts(view: kirin_app::program_view::ProgramView) -> [Shared; 4] {
    [view.program, view.references, view.listing, view.overview]
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct Tracked(Arc<AtomicUsize>);
    impl Drop for Tracked {
        fn drop(&mut self) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }

    #[test]
    fn keeps_readers_alive_and_collects_duplicate_retirements_once() {
        let drops = Arc::new(AtomicUsize::new(0));
        let reader: Shared = Arc::new(Tracked(drops.clone()));
        let mut pending = Pending::new();
        retain(&mut pending, vec![reader.clone(), reader.clone()]);
        assert_eq!(pending.len(), 1);
        for _ in 0..60 {
            collect(&mut pending);
        }
        assert_eq!(pending.len(), 1);
        assert_eq!(drops.load(Ordering::SeqCst), 0);
        drop(reader);
        collect(&mut pending);
        assert!(pending.is_empty());
        assert_eq!(drops.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn collects_nested_retired_allocations_after_their_owner() {
        let drops = Arc::new(AtomicUsize::new(0));
        let child: Shared = Arc::new(Tracked(drops.clone()));
        let parent: Shared = Arc::new(child.clone());
        let mut pending = Pending::new();
        retain(&mut pending, vec![child, parent]);
        // Hash iteration may reach the child before its owning parent.
        collect(&mut pending);
        collect(&mut pending);
        assert!(pending.is_empty());
        assert_eq!(drops.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn last_reader_leaves_destruction_to_worker() {
        struct Report(mpsc::Sender<std::thread::ThreadId>);
        impl Drop for Report {
            fn drop(&mut self) {
                self.0.send(std::thread::current().id()).unwrap();
            }
        }
        let (report, dropped) = mpsc::channel();
        let value: Shared = Arc::new(Report(report));
        let (sender, receiver) = mpsc::channel();
        let worker = std::thread::spawn(move || sweep(receiver));
        let worker_id = worker.thread().id();
        sender.send(vec![value.clone()]).unwrap();
        assert!(dropped.try_recv().is_err());
        drop(value);
        assert_eq!(
            dropped.recv_timeout(Duration::from_secs(5)).unwrap(),
            worker_id
        );
        drop(sender);
        worker.join().unwrap();
    }
}
