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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Enter,
    Escape,
    Space,
    Tab,
    Delete,
    ArrowUp,
    ArrowDown,
    Home,
    End,
    Char(char),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyChord {
    pub key: Key,
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub meta: bool,
}

impl KeyChord {
    pub const fn plain(key: Key) -> Self {
        Self {
            key,
            ctrl: false,
            shift: false,
            alt: false,
            meta: false,
        }
    }

    pub const fn ctrl(key: Key) -> Self {
        Self {
            key,
            ctrl: true,
            shift: false,
            alt: false,
            meta: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MoveDir {
    Up,
    Down,
    First,
    Last,
}

/// High-level user intent produced by the pure keymap resolver.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IslandIntent {
    SubmitInput,
    EnterList,
    BackToInput,
    MoveSelection(MoveDir),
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

/// Resolve a keyboard event inside the expanded Dynamic Island into an intent.
///
/// Rules:
/// - While IME `is_composing` is true, returns `None` so Chinese/CJK IME handles Enter/Esc/Space.
/// - In `List` focus (item cursor selected), `Ctrl+Z` triggers `Undo` and `Ctrl+Y` / `Ctrl+Shift+Z`
///   triggers `Redo`.
/// - In `Input` focus, `Ctrl+Z` / `Ctrl+Y` stays native text undo/redo when `has_draft` is true,
///   and falls back to todo `Undo` / `Redo` when the input is empty.
pub fn resolve_island_key(
    zone: FocusZone,
    chord: KeyChord,
    has_draft: bool,
    list_len: usize,
    selected_idx: Option<usize>,
    is_composing: bool,
) -> Option<IslandIntent> {
    if is_composing {
        return None;
    }

    match zone {
        FocusZone::InlineEdit => match chord.key {
            Key::Enter if !chord.ctrl && !chord.alt && !chord.meta => {
                Some(IslandIntent::CommitInlineEdit)
            }
            Key::Escape => Some(IslandIntent::CancelInlineEdit),
            _ => None,
        },
        FocusZone::Input => {
            if chord.key == Key::Escape {
                return Some(IslandIntent::Collapse);
            }
            if is_undo(&chord) && !has_draft {
                return Some(IslandIntent::Undo);
            }
            if is_redo(&chord) && !has_draft {
                return Some(IslandIntent::Redo);
            }
            if chord.ctrl || chord.alt || chord.meta {
                return None;
            }
            match chord.key {
                Key::Enter => Some(IslandIntent::SubmitInput),
                Key::ArrowDown if list_len > 0 => Some(IslandIntent::EnterList),
                Key::Tab if !chord.shift && list_len > 0 => Some(IslandIntent::EnterList),
                _ => None,
            }
        }
        FocusZone::List => {
            if chord.key == Key::Escape {
                return Some(IslandIntent::Collapse);
            }
            if is_undo(&chord) {
                return Some(IslandIntent::Undo);
            }
            if is_redo(&chord) {
                return Some(IslandIntent::Redo);
            }
            if chord.ctrl || chord.alt || chord.meta {
                return None;
            }
            match chord.key {
                Key::ArrowDown => Some(IslandIntent::MoveSelection(MoveDir::Down)),
                Key::ArrowUp => {
                    if selected_idx.unwrap_or(0) == 0 {
                        Some(IslandIntent::BackToInput)
                    } else {
                        Some(IslandIntent::MoveSelection(MoveDir::Up))
                    }
                }
                Key::Home => Some(IslandIntent::MoveSelection(MoveDir::First)),
                Key::End => Some(IslandIntent::MoveSelection(MoveDir::Last)),
                Key::Space => Some(IslandIntent::ToggleComplete),
                Key::Enter => Some(IslandIntent::StartInlineEdit),
                Key::Delete => Some(IslandIntent::DeleteSelected),
                Key::Tab if chord.shift => Some(IslandIntent::BackToInput),
                Key::Char(ch) if !ch.is_control() => Some(IslandIntent::TypeToInput(ch)),
                _ => None,
            }
        }
    }
}

fn is_undo(chord: &KeyChord) -> bool {
    chord.ctrl
        && !chord.shift
        && !chord.alt
        && !chord.meta
        && matches!(chord.key, Key::Char('z') | Key::Char('Z'))
}

fn is_redo(chord: &KeyChord) -> bool {
    if !chord.ctrl || chord.alt || chord.meta {
        return false;
    }
    match chord.key {
        Key::Char('y') | Key::Char('Y') if !chord.shift => true,
        Key::Char('z') | Key::Char('Z') if chord.shift => true,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ime_composing_passes_all_keys_through() {
        for key in [Key::Enter, Key::Escape, Key::Space] {
            assert_eq!(
                resolve_island_key(
                    FocusZone::Input,
                    KeyChord::plain(key),
                    true,
                    3,
                    None,
                    true,
                ),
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
