//! Desktop UI and worker-to-UI bridge for extension dialogs (RFC 0009).
//!
//! Each running extension command gets a [`bridge`] pair:
//! - [`DialogSender`] runs on the blocking worker thread and forwards [`DialogRequest`]s to the UI,
//!   observing the run's [`Cancellation`] handle directly so cancellation unblocks immediately.
//! - [`DialogRunner`] runs on the UI thread, opens an extension-attributed modal (with a
//!   **Stop extension** button) or native file picker, and sends back the [`DialogResponse`].

use std::collections::BTreeSet;
use std::rc::Rc;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, SyncSender, TryRecvError};
use std::time::Duration;

use kirin_app::extensions::{
    CallError, Cancellation, DialogFile, DialogForm, DialogRequest, DialogResponse, Field, FieldKind,
    FieldValue,
    dialogs::{MAX_OPEN_FILE_BYTES, base_file_name},
};
use zgui::prelude::*;
use zgui_ui::prelude::*;

use crate::forms::frame::autofocus;
use crate::state::tasks;
use crate::widgets::dialogs::{Modal, PickFile, SaveFile, pick_file, save_file, show_modal};

/// How often the worker checks [`Cancellation`] while blocked on a dialog, and how often the UI
/// polls for incoming dialog requests during an active command run.
const POLL_INTERVAL: Duration = Duration::from_millis(25);

struct PendingDialog {
    request: DialogRequest,
    reply: SyncSender<DialogResponse>,
}

/// Worker-side half of a dialog bridge.
pub struct DialogSender {
    tx: Sender<PendingDialog>,
}

/// UI-thread half of a dialog bridge.
pub struct DialogRunner {
    rx: Receiver<PendingDialog>,
}

/// Creates a connected `(DialogSender, DialogRunner)` pair for one extension run.
pub fn bridge() -> (DialogSender, DialogRunner) {
    let (tx, rx) = mpsc::channel();
    (DialogSender { tx }, DialogRunner { rx })
}

impl DialogSender {
    /// Sends `request` to the UI thread and blocks until the user responds or `cancel` fires.
    pub fn answer(&self, request: DialogRequest, cancel: &Cancellation) -> DialogResponse {
        let dismissed = dismissed_for(&request);
        if cancel.is_cancelled() {
            return dismissed;
        }
        let (reply_tx, reply_rx) = mpsc::sync_channel(1);
        if self
            .tx
            .send(PendingDialog {
                request,
                reply: reply_tx,
            })
            .is_err()
        {
            return dismissed;
        }
        loop {
            match reply_rx.recv_timeout(POLL_INTERVAL) {
                Ok(response) => return response,
                Err(RecvTimeoutError::Timeout) => {
                    if cancel.is_cancelled() {
                        return dismissed;
                    }
                }
                Err(RecvTimeoutError::Disconnected) => return dismissed,
            }
        }
    }
}

impl DialogRunner {
    /// Processes dialog requests on the UI thread until the sender drops or `cancel` fires.
    pub async fn drive(self, window: Option<WindowId>, cancel: Cancellation) {
        install_stylesheet("kirin-ext-dialog", include_str!("extension_dialogs.css"));
        loop {
            match self.rx.try_recv() {
                Ok(pending) => {
                    if cancel.is_cancelled() {
                        let _ = pending.reply.send(dismissed_for(&pending.request));
                        continue;
                    }
                    handle_request(window, pending, cancel.clone()).await;
                }
                Err(TryRecvError::Empty) => {
                    if cancel.is_cancelled() {
                        break;
                    }
                    tasks::sleep(POLL_INTERVAL).await;
                }
                Err(TryRecvError::Disconnected) => break,
            }
        }
    }
}

fn dismissed_for(request: &DialogRequest) -> DialogResponse {
    match request {
        DialogRequest::Confirm { .. } => DialogResponse::Confirm(None),
        DialogRequest::Input { .. } => DialogResponse::Input(None),
        DialogRequest::Choose { .. } => DialogResponse::Choose(None),
        DialogRequest::Form { .. } => DialogResponse::Form(None),
        DialogRequest::OpenFile { .. } => DialogResponse::OpenFile(Ok(None)),
        DialogRequest::SaveFile { .. } => DialogResponse::SaveFile(Ok(false)),
    }
}

