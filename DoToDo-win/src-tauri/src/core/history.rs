use dotodo_protocol::{Item, ItemId};

pub const MAX_HISTORY_ENTRIES: usize = 50;

/// Reversible user mutation recorded so both the Dynamic Island (`Ctrl+Z` / `Ctrl+Y`)
/// and the Main window share one undo/redo stack.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HistoryEntry {
    Create {
        created: Item,
    },
    Update {
        before: Item,
        after: Item,
    },
    Complete {
        id: ItemId,
        title: String,
    },
    Reopen {
        id: ItemId,
        title: String,
    },
    Delete {
        deleted: Item,
    },
    Restore {
        restored: Item,
    },
}

impl HistoryEntry {
    pub fn summary(&self) -> String {
        match self {
            Self::Create { created } => format!("新增「{}」", created.title),
            Self::Update { after, .. } => format!("修改「{}」", after.title),
            Self::Complete { title, .. } => format!("完成「{}」", title),
            Self::Reopen { title, .. } => format!("恢复「{}」", title),
            Self::Delete { deleted } => format!("删除「{}」", deleted.title),
            Self::Restore { restored } => format!("还原「{}」", restored.title),
        }
    }
}

#[derive(Debug, Default, Clone)]
pub struct HistoryStack {
    undo: Vec<HistoryEntry>,
    redo: Vec<HistoryEntry>,
    max_entries: usize,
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
        }
    }

    /// Record a new committed mutation; clears the redo stack.
    pub fn push(&mut self, entry: HistoryEntry) {
        if self.undo.len() >= self.max_entries {
            self.undo.remove(0);
        }
        self.undo.push(entry);
        self.redo.clear();
    }

    /// Pop the latest undoable entry and move it onto the redo stack.
    pub fn pop_undo(&mut self) -> Option<HistoryEntry> {
        let entry = self.undo.pop()?;
        self.redo.push(entry.clone());
        Some(entry)
    }

    /// Pop the latest redoable entry and move it back onto the undo stack.
    pub fn pop_redo(&mut self) -> Option<HistoryEntry> {
        let entry = self.redo.pop()?;
        self.undo.push(entry.clone());
        Some(entry)
    }

    /// Roll back a `pop_undo` if the remote API call fails.
    pub fn rollback_undo(&mut self) {
        if let Some(entry) = self.redo.pop() {
            self.undo.push(entry);
        }
    }

    /// Roll back a `pop_redo` if the remote API call fails.
    pub fn rollback_redo(&mut self) {
        if let Some(entry) = self.undo.pop() {
            self.redo.push(entry);
        }
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn clear(&mut self) {
        self.undo.clear();
        self.redo.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn undo_redo_cycle_and_new_push_clears_redo() {
        let mut h = HistoryStack::new();
        assert!(!h.can_undo());
        assert!(!h.can_redo());

        let e1 = HistoryEntry::Complete {
            id: ItemId::new(),
            title: "交周报".into(),
        };
        let e2 = HistoryEntry::Reopen {
            id: ItemId::new(),
            title: "取快递".into(),
        };
        h.push(e1.clone());
        h.push(e2.clone());
        assert!(h.can_undo());
        assert!(!h.can_redo());

        assert_eq!(h.pop_undo(), Some(e2.clone()));
        assert!(h.can_redo());
        assert_eq!(h.pop_redo(), Some(e2.clone()));
        assert!(!h.can_redo());

        // Undoing then pushing a new mutation must clear redo.
        assert_eq!(h.pop_undo(), Some(e2));
        assert!(h.can_redo());
        h.push(HistoryEntry::Complete {
            id: ItemId::new(),
            title: "买牛奶".into(),
        });
        assert!(!h.can_redo());
        assert_eq!(h.undo.len(), 2);
        assert_eq!(h.undo[0], e1);
    }

    #[test]
    fn enforces_max_capacity_and_supports_rollback_on_network_error() {
        let mut h = HistoryStack::with_capacity(2);
        for i in 0..4 {
            h.push(HistoryEntry::Complete {
                id: ItemId::new(),
                title: format!("T{i}"),
            });
        }
        assert_eq!(h.undo.len(), 2);
        let popped = h.pop_undo().unwrap();
        assert_eq!(popped.summary(), "完成「T3」");
        h.rollback_undo();
        assert!(!h.can_redo());
        assert_eq!(h.pop_undo().unwrap().summary(), "完成「T3」");
    }
}
