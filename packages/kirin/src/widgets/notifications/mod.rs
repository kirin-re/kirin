//! Unified Notification Center for transient notices and active progress items.
//!
//! Notices appear as auto-dismissing floating toasts and stay in Notification Center history
//! until closed or cleared. Active progress items float as toasts after a short grace period so
//! brief operations do not flash, and update in place; hiding a progress toast removes it from
//! the floating stack while keeping it active in the status bar and Notification Center until
//! cleared.

use std::collections::BTreeMap;
use std::rc::Rc;
use std::time::Duration;

use zgui::prelude::*;

mod card;

pub use crate::widgets::alert_strip::Tone;
pub use card::{NotificationCardProps, NotificationSurface, NotificationToasterProps};

const MAX_NOTICES_PER_SCOPE: usize = 50;
const NOTICE_TOAST_DURATION_INFO: Duration = Duration::from_secs(4);
const NOTICE_TOAST_DURATION_ALERT: Duration = Duration::from_secs(6);
const PROGRESS_TOAST_DELAY: Duration = Duration::from_millis(400);
const TOAST_TICK: Duration = Duration::from_millis(100);
const EXIT_ANIMATION_DURATION: Duration = Duration::from_millis(260);

/// Stable key identifying a notification or progress slot.
pub type NotificationKey = u64;

/// Target window for a notification.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum NotificationScope {
    Window(WindowId),
    Global,
}

impl NotificationScope {
    fn matches(self, window: Option<WindowId>) -> bool {
        match (self, window) {
            (Self::Global, _) => true,
            (Self::Window(target), Some(current)) => target == current,
            (Self::Window(_), None) => true,
        }
    }
}

/// Lifecycle kind of a notification.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotificationKind {
    Notice { tone: Tone },
    Progress { fraction: Option<(u64, u64)> },
}

/// Optional clickable action attached to a notification.
#[derive(Clone)]
pub struct NotificationAction {
    pub label: String,
    pub on_click: Rc<dyn Fn()>,
}

/// One entry in the Notification Center.
#[derive(Clone)]
pub struct Notification {
    pub key: NotificationKey,
    pub scope: NotificationScope,
    pub source: Option<String>,
    pub message: String,
    pub kind: NotificationKind,
    pub actions: Vec<NotificationAction>,
    pub unread: bool,
    pub toast_visible: bool,
    pub toast_dismissed: bool,
    pub toast_closing: bool,
    pub closing: bool,
    pub seq: u64,
}

/// Shared Notification Center state and floating toast store.
#[derive(Copy, Clone)]
pub struct NotificationCenter {
    entries: RwSignal<BTreeMap<NotificationKey, Notification>, LocalStorage>,
    open_popovers: RwSignal<Vec<WindowId>, LocalStorage>,
    toast_hold_count: StoredValue<usize, LocalStorage>,
    next_seq: StoredValue<u64, LocalStorage>,
    next_notice_key: StoredValue<u64, LocalStorage>,
}

impl NotificationCenter {
    pub fn new() -> Self {
        Self {
            entries: RwSignal::new_local(BTreeMap::new()),
            open_popovers: RwSignal::new_local(Vec::new()),
            toast_hold_count: StoredValue::new_local(0),
            next_seq: StoredValue::new_local(1),
            // Reserve the `0xf0..` prefix for auto-generated notice keys so they never collide
            // with panel IDs or extension progress slot hashes.
            next_notice_key: StoredValue::new_local(0xf000_0000_0000_0001),
        }
    }

    /// Convenience helper for internal notices without a source label or actions.
    pub fn show(self, window: Option<WindowId>, tone: Tone, message: impl Into<String>) {
        self.notify(window, None, tone, message);
    }

    /// Shows a notice as a floating toast and records it in Notification Center history.
    pub fn notify(
        self,
        window: Option<WindowId>,
        source: Option<String>,
        tone: Tone,
        message: impl Into<String>,
    ) {
        self.notify_with_actions(window, source, tone, message, Vec::new());
    }

