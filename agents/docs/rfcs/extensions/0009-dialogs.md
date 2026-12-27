# 0009: Dialogs

**Status:** Draft. Not built.

## Summary

The `dialogs` interface lets a running command ask the user something: confirm an action, choose from a list, enter text, fill in a small form, or choose a file. The call blocks the extension until the user answers or dismisses the dialog. Kirin renders every dialog in its own style from a declarative description, attributes it to the extension, and gives the user a direct way to stop the run.

## The interface

```wit
interface dialogs {
    use common.{error};
    use ui.{field, field-value};

    record dialog-form {
        title: string,
        /// Optional error message shown above the fields when re-prompting.
        error: option<string>,
        fields: list<field>,
    }

    record file {
        /// Base file name, without any directory path.
        name: string,
        content: list<u8>,
    }

    /// Asks a question with buttons. Returns the index of the chosen button, or `none` if the
    /// user dismissed the dialog.
    confirm: func(title: string, message: string, buttons: list<string>) -> result<option<u32>, error>;

    /// Asks for one line of text. Returns `none` if the user cancelled.
    input: func(title: string, label: string, initial: string) -> option<string>;

    /// Asks the user to choose items from a list. Returns the indexes of the chosen items.
    choose: func(title: string, items: list<string>, multiple: bool) -> result<option<list<u32>>, error>;

    /// Shows a form. Returns one value per field (matching `form.fields` order), or `none` if the
    /// user cancelled.
    form: func(form: dialog-form) -> result<option<list<field-value>>, error>;

    /// Asks the user to choose a file and returns its base name and content.
    open-file: func(title: string, extensions: list<string>) -> result<option<file>, error>;

    /// Asks the user where to save `content`, and saves it there.
    save-file: func(title: string, name: string, content: list<u8>) -> result<bool, error>;
}
```

A `form` has a title, an optional validation message, and a list of fields: text, number, check box, and choice from a list, each with a label, an initial value, and an optional description. The fields are components of the `ui` interface, which panels also use (0011). Kirin validates the field types. The extension validates the meaning and can show the form again with `form.error` set if the answer is wrong.

`open-file` and `save-file` are the only access an extension has to files. The user chooses the file, and Kirin reads or writes it. The host never sees a path it could reuse.

Dialogs are available only while a command runs. A dialog belongs to the main window in which the command was started.

## Limits and safety

To prevent a buggy or hostile extension from freezing the UI or trapping the user in an infinite dialog loop:

- **Attribution and escape hatch:** Every extension dialog shows the extension's name and a **Stop extension** action that cancels the run immediately.
- **Dialog size caps:** `confirm` accepts 1 to 8 buttons, `form` accepts at most 64 fields, and `choose` accepts at most 4096 items. Calls outside these bounds fail immediately with `error.invalid` without opening a dialog.
- **File size caps:** `open-file` reads at most 16 MiB (matching `read-bytes`) and returns `error.invalid` if the chosen file is larger. `save-file` accepts at most 64 MiB and returns `error.invalid` otherwise.

## How a call reaches the UI thread

Calls are answered on a Kirin worker thread (0001), and dialogs need the UI thread. The service of the `dialogs` interface does not show anything itself. It receives a *dialog answerer* when the run starts: a function that takes a dialog request and the run's `Cancellation` handle, and returns the user's answer, blocking until there is one.

```mermaid
sequenceDiagram
    participant H as Host
    participant W as Kirin worker (session)
    participant UI as Kirin UI thread
    H->>W: Call::Dialogs(Confirm)
    W->>UI: dialog request + cancellation handle
    UI->>UI: show the dialog
    UI->>W: answer over a one-shot channel
    W->>H: Return::Dialogs(Choice)
```

- The desktop provides an answerer that sends the request to a task on the UI thread and waits on a one-shot channel for the reply.
- Tests provide an answerer that returns scripted answers so that a test can drive an extension's dialogs without a UI.
- A future front end without a UI, such as an MCP server, provides an answerer that returns `none` for every dialog.

### Cancellation

Because `Host::exchange` is blocked inside `answer(call)` while a dialog is open, the dialog answerer must observe the run's `Cancellation` handle directly (rather than relying on `exchange`'s polling loop). When the user cancels the run from the status bar, menu, or the dialog's **Stop extension** button, Kirin closes the dialog immediately, unblocks the worker, and terminates the host. If the dialog's window closes, the dialog is dismissed and the call returns `none`.

### Time limits

A run has no time limit (0006), so a dialog can wait for as long as the user takes.

## Changes to Kirin

- Kirin's `Prompt` (`workspace/prompt.rs`) shows a title, a description, and buttons that run callbacks. `confirm` can use it with an extension attribution header and cancel action.
- Kirin has no generic form. Its forms (`forms/`) are components written one by one. The `form` call needs a renderer that builds a dialog from a list of fields. It is the same renderer that draws extension panels (0011). Simple forms of Kirin's own, such as the annotation form, could use the same renderer, which would test it with real use.
- `choose` needs a list dialog with search. The command palette's list could be the starting point.
- The file dialogs already exist: `widgets::dialogs::pick_file`, which the import uses.

## Open questions

1. Should an extension be able to show a non-modal panel of results that stays open after the run, such as a list of findings the user clicks through? Panels (0011) cover this when the extension keeps a resident host; a lighter read-only results view remains an option if needed.
