# 0001: Notification Center

- **Status:** Accepted
- **Scope:** Kirin desktop (`kirin`) and Extensions (`kirin-extension-api`, `kirin-extension-protocol`, `kirin-extension-host`)

## Motivation

Kirin previously reported background work and transient notices through two separate mechanisms:

1. **Toasts (`App.toasts`):** Ephemeral popups that disappeared automatically with no history, making missed warnings or errors unrecoverable.
2. **Status-bar progress (`Hub.progress`):** A single flat map of owner strings rendered beside one spinner, with no way to inspect concurrent operations or view determinate progress bars.

This RFC unifies both into a single **Notification Center** for Kirin internals and extensions alike. Banner alert strips (`AlertStrip`, shown inline above workspace or panel content) remain separate and internal-only.

## Data Model

Every item in `NotificationCenter` has a stable `NotificationKey` (`u64`), a scope (`Window(WindowId)` or `Global`), an optional `source` label (such as `"Analysis"`, `"Decompiler"`, or an extension's display name), a `message`, a `NotificationKind`, optional `actions`, an `unread` flag, and a monotonic insertion sequence `seq`:

- **`NotificationKind::Progress { fraction: Option<(u64, u64)> }`** — An active, long-running operation. `None` renders an indeterminate spinner; `Some((done, total))` renders a determinate progress bar and `done / total` counter. Updating an existing key preserves `seq` so concurrent ticks do not reorder the status bar.
- **`NotificationKind::Notice { tone: Tone }`** — A point-in-time `Info`, `Warning`, or `Error` message.

Decompiler interactive locking (`analysis::decode::interactive`) is tracked in a dedicated `Hub.decompiler_busy` set rather than inspecting notification state.

## Lifecycle & Toast Popups

- **Progress items** never spawn auto-hiding toast popups and never auto-expire. They remain in the Active section until cleared by their owner (or automatically cleared when an extension host stops or crashes).
- **Notices** push a transient toast popup in the target window (respecting `zgui_ui`'s visible toast cap) and remain in Notification Center history until dismissed or cleared.
  - `Warning` and `Error` notices are marked `unread = true` and logged to `kirin::ui`.
  - History is bounded (50 notices per scope, evicting oldest read notices first).

## Status Bar & Flyout UI

The bottom-right status-bar button (`workspace/chrome/notifications.rs`) opens the Notification Center popover:

- **While any progress item is active:** Shows the most recently added progress item (spinner or compact progress bar + message), a `+N` badge when other tasks are active, and an unread indicator when unread notices exist.
- **When idle:** Shows a compact inbox icon with an unread count badge when `> 0`.
- **Flyout (`Popover`):**
  - Header with title `"Notifications"` and a **Clear all** button (clears notices while keeping active progress items).
  - **Active** section listing all running progress items (newest first).
  - **Notices** section listing recent notices (newest first) with tone icon, source label, optional action buttons, and per-item dismiss.
  - Opening the flyout marks visible notices as read.

## Extension API (`notifications.wit`)

Extensions interact with the Notification Center through a single `notifications` interface (replacing the earlier separate `alerts` and `progress` interfaces):

```wit
interface notifications {
    enum tone { info, warning, error }

    /// Shows a non-blocking notice (pops up as a toast and stays in Notification Center history).
    notify: func(tone: tone, message: string);

    /// Starts or updates a keyed progress item in the Notification Center (`total == 0` = spinner).
    set-progress: func(id: string, message: string, done: u64, total: u64);

    /// Clears a previously set progress item.
    clear-progress: func(id: string);
}
```

- Extension progress slots are capped per `(workspace, extension)` and automatically cleared when the extension stops, crashes, is disabled, or its workspace closes.
- Banner alert strips (`AlertStrip`) are intentionally not exposed through `notifications.wit`.