    /// Shows a notice with optional action buttons as a floating toast and records it in history.
    pub fn notify_with_actions(
        self,
        window: Option<WindowId>,
        source: Option<String>,
        tone: Tone,
        message: impl Into<String>,
        actions: Vec<NotificationAction>,
    ) {
        let message = message.into();
        match tone {
            Tone::Error => log::error!(target: "kirin::ui", "{message}"),
            Tone::Warning => log::warn!(target: "kirin::ui", "{message}"),
            _ => {}
        }

        let scope = window.map_or(NotificationScope::Global, NotificationScope::Window);
        let key = self.alloc_notice_key();
        let seq = self.alloc_seq();
        let unread = matches!(tone, Tone::Warning | Tone::Error);

        self.entries.update(|map| {
            map.insert(
                key,
                Notification {
                    key,
                    scope,
                    source,
                    message,
                    kind: NotificationKind::Notice { tone },
                    actions,
                    unread,
                    toast_visible: true,
                    toast_dismissed: false,
                    toast_closing: false,
                    closing: false,
                    seq,
                },
            );
            prune_notices(map, scope);
        });

        let duration = match tone {
            Tone::Warning | Tone::Error => NOTICE_TOAST_DURATION_ALERT,
            Tone::Info | Tone::Progress => NOTICE_TOAST_DURATION_INFO,
        };
        crate::state::tasks::run(async move {
            let mut elapsed = Duration::ZERO;
            while elapsed < duration {
                crate::state::tasks::sleep(TOAST_TICK).await;
                let still_visible = self.entries.with_untracked(|map| {
                    map.get(&key)
                        .is_some_and(|e| e.toast_visible && !e.toast_closing && !e.closing)
                });
                if !still_visible {
                    return;
                }
                if !self.is_toast_held() {
                    elapsed += TOAST_TICK;
                }
            }
            self.dismiss_toast(key);
        });
    }

    /// Starts or updates an active progress item keyed by `owner`.
    ///
    /// New progress items wait briefly before appearing as floating toasts so short-lived
    /// operations do not flash. Updating an existing `owner` preserves its `seq` and toast
    /// visibility so concurrent ticks do not reorder the status bar or reopen a hidden toast.
    pub fn set_progress(
        self,
        owner: NotificationKey,
        window: Option<WindowId>,
        source: Option<String>,
        message: String,
        fraction: Option<(u64, u64)>,
        actions: Vec<NotificationAction>,
    ) {
        let scope = window.map_or(NotificationScope::Global, NotificationScope::Window);
        let fraction = fraction
            .filter(|(_, total)| *total > 0)
            .map(|(d, t)| (d.min(t), t));
        let unchanged = self.entries.with_untracked(|map| {
            map.get(&owner).is_some_and(|cur| {
                !cur.closing
                    && cur.scope == scope
                    && cur.source == source
                    && cur.message == message
                    && cur.kind == NotificationKind::Progress { fraction }
                    && cur.actions.len() == actions.len()
                    && cur
                        .actions
                        .iter()
                        .zip(&actions)
                        .all(|(a, b)| a.label == b.label)
            })
        });
        if unchanged {
            return;
        }
        let mut newly_started_seq = None;
        self.entries.update(|map| {
            let (seq, toast_visible, toast_dismissed, toast_closing) = match map.get(&owner) {
                Some(cur) if !cur.closing => (
                    cur.seq,
                    cur.toast_visible,
                    cur.toast_dismissed,
                    cur.toast_closing,
                ),
                _ => {
                    let seq = self.alloc_seq();
                    newly_started_seq = Some(seq);
                    (seq, false, false, false)
                }
            };
            map.insert(
                owner,
                Notification {
                    key: owner,
                    scope,
                    source,
                    message,
                    kind: NotificationKind::Progress { fraction },
                    actions,
                    unread: false,
                    toast_visible,
                    toast_dismissed,
                    toast_closing,
                    closing: false,
                    seq,
                },
            );
        });

        if let Some(seq) = newly_started_seq {
            crate::state::tasks::run(async move {
                crate::state::tasks::sleep(PROGRESS_TOAST_DELAY).await;
                let should_show = self.entries.with_untracked(|map| {
                    map.get(&owner).is_some_and(|entry| {
                        entry.seq == seq
                            && !entry.closing
                            && !entry.toast_dismissed
                            && !entry.toast_visible
                    })
                });
                if should_show {
                    self.entries.update(|map| {
                        if let Some(entry) = map.get_mut(&owner)
                            && entry.seq == seq
                            && !entry.closing
                            && !entry.toast_dismissed
                        {
                            entry.toast_visible = true;
                        }
                    });
                }
            });
        }
    }