async fn handle_request(
    window: Option<WindowId>,
    pending: PendingDialog,
    cancel: Cancellation,
) {
    let PendingDialog { request, reply } = pending;
    match request {
        DialogRequest::OpenFile {
            title, extensions, ..
        } => {
            let filter = if extensions.is_empty() {
                None
            } else {
                Some((tr!("extension-dialog-file-filter"), extensions))
            };
            let chosen = pick_file(PickFile {
                title,
                directory: None,
                filter,
                multiple: false,
            })
            .await;
            let response = match chosen.into_iter().next() {
                None => DialogResponse::OpenFile(Ok(None)),
                Some(path) => {
                    let read = zgui::reactive::blocking(move || read_open_file(&path)).await;
                    DialogResponse::OpenFile(read)
                }
            };
            let _ = reply.send(response);
        }
        DialogRequest::SaveFile {
            title,
            name,
            content,
            ..
        } => {
            let chosen = save_file(SaveFile {
                title,
                directory: None,
                name: (!name.is_empty()).then_some(name),
                filter: None,
            })
            .await;
            let response = match chosen {
                None => DialogResponse::SaveFile(Ok(false)),
                Some(path) => {
                    let saved = zgui::reactive::blocking(move || {
                        std::fs::write(&path, &content)
                            .map(|()| true)
                            .map_err(|error| CallError::Invalid(error.to_string()))
                    })
                    .await;
                    DialogResponse::SaveFile(saved)
                }
            };
            let _ = reply.send(response);
        }
        DialogRequest::Confirm {
            extension,
            title,
            message,
            buttons,
        } => {
            show_confirm(window, extension, title, message, buttons, reply, cancel);
        }
        DialogRequest::Input {
            extension,
            title,
            label,
            initial,
        } => {
            show_input(window, extension, title, label, initial, reply, cancel);
        }
        DialogRequest::Choose {
            extension,
            title,
            items,
            multiple,
        } => {
            show_choose(window, extension, title, items, multiple, reply, cancel);
        }
        DialogRequest::Form { extension, form } => {
            show_form_dialog(window, extension, form, reply, cancel);
        }
    }
}

fn read_open_file(path: &std::path::Path) -> Result<Option<DialogFile>, CallError> {
    let meta = std::fs::metadata(path).map_err(|e| CallError::Invalid(e.to_string()))?;
    if meta.len() as usize > MAX_OPEN_FILE_BYTES {
        return Err(CallError::Invalid(format!(
            "chosen file exceeds the {} MiB limit",
            MAX_OPEN_FILE_BYTES / (1024 * 1024)
        )));
    }
    let content = std::fs::read(path).map_err(|e| CallError::Invalid(e.to_string()))?;
    if content.len() > MAX_OPEN_FILE_BYTES {
        return Err(CallError::Invalid(format!(
            "chosen file exceeds the {} MiB limit",
            MAX_OPEN_FILE_BYTES / (1024 * 1024)
        )));
    }
    let name = base_file_name(&path.to_string_lossy());
    Ok(Some(DialogFile { name, content }))
}

/// Ensures a modal sends at most one reply and closes promptly when `cancel` fires.
#[derive(Copy, Clone)]
struct ReplyOnce {
    tx: StoredValue<Option<SyncSender<DialogResponse>>, LocalStorage>,
    modal: Modal,
}

impl ReplyOnce {
    fn new(
        modal: Modal,
        tx: SyncSender<DialogResponse>,
        dismissed: DialogResponse,
        cancel: Cancellation,
    ) -> Self {
        let this = Self {
            tx: StoredValue::new_local(Some(tx)),
            modal,
        };
        let dismiss_close = dismissed.clone();
        modal.on_close(move || this.send_only(dismiss_close));
        on_cleanup_local(move || this.send_only(dismissed));

        // Close the modal immediately if the run is cancelled externally (e.g. from status bar).
        let alive = RwSignal::new_local(true);
        on_cleanup_local(move || alive.set(false));
        tasks::run(async move {
            while alive.try_get_untracked() == Some(true) {
                if cancel.is_cancelled() {
                    modal.close();
                    break;
                }
                tasks::sleep(POLL_INTERVAL).await;
            }
        });
        this
    }

