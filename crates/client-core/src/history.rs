use crate::action::ItemAction;
use protocol::{Item, ItemId, ItemKind, MoveTarget, NewReminder, PatchItem, Priority, Schedule, Trigger};
use serde::{Deserialize, Serialize};
use thiserror::Error;

pub const MAX_HISTORY_ENTRIES: usize = 50;

/// Direction of a history traversal operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HistoryDirection {
    Undo,
    Redo,
}

/// Errors raised while planning or starting a history undo/redo step.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum HistoryStepError {
    #[error("正在执行撤销或重做，请稍候")]
    Busy,
    #[error("该事项已被其他设备修改了同一字段，无法直接撤销/重做")]
    Conflict { item_id: ItemId },
    #[error("原排序位置的参考事项已不存在，请重新选择位置")]
    MoveAnchorUnavailable,
}

fn reminders_to_new(item: &Item) -> Vec<NewReminder> {
    item.reminders
        .iter()
        .map(|r| NewReminder {
            id: Some(r.id),
            trigger: r.trigger.clone(),
        })
        .collect()
}

fn reminder_triggers(reminders: &[NewReminder]) -> Vec<&Trigger> {
    reminders.iter().map(|r| &r.trigger).collect()
}

fn item_reminder_triggers(item: &Item) -> Vec<&Trigger> {
    item.reminders.iter().map(|r| &r.trigger).collect()
}

/// Minimal field-level diff between two item states (`before` -> `after`).
///
/// Captures only fields that actually changed so:
/// - Undo/redo patches preserve concurrent remote edits to unrelated fields.
/// - Schedule supports full 3-state semantics: unchanged (`None`), cleared (`Some(None)`), set (`Some(Some(s))`).
/// - Editable reminders are included and restored cleanly on both Web and Windows.
/// - `status` is never written as part of an edit patch.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ItemFieldDiff {
    pub kind: Option<(ItemKind, ItemKind)>,
    pub title: Option<(String, String)>,
    pub notes: Option<(String, String)>,
    pub schedule: Option<(Option<Schedule>, Option<Schedule>)>,
    pub reminders: Option<(Vec<NewReminder>, Vec<NewReminder>)>,
    pub priority: Option<(Priority, Priority)>,
    pub tags: Option<(Vec<String>, Vec<String>)>,
}

impl ItemFieldDiff {
    /// Compute the field-level diff from `before` to `after`. Returns `None` if no editable
    /// fields changed.
    pub fn from_items(before: &Item, after: &Item) -> Option<Self> {
        let before_rems = reminders_to_new(before);
        let after_rems = reminders_to_new(after);
        let reminders = if reminder_triggers(&before_rems) != reminder_triggers(&after_rems) {
            Some((before_rems, after_rems))
        } else {
            None
        };

        let diff = Self {
            kind: (before.kind != after.kind).then_some((before.kind, after.kind)),
            title: (before.title != after.title)
                .then(|| (before.title.clone(), after.title.clone())),
            notes: (before.notes != after.notes)
                .then(|| (before.notes.clone(), after.notes.clone())),
            schedule: (before.schedule != after.schedule)
                .then(|| (before.schedule.clone(), after.schedule.clone())),
            reminders,
            priority: (before.priority != after.priority)
                .then_some((before.priority, after.priority)),
            tags: (before.tags != after.tags).then(|| (before.tags.clone(), after.tags.clone())),
        };
        if diff.is_empty() { None } else { Some(diff) }
    }

    pub fn is_empty(&self) -> bool {
        self.kind.is_none()
            && self.title.is_none()
            && self.notes.is_none()
            && self.schedule.is_none()
            && self.reminders.is_none()
            && self.priority.is_none()
            && self.tags.is_none()
    }

    pub fn undo_patch(&self) -> PatchItem {
        PatchItem {
            kind: self.kind.map(|(b, _)| b),
            title: self.title.as_ref().map(|(b, _)| b.clone()),
            notes: self.notes.as_ref().map(|(b, _)| b.clone()),
            status: None,
            schedule: self.schedule.as_ref().map(|(b, _)| b.clone()),
            reminders: self.reminders.as_ref().map(|(b, _)| b.clone()),
            priority: self.priority.map(|(b, _)| b),
            tags: self.tags.as_ref().map(|(b, _)| b.clone()),
        }
    }