    /// Animates a notification out of the floating toast stack without removing it from the
    /// Notification Center.
    pub fn dismiss_toast(self, key: NotificationKey) {
        let seq = self.entries.with_untracked(|map| {
            map.get(&key)
                .filter(|e| e.toast_visible && !e.toast_closing)
                .map(|e| e.seq)
        });
        let Some(seq) = seq else {
            return;
        };
        self.entries.update(|map| {
            if let Some(entry) = map.get_mut(&key)
                && entry.seq == seq
            {
                entry.toast_dismissed = true;
                entry.toast_closing = true;
            }
        });
        crate::state::tasks::run(async move {
            crate::state::tasks::sleep(EXIT_ANIMATION_DURATION).await;
            self.entries.update(|map| {
                if let Some(entry) = map.get_mut(&key)
                    && entry.seq == seq
                    && entry.toast_closing
                {
                    entry.toast_visible = false;
                    entry.toast_closing = false;
                }
            });
        });
    }

    /// Animates out and removes a progress item or notice from both the toast stack and the
    /// Notification Center.
    pub fn clear(self, key: NotificationKey) {
        let seq = self
            .entries
            .with_untracked(|map| map.get(&key).filter(|e| !e.closing).map(|e| e.seq));
        let Some(seq) = seq else {
            return;
        };
        self.entries.update(|map| {
            if let Some(entry) = map.get_mut(&key)
                && entry.seq == seq
            {
                entry.closing = true;
                entry.toast_dismissed = true;
                entry.toast_closing = true;
                entry.unread = false;
            }
        });
        crate::state::tasks::run(async move {
            crate::state::tasks::sleep(EXIT_ANIMATION_DURATION).await;
            self.entries.update(|map| {
                let should_remove = map
                    .get(&key)
                    .is_some_and(|entry| entry.seq == seq && entry.closing);
                if should_remove {
                    map.remove(&key);
                }
            });
        });
    }

    /// Animates out and clears all non-progress notices visible in `window`, keeping active
    /// progress items.
    pub fn clear_notices(self, window: Option<WindowId>) {
        let mut to_remove: Vec<(NotificationKey, u64)> = Vec::new();
        self.entries.update(|map| {
            for entry in map.values_mut() {
                if matches!(entry.kind, NotificationKind::Notice { .. })
                    && entry.scope.matches(window)
                    && !entry.closing
                {
                    entry.closing = true;
                    entry.toast_dismissed = true;
                    entry.toast_closing = true;
                    entry.unread = false;
                    to_remove.push((entry.key, entry.seq));
                }
            }
        });
        if to_remove.is_empty() {
            return;
        }
        crate::state::tasks::run(async move {
            crate::state::tasks::sleep(EXIT_ANIMATION_DURATION).await;
            self.entries.update(|map| {
                for (key, seq) in to_remove {
                    let should_remove = map
                        .get(&key)
                        .is_some_and(|entry| entry.seq == seq && entry.closing);
                    if should_remove {
                        map.remove(&key);
                    }
                }
            });
        });
    }

    /// Marks all notices visible in `window` as read.
    pub fn mark_read(self, window: Option<WindowId>) {
        let has_unread = self.entries.with_untracked(|map| {
            map.values()
                .any(|entry| entry.unread && !entry.closing && entry.scope.matches(window))
        });
        if !has_unread {
            return;
        }
        self.entries.update(|map| {
            for entry in map.values_mut() {
                if entry.scope.matches(window) {
                    entry.unread = false;
                }
            }
        });
    }

    /// Tracks whether the Notification Center popover is open in `window`.
    pub fn set_popover_open(self, window: Option<WindowId>, open: bool) {
        let Some(window) = window else {
            return;
        };
        let currently_open = self
            .open_popovers
            .with_untracked(|list| list.contains(&window));
        if currently_open == open {
            return;
        }
        self.open_popovers.update(|list| {
            if open {
                if !list.contains(&window) {
                    list.push(window);
                }
            } else {
                list.retain(|&id| id != window);
            }
        });
    }