    fn send_only(self, response: DialogResponse) {
        if let Some(tx) = self.tx.try_update_value(Option::take).flatten() {
            let _ = tx.send(response);
        }
    }

    fn finish(self, response: DialogResponse) {
        self.send_only(response);
        self.modal.close();
    }
}

fn show_confirm(
    window: Option<WindowId>,
    extension: String,
    title: String,
    message: String,
    buttons: Vec<String>,
    reply: SyncSender<DialogResponse>,
    cancel: Cancellation,
) {
    let fallback = reply.clone();
    let shown = show_modal(window, move |modal| {
        let once = ReplyOnce::new(modal, reply, DialogResponse::Confirm(None), cancel.clone());
        let attribution = tr!("extension-dialog-attribution", extension = extension.as_str());
        let cancel = StoredValue::new_local(cancel);
        let buttons = StoredValue::new_local(buttons);
        let attribution = StoredValue::new_local(attribution);
        let title = StoredValue::new_local(title);
        let message = StoredValue::new_local(message);
        view! {
            DialogContent(class = "kirin-ext-dialog") {
                ConfirmBody(
                    modal = modal,
                    once = once,
                    cancel = cancel,
                    attribution = attribution,
                    title = title,
                    message = message,
                    buttons = buttons
                )
            }
        }
    });
    if shown.is_none() {
        let _ = fallback.send(DialogResponse::Confirm(None));
    }
}

#[component]
fn ConfirmBody(
    modal: Modal,
    once: ReplyOnce,
    cancel: StoredValue<Cancellation, LocalStorage>,
    attribution: StoredValue<String, LocalStorage>,
    title: StoredValue<String, LocalStorage>,
    message: StoredValue<String, LocalStorage>,
    buttons: StoredValue<Vec<String>, LocalStorage>,
) -> impl IntoView {
    let labels = buttons.get_value();
    let last = labels.len().saturating_sub(1);
    let action_buttons: Vec<_> = labels
        .into_iter()
        .enumerate()
        .map(|(idx, label)| {
            let is_primary = idx == last;
            let variant = if is_primary {
                ButtonVariant::Default
            } else {
                ButtonVariant::Outline
            };
            let node = NodeRef::new();
            if is_primary {
                autofocus(node);
            }
            view! {
                Button(
                    variant = variant,
                    node_ref = node,
                    on:click = move |_| once.finish(DialogResponse::Confirm(Some(idx as u32)))
                ) {{label}}
            }
            .into_view()
        })
        .collect();
    let on_stop = move |_: &mut EventCx<'_, events::Click>| {
        cancel.get_value().cancel();
        modal.close();
    };
    view! {
        DialogHeader {
            text(class = "kirin-ext-dialog__attribution") {{attribution.get_value()}}
            DialogTitle {{title.get_value()}}
            DialogDescription {{message.get_value()}}
        }
        DialogFooter {
            row(class = "kirin-ext-dialog__footer") {
                Button(variant = ButtonVariant::Destructive, size = ButtonSize::Sm, on:click = on_stop) {
                    {tr!("extension-dialog-stop")}
                }
                row(class = "kirin-ext-dialog__actions") {{action_buttons}}
            }
        }
    }
}

fn show_input(
    window: Option<WindowId>,
    extension: String,
    title: String,
    label: String,
    initial: String,
    reply: SyncSender<DialogResponse>,
    cancel: Cancellation,
) {
    let fallback = reply.clone();
    let shown = show_modal(window, move |modal| {
        let once = ReplyOnce::new(modal, reply, DialogResponse::Input(None), cancel.clone());
        let attribution = tr!("extension-dialog-attribution", extension = extension.as_str());
        let cancel = StoredValue::new_local(cancel);
        let attribution = StoredValue::new_local(attribution);
        let title = StoredValue::new_local(title);
        let label = StoredValue::new_local(label);
        let value = RwSignal::new_local(initial);
        view! {
            DialogContent(class = "kirin-ext-dialog") {
                InputBody(
                    modal = modal,
                    once = once,
                    cancel = cancel,
                    attribution = attribution,
                    title = title,
                    label = label,
                    value = value
                )
            }
        }
    });
    if shown.is_none() {
        let _ = fallback.send(DialogResponse::Input(None));
    }
}

