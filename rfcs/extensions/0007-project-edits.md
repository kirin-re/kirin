# 0007: Project edits and undo

**Status:** Draft. The `extensions` branch stages annotation edits in a `knowledge::Batch` and commits them as one undo step. The project is busy for the whole run.

## Summary

Every edit an extension makes is staged during the run and committed as one transaction when the command succeeds. The user undoes it in one step, labelled with the command and the extension. To make this possible for every kind of edit, and not just names and comments, Kirin's knowledge edits are split into two steps: computing the changes and committing them. Kirin's own forms use the same two steps.

## Kirin today

`kirin_app::knowledge::Knowledge` owns the project's knowledge snapshot. Each kind of edit is a method that validates its input, computes a list of `Change`s (an assertion key with its value before and after), and commits them as one transaction with an `Action` that names the undo step:

- `edit` for names and comments,
- `edit_function`, `edit_declaration`, and `edit_call_signature` for functions and their signatures,
- `edit_types` and `adopt_type` for user types,
- `classify` and `classify_ranges` for data items,
- `edit_local_name`, `edit_local_type`, `edit_local_comment`, and `split_local` for locals,
- and others for memory layout, constant display, seeds, and union fields.

Each method commits on its own, so two edits are two undo steps. The extensions branch added `Batch`, `batch_annotation`, and `commit_batch` for annotations only.

## Design

### Two steps for every edit

Each edit method is split into:

1. a **staging** method that validates the input against the snapshot and the changes already in a `Batch`, and adds its changes to the batch, and
2. the existing **commit**, which becomes `commit_batch(expected_revision, action, batch)` for every kind.

The current one-step methods remain as short functions that create a batch, stage one edit, and commit, because the forms call them. There is one implementation of each edit, and the forms and extensions share it.

Staging must read the batch as well as the snapshot. For example, an extension that creates a function and then renames it must see the function. `Batch::value` does this for annotations today. Every kind of knowledge that can be staged needs the same lookup.

### Origin

Each assertion records its origin. Edits from a run are recorded as `Origin::Extension(id)` so that Kirin can later show which extension made a change, or offer to remove everything an extension did.

### Undo label

The undo step is labelled `Action::RunExtension { extension, command }`, which shows as "Comment on callers (Callers)" in the Edit menu.

### Concurrency with the user

Today the project is busy while a command runs, so the user cannot edit anything until it finishes. That is safe but blocks the user for as long as the extension takes.

Instead, a run reads its snapshot without blocking the project. At commit time, Kirin validates two kinds of conflicts against the current knowledge:

1. **Assertion conflicts:** Every staged change's *before* value must still match the current value of the same assertion.
2. **Structural conflicts:** Any staged range or structural edit (such as `data::classify` or `functions::create-function`) must not overlap a byte range or function modified concurrently since the run's snapshot revision, even when the assertions have different start addresses.

- If both checks pass, the batch commits on top of whatever the user changed in the meantime. Edits to disjoint assertions and non-overlapping ranges do not conflict.
- If either check fails, the run fails with a message explaining that the project changed in a conflicting area while the command ran, and nothing is committed.

This keeps the user's work and the extension's work independent without allowing overlapping structural edits to corrupt layout, and it is the rule that later allows several runs at once (0006).

## Sections that edit

Each staging method becomes the setter of a section. The setters need `edit-project` (0005).

| Section | Setters | Knowledge methods |
| --- | --- | --- |
| `annotations` | `set-annotation` | `edit` (built) |
| `functions` | `create-function`, `set-signature`, `set-noreturn` | `edit_function`, `edit_declaration` |
| `types` | `define-type`, `remove-type` | `edit_types` |
| `data` | `classify` | `classify`, `classify_ranges` |
| `locals` | `set-local-name`, `set-local-type` | `edit_local_name`, `edit_local_type` |

Each row is a separate piece of work, done when the section is added.

## Open questions

1. Should a successful command with no edits create an undo step? Today it does not.
2. Should the user be able to review a run's staged edits—or retry after a conflict on a long run—before they are discarded?