    pub fn redo_patch(&self) -> PatchItem {
        PatchItem {
            kind: self.kind.map(|(_, a)| a),
            title: self.title.as_ref().map(|(_, a)| a.clone()),
            notes: self.notes.as_ref().map(|(_, a)| a.clone()),
            status: None,
            schedule: self.schedule.as_ref().map(|(_, a)| a.clone()),
            reminders: self.reminders.as_ref().map(|(_, a)| a.clone()),
            priority: self.priority.map(|(_, a)| a),
            tags: self.tags.as_ref().map(|(_, a)| a.clone()),
        }
    }

    pub fn patch_for(&self, direction: HistoryDirection) -> PatchItem {
        match direction {
            HistoryDirection::Undo => self.undo_patch(),
            HistoryDirection::Redo => self.redo_patch(),
        }
    }

    /// Detect whether `current` has diverged on any field touched by this diff (e.g., edited on
    /// another device after our local edit). Remote edits to *unrelated* fields do not conflict.
    pub fn conflicts_with(&self, current: &Item, direction: HistoryDirection) -> bool {
        if let Some((b, a)) = self.kind {
            let expected = match direction {
                HistoryDirection::Undo => a,
                HistoryDirection::Redo => b,
            };
            if current.kind != expected {
                return true;
            }
        }
        if let Some((b, a)) = &self.title {
            let expected = match direction {
                HistoryDirection::Undo => a,
                HistoryDirection::Redo => b,
            };
            if &current.title != expected {
                return true;
            }
        }
        if let Some((b, a)) = &self.notes {
            let expected = match direction {
                HistoryDirection::Undo => a,
                HistoryDirection::Redo => b,
            };
            if &current.notes != expected {
                return true;
            }
        }
        if let Some((b, a)) = &self.schedule {
            let expected = match direction {
                HistoryDirection::Undo => a,
                HistoryDirection::Redo => b,
            };
            if &current.schedule != expected {
                return true;
            }
        }
        if let Some((b, a)) = &self.reminders {
            let expected = match direction {
                HistoryDirection::Undo => reminder_triggers(a),
                HistoryDirection::Redo => reminder_triggers(b),
            };
            if item_reminder_triggers(current) != expected {
                return true;
            }
        }
        if let Some((b, a)) = self.priority {
            let expected = match direction {
                HistoryDirection::Undo => a,
                HistoryDirection::Redo => b,
            };
            if current.priority != expected {
                return true;
            }
        }
        if let Some((b, a)) = &self.tags {
            let expected = match direction {
                HistoryDirection::Undo => a,
                HistoryDirection::Redo => b,
            };
            if &current.tags != expected {
                return true;
            }
        }
        false
    }
}

/// Reversible user mutation tracked per library (shared across Web and Windows Main + Island).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HistoryEntry {
    Create {
        id: ItemId,
        title: String,
        version: u32,
    },
    Delete {
        id: ItemId,
        title: String,
        version: u32,
    },
    Restore {
        id: ItemId,
        title: String,
        version: u32,
    },
    SetCompleted {
        id: ItemId,
        title: String,
        before: bool,
        after: bool,
    },
    Edit {
        id: ItemId,
        title: String,
        diff: ItemFieldDiff,
    },
    Move {
        id: ItemId,
        title: String,
        before_target: Option<MoveTarget>,
        after_target: MoveTarget,
    },
}

impl HistoryEntry {
    pub fn from_create(created: &Item) -> Self {
        Self::Create {
            id: created.id,
            title: created.title.clone(),
            version: created.version,
        }
    }

    pub fn from_delete(deleted: &Item) -> Self {
        Self::Delete {
            id: deleted.id,
            title: deleted.title.clone(),
            version: deleted.version,
        }
    }

    pub fn from_restore(restored: &Item) -> Self {
        Self::Restore {
            id: restored.id,
            title: restored.title.clone(),
            version: restored.version,
        }
    }

    /// Record a completion state change; returns `None` when `before == after` (no-op).
    pub fn from_completion(
        id: ItemId,
        title: String,
        before: bool,
        after: bool,
    ) -> Option<Self> {
        if before == after {
            return None;
        }
        Some(Self::SetCompleted {
            id,
            title,
            before,
            after,
        })
    }