#[component]
fn InputBody(
    modal: Modal,
    once: ReplyOnce,
    cancel: StoredValue<Cancellation, LocalStorage>,
    attribution: StoredValue<String, LocalStorage>,
    title: StoredValue<String, LocalStorage>,
    label: StoredValue<String, LocalStorage>,
    value: RwSignal<String, LocalStorage>,
) -> impl IntoView {
    let node = NodeRef::new();
    autofocus(node);
    let submit = move || {
        once.finish(DialogResponse::Input(Some(value.get_untracked())));
    };
    let on_key = move |ev: &mut EventCx<'_, events::KeyDown>| {
        if ev.key == Key::Named(NamedKey::Enter) && ev.modifiers.is_empty() {
            ev.prevent_default();
            submit();
        }
    };
    let on_stop = move |_: &mut EventCx<'_, events::Click>| {
        cancel.get_value().cancel();
        modal.close();
    };
    let field_label = label.get_value();
    view! {
        DialogHeader {
            text(class = "kirin-ext-dialog__attribution") {{attribution.get_value()}}
            DialogTitle {{title.get_value()}}
        }
        column(class = "kirin-ext-dialog__body") {
            column(class = "kirin-ext-dialog__field") {
                text(class = "kirin-ext-dialog__label") {{field_label.clone()}}
                Input(
                    value = value,
                    node_ref = node,
                    label = field_label,
                    on:key_down = on_key
                )
            }
        }
        DialogFooter {
            row(class = "kirin-ext-dialog__footer") {
                Button(variant = ButtonVariant::Destructive, size = ButtonSize::Sm, on:click = on_stop) {
                    {tr!("extension-dialog-stop")}
                }
                row(class = "kirin-ext-dialog__actions") {
                    Button(
                        variant = ButtonVariant::Outline,
                        on:click = move |_| once.finish(DialogResponse::Input(None))
                    ) {{tr!("cancel")}}
                    Button(
                        variant = ButtonVariant::Default,
                        on:click = move |_| submit()
                    ) {{tr!("extension-dialog-ok")}}
                }
            }
        }
    }
}

fn show_choose(
    window: Option<WindowId>,
    extension: String,
    title: String,
    items: Vec<String>,
    multiple: bool,
    reply: SyncSender<DialogResponse>,
    cancel: Cancellation,
) {
    let fallback = reply.clone();
    let shown = show_modal(window, move |modal| {
        let once = ReplyOnce::new(modal, reply, DialogResponse::Choose(None), cancel.clone());
        let attribution = tr!("extension-dialog-attribution", extension = extension.as_str());
        let cancel = StoredValue::new_local(cancel);
        let attribution = StoredValue::new_local(attribution);
        let title = StoredValue::new_local(title);
        let items = StoredValue::new_local(Rc::new(items));
        let filter = RwSignal::new_local(String::new());
        let selected = RwSignal::new_local(BTreeSet::<u32>::new());
        view! {
            DialogContent(class = "kirin-ext-dialog") {
                ChooseBody(
                    modal = modal,
                    once = once,
                    cancel = cancel,
                    attribution = attribution,
                    title = title,
                    items = items,
                    multiple = multiple,
                    filter = filter,
                    selected = selected
                )
            }
        }
    });
    if shown.is_none() {
        let _ = fallback.send(DialogResponse::Choose(None));
    }
}

