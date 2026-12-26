use protocol::{Item, ItemId, ItemStatus, MoveTarget, NewItem, PatchItem};
use serde::{Deserialize, Serialize};

/// Stable scope identifier separating remote server libraries and future local standalone libraries.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct LibraryId(String);

impl LibraryId {
    pub fn remote(origin: impl AsRef<str>) -> Self {
        let normalized = origin.as_ref().trim().trim_end_matches('/');
        Self(format!("remote:{normalized}"))
    }

    pub fn local(id: impl AsRef<str>) -> Self {
        Self(format!("local:{}", id.as_ref().trim()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Origin of an item mutation so history-driven actions never recursively push new history entries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MutationOrigin {
    User,
    History,
    Notification,
}

/// Canonical domain-level item mutations shared across Web, Windows Main, Island, and Notifications.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ItemAction {
    Create {
        input: NewItem,
    },
    Edit {
        id: ItemId,
        patch: PatchItem,
        base_version: Option<u32>,
    },
    /// Explicit target completion state (never toggle blindly without reading current state).
    SetCompleted {
        id: ItemId,
        completed: bool,
    },
    Delete {
        id: ItemId,
        base_version: Option<u32>,
    },
    Restore {
        id: ItemId,
    },
    Move {
        id: ItemId,
        target: MoveTarget,
    },
}

/// History stack navigation actions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HistoryAction {
    Undo,
    Redo,
}

/// Cross-client view navigation intents (each platform maps these to URL/window/focus).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum NavigationAction {
    Home,
    OpenItem { id: ItemId },
    NewItem,
    OpenSettings,
    Back,
}

/// Result of validating and normalizing an [`ItemAction`] against the currently known item state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActionPlan {
    /// Target state is already satisfied (e.g., completing an already-completed item).
    Noop,
    /// Action should be dispatched to the active library executor.
    Execute {
        action: ItemAction,
        origin: MutationOrigin,
    },
}

/// Plan an [`ItemAction`] against optional cached state `current`.
///
/// Guarantees:
/// - `SetCompleted(true)` on an already-`Done` item is a `Noop` (prevents duplicate API writes and
///   spurious history entries from notifications, checkboxes, or double clicks).
/// - `SetCompleted(false)` on an already-`Open` item is a `Noop`.
/// - `Delete` on an already soft-deleted item is a `Noop`, and fills `base_version` from cache.
/// - `Restore` on a non-deleted item is a `Noop`.
/// - `Edit` fills `base_version` from cache when omitted.
pub fn plan_item_action(
    action: ItemAction,
    current: Option<&Item>,
    origin: MutationOrigin,
) -> ActionPlan {
    match action {
        ItemAction::SetCompleted { id, completed } => {
            if let Some(item) = current {
                let is_done = item.status == ItemStatus::Done;
                if is_done == completed {
                    return ActionPlan::Noop;
                }
            }
            ActionPlan::Execute {
                action: ItemAction::SetCompleted { id, completed },
                origin,
            }
        }
        ItemAction::Delete { id, base_version } => {
            if let Some(item) = current
                && item.deleted_at.is_some()
            {
                return ActionPlan::Noop;
            }
            let version = base_version.or_else(|| current.map(|i| i.version));
            ActionPlan::Execute {
                action: ItemAction::Delete {
                    id,
                    base_version: version,
                },
                origin,
            }
        }
        ItemAction::Restore { id } => {
            if let Some(item) = current
                && item.deleted_at.is_none()
            {
                return ActionPlan::Noop;
            }
            ActionPlan::Execute {
                action: ItemAction::Restore { id },
                origin,
            }
        }
        ItemAction::Edit {
            id,
            patch,
            base_version,
        } => {
            let version = base_version.or_else(|| current.map(|i| i.version));
            ActionPlan::Execute {
                action: ItemAction::Edit {
                    id,
                    patch,
                    base_version: version,
                },
                origin,
            }
        }
        other => ActionPlan::Execute {
            action: other,
            origin,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use protocol::{ItemKind, Priority, SortKey, Timestamp};

    fn sample_item(status: ItemStatus, deleted: bool) -> Item {
        let now: Timestamp = "2026-12-26T10:00:00+08:00".parse().unwrap();
        Item {
            id: ItemId::new(),
            kind: ItemKind::Todo,
            title: "写代码".into(),
            notes: String::new(),
            status,
            schedule: None,
            reminders: vec![],
            priority: Priority::NONE,
            tags: vec![],
            sort_key: SortKey::default(),
            completed_at: (status == ItemStatus::Done).then_some(now),
            deleted_at: deleted.then_some(now),
            created_at: now,
            updated_at: now,
            version: 7,
            rev: 12,
        }
    }

    #[test]
    fn set_completed_skips_when_already_in_target_state() {
        let done = sample_item(ItemStatus::Done, false);
        assert_eq!(
            plan_item_action(
                ItemAction::SetCompleted {
                    id: done.id,
                    completed: true,
                },
                Some(&done),
                MutationOrigin::Notification,
            ),
            ActionPlan::Noop
        );

        let open = sample_item(ItemStatus::Open, false);
        assert_eq!(
            plan_item_action(
                ItemAction::SetCompleted {
                    id: open.id,
                    completed: false,
                },
                Some(&open),
                MutationOrigin::User,
            ),
            ActionPlan::Noop
        );
        assert!(matches!(
            plan_item_action(
                ItemAction::SetCompleted {
                    id: open.id,
                    completed: true,
                },
                Some(&open),
                MutationOrigin::Notification,
            ),
            ActionPlan::Execute {
                action: ItemAction::SetCompleted { completed: true, .. },
                origin: MutationOrigin::Notification,
            }
        ));
    }

    #[test]
    fn delete_and_edit_inherit_cached_version_and_guard_redundant_states() {
        let active = sample_item(ItemStatus::Open, false);
        assert_eq!(
            plan_item_action(
                ItemAction::Restore { id: active.id },
                Some(&active),
                MutationOrigin::User,
            ),
            ActionPlan::Noop
        );
        assert_eq!(
            plan_item_action(
                ItemAction::Delete {
                    id: active.id,
                    base_version: None,
                },
                Some(&active),
                MutationOrigin::User,
            ),
            ActionPlan::Execute {
                action: ItemAction::Delete {
                    id: active.id,
                    base_version: Some(7),
                },
                origin: MutationOrigin::User,
            }
        );

        let deleted = sample_item(ItemStatus::Open, true);
        assert_eq!(
            plan_item_action(
                ItemAction::Delete {
                    id: deleted.id,
                    base_version: None,
                },
                Some(&deleted),
                MutationOrigin::User,
            ),
            ActionPlan::Noop
        );
    }
}
