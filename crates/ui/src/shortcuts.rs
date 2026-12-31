use client_core::{HistoryAction, NavigationAction};
use leptos::wasm_bindgen::JsCast;
use leptos::web_sys;

/// Normalized key identifier decoupled from DOM `KeyboardEvent`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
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

/// Pure DOM `KeyboardEvent.key` name mapping shared across Web and Desktop frontends.
pub fn parse_dom_key(raw: &str) -> Option<Key> {
    match raw {
        "Enter" => Some(Key::Enter),
        "Escape" => Some(Key::Escape),
        " " | "Spacebar" => Some(Key::Space),
        "Tab" => Some(Key::Tab),
        "Delete" => Some(Key::Delete),
        "ArrowUp" => Some(Key::ArrowUp),
        "ArrowDown" => Some(Key::ArrowDown),
        "Home" => Some(Key::Home),
        "End" => Some(Key::End),
        s => {
            let mut chars = s.chars();
            let ch = chars.next()?;
            if chars.next().is_some() {
                return None;
            }
            Some(Key::Char(ch))
        }
    }
}

/// Convert a browser/WebView `KeyboardEvent` into a pure [`KeyChord`].
pub fn keyboard_event_to_chord(ev: &web_sys::KeyboardEvent) -> Option<KeyChord> {
    let key = parse_dom_key(&ev.key())?;
    Some(KeyChord {
        key,
        ctrl: ev.ctrl_key(),
        shift: ev.shift_key(),
        alt: ev.alt_key(),
        meta: ev.meta_key(),
        repeat: ev.repeat(),
    })
}

/// True when the event target is a text editing element (`INPUT`, `TEXTAREA`, `SELECT`, or
/// `contenteditable`) so global shortcuts do not hijack native Ctrl+Z / arrow keys.
pub fn is_text_input_target(ev: &web_sys::KeyboardEvent) -> bool {
    let Some(target) = ev.target() else {
        return false;
    };
    let Ok(el) = target.dyn_into::<web_sys::Element>() else {
        return false;
    };
    let tag = el.tag_name();
    if tag.eq_ignore_ascii_case("INPUT")
        || tag.eq_ignore_ascii_case("TEXTAREA")
        || tag.eq_ignore_ascii_case("SELECT")
    {
        return true;
    }
    el.get_attribute("contenteditable")
        .is_some_and(|v| v.is_empty() || v.eq_ignore_ascii_case("true"))
}

/// Platform-independent keyboard chord including key-repeat flag.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct KeyChord {
    pub key: Key,
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub meta: bool,
    pub repeat: bool,
}

impl KeyChord {
    pub const fn plain(key: Key) -> Self {
        Self {
            key,
            ctrl: false,
            shift: false,
            alt: false,
            meta: false,
            repeat: false,
        }
    }

    pub const fn ctrl(key: Key) -> Self {
        Self {
            key,
            ctrl: true,
            shift: false,
            alt: false,
            meta: false,
            repeat: false,
        }
    }

    pub const fn meta(key: Key) -> Self {
        Self {
            key,
            ctrl: false,
            shift: false,
            alt: false,
            meta: true,
            repeat: false,
        }
    }

    pub const fn with_repeat(mut self, repeat: bool) -> Self {
        self.repeat = repeat;
        self
    }

    /// True when the platform primary command modifier (`Ctrl` or `Cmd/Meta`) is pressed without `Alt`.
    pub const fn has_primary_mod(&self) -> bool {
        (self.ctrl || self.meta) && !self.alt
    }
}

/// Logical focus area determining whether native text editing takes precedence over app shortcuts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FocusZone {
    /// Standard form input, textarea, or select: preserves native text undo/redo and cursor movement.
    TextInput,
    /// Quick-add input (e.g., Dynamic Island): preserves native text undo when `has_draft` is true,
    /// and delegates Ctrl/Cmd+Z to item history when empty.
    QuickAddInput,
    /// List view with keyboard item selection.
    List,
    /// Inline title editing input on a selected item row.
    InlineEdit,
    /// General page surface (no focused text editor).
    Page,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MoveDir {
    Up,
    Down,
    First,
    Last,
}

/// Host capabilities advertised to the shared shortcut resolver so each surface only binds
/// actions that actually exist on that host.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ShortcutCapabilities {
    pub can_collapse: bool,
    pub can_type_to_input: bool,
    pub can_inline_edit: bool,
    pub can_open_new: bool,
    pub can_undo_redo: bool,
    pub can_reorder: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShortcutContext {
    pub zone: FocusZone,
    pub has_draft: bool,
    pub list_len: usize,
    pub selected_idx: Option<usize>,
    pub is_composing: bool,
    pub is_subpage: bool,
    pub capabilities: ShortcutCapabilities,
}