#[component]
#[allow(clippy::too_many_arguments)]
fn ChooseBody(
    modal: Modal,
    once: ReplyOnce,
    cancel: StoredValue<Cancellation, LocalStorage>,
    attribution: StoredValue<String, LocalStorage>,
    title: StoredValue<String, LocalStorage>,
    items: StoredValue<Rc<Vec<String>>, LocalStorage>,
    multiple: bool,
    filter: RwSignal<String, LocalStorage>,
    selected: RwSignal<BTreeSet<u32>, LocalStorage>,
) -> impl IntoView {
    let node = NodeRef::new();
    autofocus(node);
    let submit = move || {
        let chosen: Vec<u32> = selected.get_untracked().into_iter().collect();
        once.finish(DialogResponse::Choose(Some(chosen)));
    };
    let on_stop = move |_: &mut EventCx<'_, events::Click>| {
        cancel.get_value().cancel();
        modal.close();
    };
    view! {
        DialogHeader {
            text(class = "kirin-ext-dialog__attribution") {{attribution.get_value()}}
            DialogTitle {{title.get_value()}}
        }
        column(class = "kirin-ext-dialog__body") {
            column {
                Input(
                    value = filter,
                    node_ref = node,
                    placeholder = tr!("extension-dialog-filter"),
                    label = tr!("extension-dialog-filter")
                )
            }
            {move || {
                let query = filter.get();
                let all_items = items.get_value();
                let matches = filter_items(&all_items, &query);
                if matches.is_empty() {
                    return AnyView::new(view! {
                        text(class = "kirin-ext-dialog__empty") {{tr!("extension-dialog-no-matches")}}
                    });
                }
                let rows: Vec<_> = matches
                    .into_iter()
                    .map(|(index, label)| {
                        let idx = index as u32;
                        let is_selected = move || selected.with(|set| set.contains(&idx));
                        let toggle = move |_: &mut EventCx<'_, events::Click>| {
                            selected.update(|set| {
                                if multiple {
                                    if !set.remove(&idx) {
                                        set.insert(idx);
                                    }
                                } else {
                                    set.clear();
                                    set.insert(idx);
                                }
                            });
                        };
                        let data_selected =
                            move || is_selected().then(|| "true".to_owned());
                        if multiple {
                            let checked = Binding::controlled(
                                Signal::derive_local(move || {
                                    if is_selected() {
                                        Checked::Yes
                                    } else {
                                        Checked::No
                                    }
                                }),
                                move |state: Checked| {
                                    selected.update(|set| {
                                        if matches!(state, Checked::Yes) {
                                            set.insert(idx);
                                        } else {
                                            set.remove(&idx);
                                        }
                                    });
                                },
                            );
                            view! {
                                row(
                                    class = "kirin-ext-dialog__item",
                                    attr:data-selected = data_selected,
                                    on:click = toggle
                                ) {
                                    Checkbox(checked = checked)
                                    text {{label}}
                                }
                            }
                            .into_view()
                        } else {
                            view! {
                                row(
                                    class = "kirin-ext-dialog__item",
                                    attr:data-selected = data_selected,
                                    on:click = toggle
                                ) {
                                    text {{label}}
                                }
                            }
                            .into_view()
                        }
                    })
                    .collect();
                AnyView::new(view! {
                    column(class = "kirin-ext-dialog__list") {{rows}}
                })
            }}
        }
        DialogFooter {
            row(class = "kirin-ext-dialog__footer") {
                Button(variant = ButtonVariant::Destructive, size = ButtonSize::Sm, on:click = on_stop) {
                    {tr!("extension-dialog-stop")}
                }
                row(class = "kirin-ext-dialog__actions") {
                    Button(
                        variant = ButtonVariant::Outline,
                        on:click = move |_| once.finish(DialogResponse::Choose(None))
                    ) {{tr!("cancel")}}
                    Button(
                        variant = ButtonVariant::Default,
                        on:click = move |_| submit()
                    ) {{tr!("extension-dialog-ok")}}
                }
            }
        }
    }
}

#[derive(Copy, Clone)]
enum FieldState {
    Text(RwSignal<String, LocalStorage>),
    Number {
        text: RwSignal<String, LocalStorage>,
        min: Option<i64>,
        max: Option<i64>,
    },
    Checkbox(RwSignal<bool, LocalStorage>),
    Choice(RwSignal<String, LocalStorage>),
}

fn show_form_dialog(
    window: Option<WindowId>,
    extension: String,
    form: DialogForm,
    reply: SyncSender<DialogResponse>,
    cancel: Cancellation,
) {
    let fallback = reply.clone();
    let shown = show_modal(window, move |modal| {
        let once = ReplyOnce::new(modal, reply, DialogResponse::Form(None), cancel.clone());
        let attribution = tr!("extension-dialog-attribution", extension = extension.as_str());
        let cancel = StoredValue::new_local(cancel);
        let attribution = StoredValue::new_local(attribution);
        let form = StoredValue::new_local(form);
        view! {
            DialogContent(class = "kirin-ext-dialog") {
                FormBody(
                    modal = modal,
                    once = once,
                    cancel = cancel,
                    attribution = attribution,
                    form = form
                )
            }
        }
    });
    if shown.is_none() {
        let _ = fallback.send(DialogResponse::Form(None));
    }
}