    /// Record an edit diff; returns `None` when no editable fields actually changed.
    pub fn from_edit(before: &Item, after: &Item) -> Option<Self> {
        let diff = ItemFieldDiff::from_items(before, after)?;
        Some(Self::Edit {
            id: after.id,
            title: after.title.clone(),
            diff,
        })
    }

    /// Record a manual reorder along with the inverse anchor needed to restore the item's
    /// previous slot on undo.
    pub fn from_move(
        id: ItemId,
        title: String,
        ordered_ids_before: &[ItemId],
        after_target: MoveTarget,
    ) -> Self {
        let before_target = compute_before_move_target(ordered_ids_before, id);
        Self::Move {
            id,
            title,
            before_target,
            after_target,
        }
    }

    pub fn item_id(&self) -> ItemId {
        match self {
            Self::Create { id, .. }
            | Self::Delete { id, .. }
            | Self::Restore { id, .. }
            | Self::SetCompleted { id, .. }
            | Self::Edit { id, .. }
            | Self::Move { id, .. } => *id,
        }
    }

    pub fn summary(&self) -> String {
        match self {
            Self::Create { title, .. } => format!("新增「{title}」"),
            Self::Delete { title, .. } => format!("删除「{title}」"),
            Self::Restore { title, .. } => format!("还原「{title}」"),
            Self::SetCompleted { title, after, .. } => {
                if *after {
                    format!("完成「{title}」")
                } else {
                    format!("重开「{title}」")
                }
            }
            Self::Edit { title, .. } => format!("修改「{title}」"),
            Self::Move { title, .. } => format!("移动「{title}」"),
        }
    }

    /// Generate the exact [`ItemAction`] required to undo or redo this entry, checking for
    /// same-field remote conflicts before overwriting edits.
    pub fn plan_action(
        &self,
        direction: HistoryDirection,
        current: Option<&Item>,
    ) -> Result<ItemAction, HistoryStepError> {
        let current_version = current.map(|i| i.version);
        match (self, direction) {
            (Self::Create { id, .. }, HistoryDirection::Undo) => Ok(ItemAction::Delete {
                id: *id,
                base_version: current_version,
            }),
            (Self::Create { id, .. }, HistoryDirection::Redo) => Ok(ItemAction::Restore { id: *id }),

            (Self::Delete { id, .. }, HistoryDirection::Undo) => Ok(ItemAction::Restore { id: *id }),
            (Self::Delete { id, .. }, HistoryDirection::Redo) => Ok(ItemAction::Delete {
                id: *id,
                base_version: current_version,
            }),

            (Self::Restore { id, .. }, HistoryDirection::Undo) => Ok(ItemAction::Delete {
                id: *id,
                base_version: current_version,
            }),
            (Self::Restore { id, .. }, HistoryDirection::Redo) => Ok(ItemAction::Restore { id: *id }),

            (
                Self::SetCompleted {
                    id, before, after, ..
                },
                direction,
            ) => Ok(ItemAction::SetCompleted {
                id: *id,
                completed: match direction {
                    HistoryDirection::Undo => *before,
                    HistoryDirection::Redo => *after,
                },
            }),

            (Self::Edit { id, diff, .. }, direction) => {
                if let Some(cur) = current
                    && diff.conflicts_with(cur, direction)
                {
                    return Err(HistoryStepError::Conflict { item_id: *id });
                }
                Ok(ItemAction::Edit {
                    id: *id,
                    patch: diff.patch_for(direction),
                    base_version: current_version,
                })
            }

            (
                Self::Move {
                    id,
                    before_target,
                    after_target,
                    ..
                },
                direction,
            ) => match direction {
                HistoryDirection::Undo => match before_target {
                    Some(target) => Ok(ItemAction::Move {
                        id: *id,
                        target: target.clone(),
                    }),
                    None => Err(HistoryStepError::MoveAnchorUnavailable),
                },
                HistoryDirection::Redo => Ok(ItemAction::Move {
                    id: *id,
                    target: after_target.clone(),
                }),
            },
        }
    }
}