/// Local UI-only interactions handled directly by the host view (never recorded in item history).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocalShortcutAction {
    SubmitInput,
    EnterList,
    BackToInput,
    MoveSelection(MoveDir),
    ReorderItem(MoveDir),
    StartInlineEdit,
    CommitInlineEdit,
    CancelInlineEdit,
    TypeToInput(char),
    Collapse,
}

/// Resolved keyboard shortcut outcome.
///
/// Hosts MUST call `prevent_default()` ONLY when the outcome is not [`ShortcutOutcome::Unhandled`],
/// preventing double-handling or breaking native browser/IME behavior.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShortcutOutcome {
    Unhandled,
    Local(LocalShortcutAction),
    History(HistoryAction),
    Navigation(NavigationAction),
    ItemToggleComplete,
    ItemDelete,
}

/// Pure, cross-platform keyboard shortcut resolver shared by Web, Windows Main, and Dynamic Island.
///
/// Priority order:
/// 1. Pass through unconditionally while IME `is_composing` is true.
/// 2. Inline editing (`Enter` commit / `Esc` cancel).
/// 3. Native text inputs (preserve text undo/redo & cursor keys; allow `Esc` back on subpages).
/// 4. Quick-add input (empty-draft undo/redo, `Enter` submit, `ArrowDown`/`Tab` into list).
/// 5. List & page shortcuts (guarded against `repeat` on destructive/history actions).
pub fn resolve_shortcut(ctx: ShortcutContext, chord: KeyChord) -> ShortcutOutcome {
    if ctx.is_composing {
        return ShortcutOutcome::Unhandled;
    }

    match ctx.zone {
        FocusZone::InlineEdit => match chord.key {
            Key::Enter if !chord.ctrl && !chord.alt && !chord.meta => {
                ShortcutOutcome::Local(LocalShortcutAction::CommitInlineEdit)
            }
            Key::Escape => ShortcutOutcome::Local(LocalShortcutAction::CancelInlineEdit),
            _ => ShortcutOutcome::Unhandled,
        },
        FocusZone::TextInput => {
            if chord.key == Key::Escape && ctx.is_subpage {
                return ShortcutOutcome::Navigation(NavigationAction::Back);
            }
            ShortcutOutcome::Unhandled
        }
        FocusZone::QuickAddInput => {
            if chord.key == Key::Escape {
                return if ctx.capabilities.can_collapse {
                    ShortcutOutcome::Local(LocalShortcutAction::Collapse)
                } else if ctx.is_subpage {
                    ShortcutOutcome::Navigation(NavigationAction::Back)
                } else {
                    ShortcutOutcome::Unhandled
                };
            }
            if !chord.repeat && !ctx.has_draft {
                if is_undo(&chord) {
                    return ShortcutOutcome::History(HistoryAction::Undo);
                }
                if is_redo(&chord) {
                    return ShortcutOutcome::History(HistoryAction::Redo);
                }
            }
            if chord.ctrl || chord.alt || chord.meta {
                return ShortcutOutcome::Unhandled;
            }
            match chord.key {
                Key::Enter => ShortcutOutcome::Local(LocalShortcutAction::SubmitInput),
                Key::ArrowDown if ctx.list_len > 0 => {
                    ShortcutOutcome::Local(LocalShortcutAction::EnterList)
                }
                Key::Tab if !chord.shift && ctx.list_len > 0 => {
                    ShortcutOutcome::Local(LocalShortcutAction::EnterList)
                }
                _ => ShortcutOutcome::Unhandled,
            }
        }
        FocusZone::List | FocusZone::Page => {
            if chord.key == Key::Escape {
                return if ctx.is_subpage {
                    ShortcutOutcome::Navigation(NavigationAction::Back)
                } else if ctx.capabilities.can_collapse {
                    ShortcutOutcome::Local(LocalShortcutAction::Collapse)
                } else {
                    ShortcutOutcome::Unhandled
                };
            }
            if !chord.repeat && (ctx.capabilities.can_undo_redo || !ctx.is_subpage) {
                if is_undo(&chord) {
                    return ShortcutOutcome::History(HistoryAction::Undo);
                }
                if is_redo(&chord) {
                    return ShortcutOutcome::History(HistoryAction::Redo);
                }
            }
            if ctx.zone == FocusZone::List
                && ctx.capabilities.can_reorder
                && ctx.selected_idx.is_some()
                && chord.alt
                && !chord.ctrl
                && !chord.meta
                && !chord.repeat
            {
                return match chord.key {
                    Key::ArrowUp if chord.shift => {
                        ShortcutOutcome::Local(LocalShortcutAction::ReorderItem(MoveDir::First))
                    }
                    Key::ArrowDown if chord.shift => {
                        ShortcutOutcome::Local(LocalShortcutAction::ReorderItem(MoveDir::Last))
                    }
                    Key::ArrowUp => {
                        ShortcutOutcome::Local(LocalShortcutAction::ReorderItem(MoveDir::Up))
                    }
                    Key::ArrowDown => {
                        ShortcutOutcome::Local(LocalShortcutAction::ReorderItem(MoveDir::Down))
                    }
                    Key::Home => {
                        ShortcutOutcome::Local(LocalShortcutAction::ReorderItem(MoveDir::First))
                    }
                    Key::End => {
                        ShortcutOutcome::Local(LocalShortcutAction::ReorderItem(MoveDir::Last))
                    }
                    _ => ShortcutOutcome::Unhandled,
                };
            }
            if chord.ctrl || chord.alt || chord.meta {
                return ShortcutOutcome::Unhandled;
            }

            if ctx.zone == FocusZone::Page {
                return match chord.key {
                    Key::Char('n' | 'N')
                        if !chord.repeat && !ctx.is_subpage && ctx.capabilities.can_open_new =>
                    {
                        ShortcutOutcome::Navigation(NavigationAction::NewItem)
                    }
                    _ => ShortcutOutcome::Unhandled,
                };
            }

            match chord.key {
                Key::ArrowDown => {
                    ShortcutOutcome::Local(LocalShortcutAction::MoveSelection(MoveDir::Down))
                }
                Key::ArrowUp => {
                    if ctx.capabilities.can_type_to_input && ctx.selected_idx.unwrap_or(0) == 0 {
                        ShortcutOutcome::Local(LocalShortcutAction::BackToInput)
                    } else {
                        ShortcutOutcome::Local(LocalShortcutAction::MoveSelection(MoveDir::Up))
                    }
                }
                Key::Home => {
                    ShortcutOutcome::Local(LocalShortcutAction::MoveSelection(MoveDir::First))
                }
                Key::End => {
                    ShortcutOutcome::Local(LocalShortcutAction::MoveSelection(MoveDir::Last))
                }
                Key::Space if ctx.selected_idx.is_some() && !chord.repeat => {
                    ShortcutOutcome::ItemToggleComplete
                }
                Key::Enter if ctx.selected_idx.is_some() && ctx.capabilities.can_inline_edit => {
                    ShortcutOutcome::Local(LocalShortcutAction::StartInlineEdit)
                }
                Key::Delete if ctx.selected_idx.is_some() && !chord.repeat => {
                    ShortcutOutcome::ItemDelete
                }
                Key::Tab if chord.shift && ctx.capabilities.can_type_to_input => {
                    ShortcutOutcome::Local(LocalShortcutAction::BackToInput)
                }
                Key::Char(ch) if !ch.is_control() => {
                    if ctx.capabilities.can_type_to_input {
                        ShortcutOutcome::Local(LocalShortcutAction::TypeToInput(ch))
                    } else {
                        match ch {
                            'j' | 'J' => ShortcutOutcome::Local(
                                LocalShortcutAction::MoveSelection(MoveDir::Down),
                            ),
                            'k' | 'K' => ShortcutOutcome::Local(
                                LocalShortcutAction::MoveSelection(MoveDir::Up),
                            ),
                            'x' | 'X' if ctx.selected_idx.is_some() && !chord.repeat => {
                                ShortcutOutcome::ItemToggleComplete
                            }
                            'n' | 'N' if !chord.repeat && ctx.capabilities.can_open_new => {
                                ShortcutOutcome::Navigation(NavigationAction::NewItem)
                            }
                            _ => ShortcutOutcome::Unhandled,
                        }
                    }
                }
                _ => ShortcutOutcome::Unhandled,
            }
        }
    }
}