#[component]
fn FormBody(
    modal: Modal,
    once: ReplyOnce,
    cancel: StoredValue<Cancellation, LocalStorage>,
    attribution: StoredValue<String, LocalStorage>,
    form: StoredValue<DialogForm, LocalStorage>,
) -> impl IntoView {
    let spec = form.get_value();
    let error_banner = RwSignal::new_local(spec.error);
    let mut states = Vec::with_capacity(spec.fields.len());
    let mut field_labels = Vec::with_capacity(spec.fields.len());
    let mut field_views = Vec::with_capacity(spec.fields.len());

    for (index, field) in spec.fields.into_iter().enumerate() {
        field_labels.push(field.label.clone());
        let (state, control) = build_field_control(field, index == 0);
        states.push(state);
        field_views.push(control);
    }

    let states = StoredValue::new_local(states);
    let field_labels = StoredValue::new_local(field_labels);
    let submit = move || {
        let current_states = states.get_value();
        let labels = field_labels.get_value();
        let mut values = Vec::with_capacity(current_states.len());
        for (state, label) in current_states.iter().zip(labels.iter()) {
            match *state {
                FieldState::Text(sig) => values.push(FieldValue::Text(sig.get_untracked())),
                FieldState::Number { text, min, max } => {
                    let raw = text.get_untracked();
                    match validate_number(&raw, label, min, max) {
                        Ok(n) => values.push(FieldValue::Number(n)),
                        Err(msg) => {
                            error_banner.set(Some(msg));
                            return;
                        }
                    }
                }
                FieldState::Checkbox(sig) => {
                    values.push(FieldValue::Checkbox(sig.get_untracked()))
                }
                FieldState::Choice(sig) => values.push(FieldValue::Choice(sig.get_untracked())),
            }
        }
        once.finish(DialogResponse::Form(Some(values)));
    };
    let on_stop = move |_: &mut EventCx<'_, events::Click>| {
        cancel.get_value().cancel();
        modal.close();
    };

    view! {
        DialogHeader {
            text(class = "kirin-ext-dialog__attribution") {{attribution.get_value()}}
            DialogTitle {{spec.title}}
        }
        column(class = "kirin-ext-dialog__body") {
            {move || error_banner.get().map(|err| view! {
                text(class = "kirin-ext-dialog__error") {{err}}
            }.into_view())}
            {field_views}
        }
        DialogFooter {
            row(class = "kirin-ext-dialog__footer") {
                Button(variant = ButtonVariant::Destructive, size = ButtonSize::Sm, on:click = on_stop) {
                    {tr!("extension-dialog-stop")}
                }
                row(class = "kirin-ext-dialog__actions") {
                    Button(
                        variant = ButtonVariant::Outline,
                        on:click = move |_| once.finish(DialogResponse::Form(None))
                    ) {{tr!("cancel")}}
                    Button(
                        variant = ButtonVariant::Default,
                        on:click = move |_| submit()
                    ) {{tr!("extension-dialog-ok")}}
                }
            }
        }
    }
}