/// Pure, peek-before-pop, concurrency-guarded Undo / Redo stack shared by Web and Windows.
///
/// - `begin_undo` / `begin_redo` marks the stack as in-flight and peeks the top entry without
///   moving stacks, so async I/O runs without holding any synchronous mutex.
/// - `finish_undo(true)` / `finish_redo(true)` commits the stack transition; `finish_*(false)`
///   releases the in-flight guard and leaves the entry intact for immediate retry.
/// - Only new committed mutations (`record`) clear the redo stack.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryStack {
    undo: Vec<HistoryEntry>,
    redo: Vec<HistoryEntry>,
    max_entries: usize,
    in_flight: Option<HistoryDirection>,
}

impl Default for HistoryStack {
    fn default() -> Self {
        Self::new()
    }
}

impl HistoryStack {
    pub fn new() -> Self {
        Self::with_capacity(MAX_HISTORY_ENTRIES)
    }

    pub fn with_capacity(max_entries: usize) -> Self {
        Self {
            undo: Vec::new(),
            redo: Vec::new(),
            max_entries: max_entries.max(1),
            in_flight: None,
        }
    }

    /// Record a newly committed user mutation and clear the redo branch.
    pub fn record(&mut self, entry: HistoryEntry) {
        if self.undo.len() >= self.max_entries {
            self.undo.remove(0);
        }
        self.undo.push(entry);
        self.redo.clear();
    }

    /// Peek the top undoable entry and mark undo as in-flight (fails with `Busy` if another
    /// undo/redo is already running across windows or rapid double clicks).
    pub fn begin_undo(&mut self) -> Result<Option<HistoryEntry>, HistoryStepError> {
        if self.in_flight.is_some() {
            return Err(HistoryStepError::Busy);
        }
        let Some(entry) = self.undo.last().cloned() else {
            return Ok(None);
        };
        self.in_flight = Some(HistoryDirection::Undo);
        Ok(Some(entry))
    }

    /// Complete an in-flight undo. Only moves the entry onto `redo` if `succeeded == true`.
    pub fn finish_undo(&mut self, succeeded: bool) {
        if self.in_flight != Some(HistoryDirection::Undo) {
            return;
        }
        self.in_flight = None;
        if succeeded && let Some(entry) = self.undo.pop() {
            if self.redo.len() >= self.max_entries {
                self.redo.remove(0);
            }
            self.redo.push(entry);
        }
    }

    /// Peek the top redoable entry and mark redo as in-flight.
    pub fn begin_redo(&mut self) -> Result<Option<HistoryEntry>, HistoryStepError> {
        if self.in_flight.is_some() {
            return Err(HistoryStepError::Busy);
        }
        let Some(entry) = self.redo.last().cloned() else {
            return Ok(None);
        };
        self.in_flight = Some(HistoryDirection::Redo);
        Ok(Some(entry))
    }

    /// Complete an in-flight redo. Only moves the entry back onto `undo` if `succeeded == true`.
    pub fn finish_redo(&mut self, succeeded: bool) {
        if self.in_flight != Some(HistoryDirection::Redo) {
            return;
        }
        self.in_flight = None;
        if succeeded && let Some(entry) = self.redo.pop() {
            if self.undo.len() >= self.max_entries {
                self.undo.remove(0);
            }
            self.undo.push(entry);
        }
    }

    pub fn is_busy(&self) -> bool {
        self.in_flight.is_some()
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty() && self.in_flight.is_none()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty() && self.in_flight.is_none()
    }

    pub fn undo_len(&self) -> usize {
        self.undo.len()
    }

    pub fn redo_len(&self) -> usize {
        self.redo.len()
    }

    pub fn clear(&mut self) {
        self.undo.clear();
        self.redo.clear();
        self.in_flight = None;
    }
}

/// Compute the anchor `MoveTarget` that restores `moved_id` back to its original position inside
/// `ordered_ids` before a reorder is applied.
pub fn compute_before_move_target(ordered_ids: &[ItemId], moved_id: ItemId) -> Option<MoveTarget> {
    let pos = ordered_ids.iter().position(|&id| id == moved_id)?;
    if pos + 1 < ordered_ids.len() {
        Some(MoveTarget::BeforeId(ordered_ids[pos + 1]))
    } else if pos > 0 {
        Some(MoveTarget::AfterId(ordered_ids[pos - 1]))
    } else {
        None
    }
}