fn is_undo(chord: &KeyChord) -> bool {
    chord.has_primary_mod()
        && !chord.shift
        && matches!(chord.key, Key::Char('z') | Key::Char('Z'))
}

fn is_redo(chord: &KeyChord) -> bool {
    if !chord.has_primary_mod() {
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

    fn page_ctx(zone: FocusZone, is_subpage: bool) -> ShortcutContext {
        ShortcutContext {
            zone,
            has_draft: false,
            list_len: 3,
            selected_idx: None,
            is_composing: false,
            is_subpage,
            capabilities: ShortcutCapabilities {
                can_collapse: false,
                can_type_to_input: false,
                can_inline_edit: false,
                can_open_new: true,
                can_undo_redo: true,
                can_reorder: false,
            },
        }
    }

    #[test]
    fn text_input_preserves_native_ctrl_z_and_cmd_z_while_page_undoes() {
        // Inside TextInput: Ctrl+Z and Cmd+Z stay native text undo (Unhandled)
        assert_eq!(
            resolve_shortcut(page_ctx(FocusZone::TextInput, false), KeyChord::ctrl(Key::Char('z'))),
            ShortcutOutcome::Unhandled
        );
        assert_eq!(
            resolve_shortcut(page_ctx(FocusZone::TextInput, false), KeyChord::meta(Key::Char('z'))),
            ShortcutOutcome::Unhandled
        );

        // On Page surface: Ctrl+Z and Cmd+Z trigger item history Undo
        assert_eq!(
            resolve_shortcut(page_ctx(FocusZone::Page, false), KeyChord::ctrl(Key::Char('z'))),
            ShortcutOutcome::History(HistoryAction::Undo)
        );
        assert_eq!(
            resolve_shortcut(page_ctx(FocusZone::Page, false), KeyChord::meta(Key::Char('z'))),
            ShortcutOutcome::History(HistoryAction::Undo)
        );
        // Cmd+Shift+Z triggers Redo
        assert_eq!(
            resolve_shortcut(
                page_ctx(FocusZone::Page, false),
                KeyChord {
                    key: Key::Char('z'),
                    ctrl: false,
                    shift: true,
                    alt: false,
                    meta: true,
                    repeat: false,
                }
            ),
            ShortcutOutcome::History(HistoryAction::Redo)
        );
    }

    #[test]
    fn repeat_delete_and_ime_composing_are_blocked() {
        let mut ctx = page_ctx(FocusZone::List, false);
        ctx.selected_idx = Some(0);

        assert_eq!(
            resolve_shortcut(ctx, KeyChord::plain(Key::Delete)),
            ShortcutOutcome::ItemDelete
        );
        assert_eq!(
            resolve_shortcut(ctx, KeyChord::plain(Key::Delete).with_repeat(true)),
            ShortcutOutcome::Unhandled,
            "held Delete key must not fire repeated deletes"
        );

        ctx.is_composing = true;
        assert_eq!(
            resolve_shortcut(ctx, KeyChord::plain(Key::Space)),
            ShortcutOutcome::Unhandled
        );
    }

    #[test]
    fn escape_navigates_back_on_subpages_and_n_opens_new_on_home() {
        assert_eq!(
            resolve_shortcut(page_ctx(FocusZone::Page, true), KeyChord::plain(Key::Escape)),
            ShortcutOutcome::Navigation(NavigationAction::Back)
        );
        assert_eq!(
            resolve_shortcut(page_ctx(FocusZone::Page, false), KeyChord::plain(Key::Char('n'))),
            ShortcutOutcome::Navigation(NavigationAction::NewItem)
        );
        assert_eq!(
            resolve_shortcut(page_ctx(FocusZone::Page, true), KeyChord::plain(Key::Char('n'))),
            ShortcutOutcome::Unhandled
        );
    }

    #[test]
    fn alt_arrow_and_home_end_reorder_selected_list_item_when_capable() {
        let mut ctx = page_ctx(FocusZone::List, false);
        ctx.selected_idx = Some(1);
        ctx.capabilities.can_reorder = true;

        let alt_key = |key, shift| KeyChord {
            key,
            ctrl: false,
            shift,
            alt: true,
            meta: false,
            repeat: false,
        };
        assert_eq!(
            resolve_shortcut(ctx, alt_key(Key::ArrowUp, false)),
            ShortcutOutcome::Local(LocalShortcutAction::ReorderItem(MoveDir::Up))
        );
        assert_eq!(
            resolve_shortcut(ctx, alt_key(Key::ArrowDown, false)),
            ShortcutOutcome::Local(LocalShortcutAction::ReorderItem(MoveDir::Down))
        );
        assert_eq!(
            resolve_shortcut(ctx, alt_key(Key::Home, false)),
            ShortcutOutcome::Local(LocalShortcutAction::ReorderItem(MoveDir::First))
        );
        assert_eq!(
            resolve_shortcut(ctx, alt_key(Key::ArrowUp, true)),
            ShortcutOutcome::Local(LocalShortcutAction::ReorderItem(MoveDir::First))
        );
        assert_eq!(
            resolve_shortcut(ctx, alt_key(Key::End, false)),
            ShortcutOutcome::Local(LocalShortcutAction::ReorderItem(MoveDir::Last))
        );

        ctx.capabilities.can_reorder = false;
        assert_eq!(
            resolve_shortcut(ctx, alt_key(Key::ArrowUp, false)),
            ShortcutOutcome::Unhandled
        );
    }
}