fn build_field_control(field: Field, focus: bool) -> (FieldState, AnyView) {
    let label = field.label;
    let desc_view = field
        .description
        .map(|d| view! { text(class = "kirin-ext-dialog__description") {{d}} }.into_view());
    match field.kind {
        FieldKind::Text(t) => {
            let sig = RwSignal::new_local(t.initial);
            let node = NodeRef::new();
            if focus {
                autofocus(node);
            }
            let placeholder = t.placeholder.unwrap_or_default();
            let view = AnyView::new(view! {
                column(class = "kirin-ext-dialog__field") {
                    text(class = "kirin-ext-dialog__label") {{label.clone()}}
                    column {
                        Input(value = sig, node_ref = node, placeholder = placeholder, label = label)
                    }
                    {desc_view}
                }
            });
            (FieldState::Text(sig), view)
        }
        FieldKind::Number(n) => {
            let sig = RwSignal::new_local(n.initial.to_string());
            let node = NodeRef::new();
            if focus {
                autofocus(node);
            }
            let view = AnyView::new(view! {
                column(class = "kirin-ext-dialog__field") {
                    text(class = "kirin-ext-dialog__label") {{label.clone()}}
                    column {
                        Input(value = sig, node_ref = node, label = label)
                    }
                    {desc_view}
                }
            });
            (
                FieldState::Number {
                    text: sig,
                    min: n.min,
                    max: n.max,
                },
                view,
            )
        }
        FieldKind::Checkbox(initial) => {
            let sig = RwSignal::new_local(initial);
            let checked = Binding::controlled(
                Signal::derive_local(move || {
                    if sig.get() {
                        Checked::Yes
                    } else {
                        Checked::No
                    }
                }),
                move |state: Checked| sig.set(matches!(state, Checked::Yes)),
            );
            let view = AnyView::new(view! {
                column(class = "kirin-ext-dialog__field") {
                    row(class = "kirin-ext-dialog__checkbox-row") {
                        Checkbox(checked = checked)
                        text(class = "kirin-ext-dialog__label") {{label}}
                    }
                    {desc_view}
                }
            });
            (FieldState::Checkbox(sig), view)
        }
        FieldKind::Choice(c) => {
            let initial = if c.options.iter().any(|o| o.value == c.initial) {
                c.initial
            } else {
                c.options
                    .first()
                    .map(|o| o.value.clone())
                    .unwrap_or_default()
            };
            let sig = RwSignal::new_local(initial);
            let options = StoredValue::new_local(c.options);
            let view = AnyView::new(view! {
                column(class = "kirin-ext-dialog__field") {
                    text(class = "kirin-ext-dialog__label") {{label.clone()}}
                    Select(value = sig) {
                        SelectTrigger(size = SelectTriggerSize::Sm, label = label) {
                            SelectValue()
                        }
                        SelectContent {
                            {options
                                .get_value()
                                .into_iter()
                                .map(|opt| {
                                    view! {
                                        SelectItem(value = opt.value, text = opt.label.clone()) {{opt.label}}
                                    }
                                    .into_view()
                                })
                                .collect::<Vec<_>>()}
                        }
                    }
                    {desc_view}
                }
            });
            (FieldState::Choice(sig), view)
        }
    }
}

/// Filters `items` case-insensitively by `query`, returning `(original_index, item)` pairs.
fn filter_items(items: &[String], query: &str) -> Vec<(usize, String)> {
    let needle = query.trim().to_lowercase();
    items
        .iter()
        .enumerate()
        .filter(|(_, item)| needle.is_empty() || item.to_lowercase().contains(&needle))
        .map(|(idx, item)| (idx, item.clone()))
        .collect()
}

/// Validates a number form field input against optional inclusive `min`/`max` bounds.
fn validate_number(
    raw: &str,
    label: &str,
    min: Option<i64>,
    max: Option<i64>,
) -> Result<i64, String> {
    let value = raw
        .trim()
        .parse::<i64>()
        .map_err(|_| tr!("extension-dialog-number-invalid", field = label))?;
    if let Some(min) = min
        && value < min
    {
        return Err(tr!(
            "extension-dialog-number-min",
            field = label,
            min = min
        ));
    }
    if let Some(max) = max
        && value > max
    {
        return Err(tr!(
            "extension-dialog-number-max",
            field = label,
            max = max
        ));
    }
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filter_items_preserves_original_indexes() {
        let items = vec![
            "alpha".into(),
            "Beta".into(),
            "alphabet".into(),
            "gamma".into(),
        ];
        assert_eq!(
            filter_items(&items, "ALPH"),
            vec![(0, "alpha".into()), (2, "alphabet".into())]
        );
        assert_eq!(filter_items(&items, "").len(), 4);
    }

    #[test]
    fn validate_number_checks_integer_and_bounds() {
        assert_eq!(validate_number(" 42 ", "Count", Some(0), Some(100)), Ok(42));
        assert!(validate_number("abc", "Count", None, None).is_err());
        assert!(validate_number("-1", "Count", Some(0), Some(100)).is_err());
        assert!(validate_number("101", "Count", Some(0), Some(100)).is_err());
    }
}