    /// Returns whether the Notification Center popover is open in `window`.
    pub fn is_popover_open(self, window: Option<WindowId>) -> bool {
        let Some(window) = window else {
            return false;
        };
        self.open_popovers.with(|list| list.contains(&window))
    }

    /// Pauses floating toast auto-dismiss timers while a pointer hovers over a toast stack.
    pub fn hold_toasts(self) {
        self.toast_hold_count.try_update_value(|count| {
            *count = count.saturating_add(1);
        });
    }

    /// Resumes floating toast auto-dismiss timers when a pointer leaves a toast stack.
    pub fn release_toasts(self) {
        self.toast_hold_count.try_update_value(|count| {
            *count = count.saturating_sub(1);
        });
    }

    fn is_toast_held(self) -> bool {
        self.toast_hold_count
            .try_with_value(|count| *count > 0)
            .unwrap_or(false)
    }

    /// Returns the current entry for `key`, tracking reactive updates.
    pub fn get(self, key: NotificationKey) -> Option<Notification> {
        self.entries.with(|map| map.get(&key).cloned())
    }

    /// Returns up to `limit` visible floating toast keys for `window`, ordered oldest-to-newest
    /// so the newest toast sits closest to the bottom-right corner.
    pub fn toast_keys(self, window: Option<WindowId>, limit: usize) -> Vec<NotificationKey> {
        self.entries.with(|map| {
            let mut visible: Vec<(u64, NotificationKey)> = map
                .values()
                .filter(|entry| entry.toast_visible && entry.scope.matches(window))
                .map(|entry| (entry.seq, entry.key))
                .collect();
            visible.sort_by_key(|a| std::cmp::Reverse(a.0));
            visible.truncate(limit);
            visible.reverse();
            visible.into_iter().map(|(_, key)| key).collect()
        })
    }

    /// Returns `(active_progress, notices, unread_count)` visible in `window`, newest first.
    ///
    /// Entries currently playing their exit animation are included in the returned lists so
    /// popover rows animate out smoothly, while `unread_count` counts only non-closing notices.
    pub fn snapshot(
        self,
        window: Option<WindowId>,
    ) -> (Vec<Notification>, Vec<Notification>, usize) {
        self.entries.with(|map| {
            let mut active = Vec::new();
            let mut notices = Vec::new();
            let mut unread = 0usize;
            for entry in map.values() {
                if !entry.scope.matches(window) {
                    continue;
                }
                match entry.kind {
                    NotificationKind::Progress { .. } => active.push(entry.clone()),
                    NotificationKind::Notice { .. } => {
                        if entry.unread && !entry.closing {
                            unread += 1;
                        }
                        notices.push(entry.clone());
                    }
                }
            }
            active.sort_by_key(|a| std::cmp::Reverse(a.seq));
            notices.sort_by_key(|a| std::cmp::Reverse(a.seq));
            (active, notices, unread)
        })
    }

    fn alloc_seq(self) -> u64 {
        self.next_seq
            .try_update_value(|n| {
                let id = *n;
                *n = n.wrapping_add(1);
                id
            })
            .unwrap_or(0)
    }

    fn alloc_notice_key(self) -> NotificationKey {
        self.next_notice_key
            .try_update_value(|n| {
                let id = *n;
                *n = n.wrapping_add(1);
                id
            })
            .unwrap_or(0xf000_0000_0000_0001)
    }
}

fn prune_notices(map: &mut BTreeMap<NotificationKey, Notification>, scope: NotificationScope) {
    let mut keys: Vec<(bool, u64, NotificationKey)> = map
        .values()
        .filter(|e| e.scope == scope && matches!(e.kind, NotificationKind::Notice { .. }))
        .map(|e| (e.unread, e.seq, e.key))
        .collect();
    if keys.len() <= MAX_NOTICES_PER_SCOPE {
        return;
    }
    // Evict read notices before unread ones, oldest first.
    keys.sort_by_key(|&(unread, seq, _)| (unread, seq));
    let excess = keys.len() - MAX_NOTICES_PER_SCOPE;
    for (_, _, key) in keys.into_iter().take(excess) {
        map.remove(&key);
    }
}

impl Default for NotificationCenter {
    fn default() -> Self {
        Self::new()
    }
}
