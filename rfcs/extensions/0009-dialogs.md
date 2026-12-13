# 0009: Dialogs

**Status:** Draft. Not built.

## Summary

The `dialogs` section lets a running command ask the user something: confirm an action, choose from a list, enter text, fill in a small form, or choose a file. The call blocks the extension until the user answers or dismisses the dialog. Kirin renders every dialog in its own style from a declarative description, and the extension never touches the UI.

## The section

```wit
interface dialogs {
    /// Asks a question with buttons. Returns the index of the chosen button, or `none` if the
    /// user dismissed the dialog.
    confirm: func(title: string, message: string, buttons: list<string>) -> option<u32>;

    /// Asks for one line of text. Returns `none` if the user cancelled.
    input: func(title: string, label: string, initial: string) -> option<string>;

    /// Asks the user to choose items from a list. Returns the indexes of the chosen items.
    choose: func(title: string, items: list<string>, multiple: bool) -> option<list<u32>>;

    /// Shows a form. Returns one value per field, in order, or `none` if the user cancelled.
    form: func(form: form) -> option<list<field-value>>;

    /// Asks the user to choose a file and returns its name and content.
    open-file: func(title: string, extensions: list<string>) -> result<option<file>, error>;

    /// Asks the user where to save `content`, and saves it there.
    save-file: func(title: string, name: string, content: list<u8>) -> result<bool, error>;
}
```

A `form` has a title and a list of fields: text, number, check box, and choice from a list, each with a label, an initial value, and an optional description. The fields are components of the `ui` section, which panels also use (0011). Kirin validates the field types. The extension validates the meaning, and can show the form again with an error message if the answer is wrong.

`open-file` and `save-file` are the only access an extension has to files. The user chooses the file, and Kirin reads or writes it. The host never sees a path it could reuse.

Dialogs are available only while a command runs. A dialog belongs to the main window in which the command was started.

## How a call reaches the UI thread

Calls are answered on a Kirin worker thread (0001), and dialogs need the UI thread. The service of the `dialogs` section does not show anything itself. It receives a *dialog answerer* when the run starts: a function that takes a dialog request and returns the user's answer, blocking until there is one.

```mermaid
sequenceDiagram
    participant H as Host
    participant W as Kirin worker (session)
    participant UI as Kirin UI thread
    H->>W: Call::Dialogs(Confirm)
    W->>UI: dialog request over a channel
    UI->>UI: show the dialog
    UI->>W: answer over a one-shot channel
    W->>H: Return::Dialogs(Choice)
```

- The desktop provides an answerer that sends the request to a task on the UI thread and waits on a one-shot channel for the reply.
- Tests provide an answerer that returns scripted answers, so that a test can drive an extension's dialogs without a UI.
- A future front end without a UI, such as an MCP server, provides an answerer that returns `none` for every dialog.

### Cancellation

If the user cancels the run while a dialog is open, Kirin closes the dialog and kills the host. If the dialog's window closes, the dialog is dismissed and the call returns `none`.

### Time limits

A run has no time limit (0006), so a dialog can wait for as long as the user takes.

## Changes to Kirin

- Kirin's `Prompt` (`workspace/prompt.rs`) shows a title, a description, and buttons that run callbacks. `confirm` can use it as it is.
- Kirin has no generic form. Its forms (`forms/`) are components written one by one. The `form` call needs a renderer that builds a dialog from a list of fields. It is the same renderer that draws extension panels (0011). Simple forms of Kirin's own, such as the annotation form, could use the same renderer, which would test it with real use.
- `choose` needs a list dialog with search. The command palette's list could be the starting point.
- The file dialogs already exist: `widgets::dialogs::pick_file`, which the import uses.

## Open questions

1. Should an extension be able to show a non-modal panel of results that stays open after the run, such as a list of findings the user clicks through? That needs a resident host (0001) or results that Kirin keeps, and fits better in a later results or panels part.
2. Should dialogs have a size limit, such as a maximum number of fields or list items, so that a buggy extension cannot freeze the UI with a huge dialog?
