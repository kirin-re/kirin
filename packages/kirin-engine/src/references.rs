//! Reference walk of a `Purpose::References` server on its own thread.
//!
//! Kuna's walk maintains its state inside one call, so the walk runs to its end on a separate
//! thread.
//! After each function, the walk sends the references, decoded instructions, and jump tables that
//! it found through a channel. Each `next` call drains that channel and can pass a function entry
//! for the walk to visit next.
//!
//! A server with this thread must never fork, because a child would inherit only the forking
//! thread.

use kirin_core::program::{InstructionReference, ReferenceKind, WalkedInstruction, WalkedTable};
use kirin_engine_protocol::{Input, WalkedReferences};
use kuna_cli::kirin::{WalkRequests, WalkedBody, Xref, XrefKind};
use std::sync::mpsc::{Receiver, Sender, channel};

// Stack size of the walk thread. It matches the main thread stack that `kuna xrefs` walks on.
const STACK: usize = 8 << 20;

enum Message {
    Walked(WalkedReferences),
    Ended(Result<Vec<InstructionReference>, String>),
}

/// Reference walk that runs on its own thread and sends its results through channels.
pub struct Walk {
    messages: Receiver<Message>,
    requests: WalkRequests,
}

impl Walk {
    /// Loads `input` on a new thread and starts walking it there.
    ///
    /// Accesses to the `peripherals` ranges count as references, though no region maps them.
    ///
    /// # Errors
    ///
    /// Returns the loader's error message.
    pub fn open(input: &Input, peripherals: &[std::ops::Range<u64>]) -> Result<Self, String> {
        let input = input.clone();
        let peripherals = peripherals
            .iter()
            .map(|range| (range.start, range.end))
            .collect();
        let (loaded, load) = channel();
        let (sender, messages) = channel();
        let requests = WalkRequests::default();
        let asked = requests.clone();
        std::thread::Builder::new()
            .name("reference walk".into())
            .stack_size(STACK)
            .spawn(move || walk(&input, peripherals, &loaded, &sender, asked))
            .map_err(|error| format!("the reference walk did not start: {error}"))?;
        load.recv()
            .map_err(|_| "the reference walk stopped while loading".to_string())??;
        Ok(Walk { messages, requests })
    }

    /// Returns what the walk found since the previous call.
    ///
    /// Waits for at least one function or the end of the walk. If `first` is given, the walk
    /// visits that entry next if it is queued when the walk picks its next function.
    ///
    /// # Errors
    ///
    /// Returns the reason the walk failed, or an error if it already ended.
    pub fn next(&mut self, first: Option<u64>) -> Result<WalkedReferences, String> {
        // The walk consumes the requests when it picks its next function, and it drops those
        // for entries that are not queued yet. The request is therefore made again with each
        // call until the entry is walked.
        if let Some(first) = first {
            let mut requests = self
                .requests
                .lock()
                .expect("the walk never panics holding its requests");
            if !requests.contains(&first) {
                requests.push(first);
            }
        }
        let mut answer = WalkedReferences {
            references: Vec::new(),
            complete: false,
            entries: Vec::new(),
            instructions: Vec::new(),
            tables: Vec::new(),
        };
        let mut message = self
            .messages
            .recv()
            .map_err(|_| "the reference walk stopped".to_string())?;
        loop {
            match message {
                Message::Walked(walked) => {
                    answer.references.extend(walked.references);
                    answer.entries.extend(walked.entries);
                    answer.instructions.extend(walked.instructions);
                    answer.tables.extend(walked.tables);
                }
                Message::Ended(ended) => {
                    return ended.map(|references| WalkedReferences {
                        references,
                        complete: true,
                        ..answer
                    });
                }
            }
            // Returns what is ready now. A disconnected channel makes the next call fail.
            match self.messages.try_recv() {
                Ok(next) => message = next,
                Err(_) => return Ok(answer),
            }
        }
    }
}

// Loads and walks `input`, reporting the load on `loaded` and the walk on `sender`.
//
// A failed send means that the `Walk` was dropped, which happens when the server exits.
// Nothing is left to receive the message.
fn walk(
    input: &Input,
    peripherals: Vec<(u64, u64)>,
    loaded: &Sender<Result<(), String>>,
    sender: &Sender<Message>,
    requests: WalkRequests,
) {
    let walk = match crate::server::guarded(|| {
        crate::overlay::with_observer(input, || crate::input::load(input)?.reference_walk())
    }) {
        Ok(walk) => walk,
        Err(error) => {
            let _ = loaded.send(Err(error));
            return;
        }
    };
    if loaded.send(Ok(())).is_err() {
        return;
    }
    let walked = sender.clone();
    let observer = Box::new(move |body: WalkedBody<'_>| {
        let _ = walked.send(Message::Walked(WalkedReferences {
            references: convert(body.rows),
            complete: false,
            entries: body.entry.into_iter().collect(),
            instructions: body
                .decoded
                .iter()
                .map(|decoded| WalkedInstruction {
                    address: decoded.address,
                    length: decoded.length,
                })
                .collect(),
            tables: body
                .tables
                .iter()
                .map(|table| WalkedTable {
                    dispatch: table.dispatch,
                    cases: table.cases.clone(),
                })
                .collect(),
        }));
    });
    let ended = crate::server::guarded(|| walk.run(observer, requests, peripherals))
        .map(|rows| convert(&rows));
    let _ = sender.send(Message::Ended(ended));
}

fn convert(rows: &[Xref]) -> Vec<InstructionReference> {
    rows.iter()
        .map(|row| InstructionReference {
            source: row.from,
            target: row.to,
            kind: match row.kind {
                XrefKind::Call => ReferenceKind::Call,
                XrefKind::Jump => ReferenceKind::Branch,
                XrefKind::Data => ReferenceKind::Address,
                XrefKind::Read => ReferenceKind::Read,
                XrefKind::Write => ReferenceKind::Write,
            },
        })
        .collect()
}
