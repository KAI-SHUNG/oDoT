//! Dynamic Island keyboard adapter delegating to shared `ui::shortcuts`.

use client_core::HistoryAction;
pub use ui::{Key, KeyChord, MoveDir};
use ui::{
    FocusZone as SharedFocusZone, LocalShortcutAction, ShortcutCapabilities, ShortcutContext,
    ShortcutOutcome, resolve_shortcut,
};

/// Active keyboard focus zone inside the expanded Dynamic Island.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FocusZone {
    /// Top quick-add input box (default focus immediately after `Win+/`).
    Input,
    /// An item row in the Today/Tomorrow list is highlighted/selected.
    List,
    /// Inline title editing input on a selected list item.
    InlineEdit,
}

/// High-level user intent produced by the Dynamic Island keymap resolver.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IslandIntent {
    SubmitInput,
    EnterList,
    BackToInput,
    MoveSelection(MoveDir),
    ReorderSelected(MoveDir),
    ToggleComplete,
    StartInlineEdit,
    CommitInlineEdit,
    CancelInlineEdit,
    DeleteSelected,
    Undo,
    Redo,
    TypeToInput(char),
    Collapse,
}

/// Resolve a keyboard event inside the expanded Dynamic Island by delegating to `ui::shortcuts`.
pub fn resolve_island_key(
    zone: FocusZone,
    chord: KeyChord,
    has_draft: bool,
    list_len: usize,
    selected_idx: Option<usize>,
    is_composing: bool,
) -> Option<IslandIntent> {
    let shared_zone = match zone {
        FocusZone::Input => SharedFocusZone::QuickAddInput,
        FocusZone::List => SharedFocusZone::List,
        FocusZone::InlineEdit => SharedFocusZone::InlineEdit,
    };
    let outcome = resolve_shortcut(
        ShortcutContext {
            zone: shared_zone,
            has_draft,
            list_len,
            selected_idx,
            is_composing,
            is_subpage: false,
            capabilities: ShortcutCapabilities {
                can_collapse: true,
                can_type_to_input: true,
                can_inline_edit: true,
                can_open_new: false,
                can_undo_redo: true,
                can_reorder: true,
            },
        },
        chord,
    );

    match outcome {
        ShortcutOutcome::Unhandled | ShortcutOutcome::Navigation(_) => None,
        ShortcutOutcome::History(HistoryAction::Undo) => Some(IslandIntent::Undo),
        ShortcutOutcome::History(HistoryAction::Redo) => Some(IslandIntent::Redo),
        ShortcutOutcome::ItemToggleComplete => Some(IslandIntent::ToggleComplete),
        ShortcutOutcome::ItemDelete => Some(IslandIntent::DeleteSelected),
        ShortcutOutcome::Local(local) => match local {
            LocalShortcutAction::SubmitInput => Some(IslandIntent::SubmitInput),
            LocalShortcutAction::EnterList => Some(IslandIntent::EnterList),
            LocalShortcutAction::BackToInput => Some(IslandIntent::BackToInput),
            LocalShortcutAction::MoveSelection(dir) => Some(IslandIntent::MoveSelection(dir)),
            LocalShortcutAction::ReorderItem(dir) => Some(IslandIntent::ReorderSelected(dir)),
            LocalShortcutAction::StartInlineEdit => Some(IslandIntent::StartInlineEdit),
            LocalShortcutAction::CommitInlineEdit => Some(IslandIntent::CommitInlineEdit),
            LocalShortcutAction::CancelInlineEdit => Some(IslandIntent::CancelInlineEdit),
            LocalShortcutAction::TypeToInput(ch) => Some(IslandIntent::TypeToInput(ch)),
            LocalShortcutAction::Collapse => Some(IslandIntent::Collapse),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ime_composing_passes_all_keys_through() {
        for key in [Key::Enter, Key::Escape, Key::Space] {
            assert_eq!(
                resolve_island_key(FocusZone::Input, KeyChord::plain(key), true, 3, None, true),
                None
            );
        }
    }

    #[test]
    fn list_selection_supports_ctrl_z_and_ctrl_y_and_ctrl_shift_z() {
        assert_eq!(
            resolve_island_key(
                FocusZone::List,
                KeyChord::ctrl(Key::Char('z')),
                false,
                3,
                Some(1),
                false,
            ),
            Some(IslandIntent::Undo)
        );
        assert_eq!(
            resolve_island_key(
                FocusZone::List,
                KeyChord::ctrl(Key::Char('y')),
                false,
                3,
                Some(1),
                false,
            ),
            Some(IslandIntent::Redo)
        );
        assert_eq!(
            resolve_island_key(
                FocusZone::List,
                KeyChord {
                    key: Key::Char('Z'),
                    ctrl: true,
                    shift: true,
                    alt: false,
                    meta: false,
                    repeat: false,
                },
                false,
                3,
                Some(1),
                false,
            ),
            Some(IslandIntent::Redo)
        );
    }

    #[test]
    fn input_preserves_native_text_undo_when_draft_present_but_undoes_todo_when_empty() {
        assert_eq!(
            resolve_island_key(
                FocusZone::Input,
                KeyChord::ctrl(Key::Char('z')),
                true,
                3,
                None,
                false,
            ),
            None
        );
        assert_eq!(
            resolve_island_key(
                FocusZone::Input,
                KeyChord::ctrl(Key::Char('z')),
                false,
                3,
                None,
                false,
            ),
            Some(IslandIntent::Undo)
        );
        assert_eq!(
            resolve_island_key(
                FocusZone::Input,
                KeyChord::ctrl(Key::Char('y')),
                false,
                3,
                None,
                false,
            ),
            Some(IslandIntent::Redo)
        );
    }

    #[test]
    fn navigation_complete_delete_edit_and_type_to_add() {
        assert_eq!(
            resolve_island_key(FocusZone::Input, KeyChord::plain(Key::ArrowDown), false, 2, None, false),
            Some(IslandIntent::EnterList)
        );
        assert_eq!(
            resolve_island_key(FocusZone::List, KeyChord::plain(Key::ArrowUp), false, 2, Some(0), false),
            Some(IslandIntent::BackToInput)
        );
        assert_eq!(
            resolve_island_key(FocusZone::List, KeyChord::plain(Key::ArrowUp), false, 2, Some(1), false),
            Some(IslandIntent::MoveSelection(MoveDir::Up))
        );
        assert_eq!(
            resolve_island_key(FocusZone::List, KeyChord::plain(Key::Space), false, 2, Some(0), false),
            Some(IslandIntent::ToggleComplete)
        );
        assert_eq!(
            resolve_island_key(FocusZone::List, KeyChord::plain(Key::Delete), false, 2, Some(0), false),
            Some(IslandIntent::DeleteSelected)
        );
        assert_eq!(
            resolve_island_key(
                FocusZone::List,
                KeyChord::plain(Key::Delete).with_repeat(true),
                false,
                2,
                Some(0),
                false,
            ),
            None
        );
        assert_eq!(
            resolve_island_key(FocusZone::List, KeyChord::plain(Key::Char('买')), false, 2, Some(0), false),
            Some(IslandIntent::TypeToInput('买'))
        );
        assert_eq!(
            resolve_island_key(FocusZone::InlineEdit, KeyChord::plain(Key::Escape), false, 2, Some(0), false),
            Some(IslandIntent::CancelInlineEdit)
        );
        assert_eq!(
            resolve_island_key(FocusZone::InlineEdit, KeyChord::plain(Key::Enter), false, 2, Some(0), false),
            Some(IslandIntent::CommitInlineEdit)
        );
    }
}
