/// Dynamic Island visibility & morph phase.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IslandState {
    /// Always-visible compact top pill (`268 x 30`).
    Collapsed,
    /// Expanded rounded rectangle with auto-focused input + Today/Tomorrow list.
    Expanded {
        /// Whether the island window has received focus yet (prevents spurious initial blur).
        focus_armed: bool,
    },
    /// Smoothly playing the collapse animation before shrinking the native host window.
    Collapsing {
        /// True when triggered by `Esc` / `Win+/` (restore previous foreground window).
        /// False when triggered by clicking outside / window blur (keep newly clicked window focused).
        restore_focus: bool,
    },
    /// Temporarily hidden while a fullscreen game/video occupies the foreground.
    FullscreenHidden,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IslandConfig {
    pub hide_on_fullscreen: bool,
}

impl Default for IslandConfig {
    fn default() -> Self {
        Self {
            hide_on_fullscreen: true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IslandInput {
    /// Global hotkey `Win+/` pressed.
    HotkeyToggle,
    /// User clicked the collapsed top pill.
    PillClicked,
    /// User pressed `Esc` (after inner edits/popovers are closed).
    Escape,
    /// Native window received `WM_ACTIVATE(WA_ACTIVE)` / focus.
    FocusGained,
    /// Native window lost focus (`WM_ACTIVATE(WA_INACTIVE)` / clicked outside).
    WindowBlur { composing: bool },
    /// Frontend CSS morph-collapse animation completed (`transitionend`).
    CollapseAnimationFinished,
    /// Foreground fullscreen detection changed.
    FullscreenChanged(bool),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IslandEffect {
    /// Snapshot `GetForegroundWindow()` so keyboard dismiss can restore it.
    CaptureForegroundWindow,
    /// Ensure host window is visible (recovering from `FullscreenHidden`).
    ShowHostWindow,
    /// Hide host window during fullscreen apps.
    HideHostWindow,
    /// Resize transparent host window once to the expanded envelope and focus it.
    ExpandHostWindow,
    /// Notify frontend to play spring expand transition and focus the input box.
    EmitExpand,
    /// Notify frontend to play spring collapse transition back to pill.
    EmitCollapse,
    /// Shrink transparent host window back to exact pill rect so clicks outside pass through.
    ShrinkHostToPill,
    /// Restore previously captured foreground window (`Esc` / `Win+/` dismiss only).
    RestoreForegroundWindow,
}

/// Pure transition function for the Dynamic Island controller.
pub fn step(
    config: IslandConfig,
    state: IslandState,
    input: IslandInput,
) -> (IslandState, Vec<IslandEffect>) {
    match (state, input) {
        // ---- Collapsed -> Expanded ----
        (IslandState::Collapsed, IslandInput::HotkeyToggle | IslandInput::PillClicked) => (
            IslandState::Expanded { focus_armed: false },
            vec![
                IslandEffect::CaptureForegroundWindow,
                IslandEffect::ExpandHostWindow,
                IslandEffect::EmitExpand,
            ],
        ),

        // ---- FullscreenHidden -> Expanded (explicit user hotkey overrides fullscreen hide) ----
        (IslandState::FullscreenHidden, IslandInput::HotkeyToggle) => (
            IslandState::Expanded { focus_armed: false },
            vec![
                IslandEffect::CaptureForegroundWindow,
                IslandEffect::ShowHostWindow,
                IslandEffect::ExpandHostWindow,
                IslandEffect::EmitExpand,
            ],
        ),

        // ---- Arm blur detection once the expanded island actually gains OS focus ----
        (IslandState::Expanded { .. }, IslandInput::FocusGained) => {
            (IslandState::Expanded { focus_armed: true }, vec![])
        }

        // ---- Expanded -> Collapsing via keyboard (restore previous foreground focus) ----
        (IslandState::Expanded { .. }, IslandInput::Escape | IslandInput::HotkeyToggle) => (
            IslandState::Collapsing {
                restore_focus: true,
            },
            vec![IslandEffect::EmitCollapse],
        ),

        // ---- Expanded -> Collapsing via click outside / blur (do NOT steal focus back) ----
        (
            IslandState::Expanded { focus_armed: true },
            IslandInput::WindowBlur { composing: false },
        ) => (
            IslandState::Collapsing {
                restore_focus: false,
            },
            vec![IslandEffect::EmitCollapse],
        ),

        // Ignore blur while IME is composing or before focus has finished arriving.
        (IslandState::Expanded { .. }, IslandInput::WindowBlur { .. }) => (state, vec![]),

        // ---- Collapsing interrupted by re-summon ----
        (IslandState::Collapsing { .. }, IslandInput::HotkeyToggle | IslandInput::PillClicked) => (
            IslandState::Expanded { focus_armed: false },
            vec![IslandEffect::ExpandHostWindow, IslandEffect::EmitExpand],
        ),

        // ---- Collapsing finished -> shrink host window to pill ----
        (IslandState::Collapsing { restore_focus }, IslandInput::CollapseAnimationFinished) => {
            let mut effects = vec![IslandEffect::ShrinkHostToPill];
            if restore_focus {
                effects.push(IslandEffect::RestoreForegroundWindow);
            }
            (IslandState::Collapsed, effects)
        }

        // ---- Fullscreen hide/show while collapsed ----
        (IslandState::Collapsed, IslandInput::FullscreenChanged(true))
            if config.hide_on_fullscreen =>
        {
            (
                IslandState::FullscreenHidden,
                vec![IslandEffect::HideHostWindow],
            )
        }
        (IslandState::FullscreenHidden, IslandInput::FullscreenChanged(false)) => {
            (IslandState::Collapsed, vec![IslandEffect::ShowHostWindow])
        }

        // All other combinations are no-ops.
        _ => (state, vec![]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hotkey_expand_and_esc_collapse_restores_previous_focus() {
        let cfg = IslandConfig::default();
        let (st, eff) = step(cfg, IslandState::Collapsed, IslandInput::HotkeyToggle);
        assert_eq!(st, IslandState::Expanded { focus_armed: false });
        assert_eq!(
            eff,
            vec![
                IslandEffect::CaptureForegroundWindow,
                IslandEffect::ExpandHostWindow,
                IslandEffect::EmitExpand,
            ]
        );

        let (st, eff) = step(cfg, st, IslandInput::FocusGained);
        assert_eq!(st, IslandState::Expanded { focus_armed: true });
        assert!(eff.is_empty());

        let (st, eff) = step(cfg, st, IslandInput::Escape);
        assert_eq!(st, IslandState::Collapsing { restore_focus: true });
        assert_eq!(eff, vec![IslandEffect::EmitCollapse]);

        let (st, eff) = step(cfg, st, IslandInput::CollapseAnimationFinished);
        assert_eq!(st, IslandState::Collapsed);
        assert_eq!(
            eff,
            vec![
                IslandEffect::ShrinkHostToPill,
                IslandEffect::RestoreForegroundWindow,
            ]
        );
    }

    #[test]
    fn click_outside_blur_collapses_without_stealing_focus() {
        let cfg = IslandConfig::default();
        let (st, _) = step(cfg, IslandState::Collapsed, IslandInput::PillClicked);
        // Blur before focus is armed must be ignored.
        let (st, eff) = step(cfg, st, IslandInput::WindowBlur { composing: false });
        assert_eq!(st, IslandState::Expanded { focus_armed: false });
        assert!(eff.is_empty());

        // Arm focus, then IME composing blur must still be ignored.
        let (st, _) = step(cfg, st, IslandInput::FocusGained);
        let (st, eff) = step(cfg, st, IslandInput::WindowBlur { composing: true });
        assert_eq!(st, IslandState::Expanded { focus_armed: true });
        assert!(eff.is_empty());

        // Real click outside -> collapse WITHOUT RestoreForegroundWindow.
        let (st, eff) = step(cfg, st, IslandInput::WindowBlur { composing: false });
        assert_eq!(
            st,
            IslandState::Collapsing {
                restore_focus: false
            }
        );
        assert_eq!(eff, vec![IslandEffect::EmitCollapse]);

        let (st, eff) = step(cfg, st, IslandInput::CollapseAnimationFinished);
        assert_eq!(st, IslandState::Collapsed);
        assert_eq!(eff, vec![IslandEffect::ShrinkHostToPill]);
    }

    #[test]
    fn fullscreen_hides_collapsed_pill_but_hotkey_can_still_summon() {
        let cfg = IslandConfig {
            hide_on_fullscreen: true,
        };
        let (st, eff) = step(cfg, IslandState::Collapsed, IslandInput::FullscreenChanged(true));
        assert_eq!(st, IslandState::FullscreenHidden);
        assert_eq!(eff, vec![IslandEffect::HideHostWindow]);

        let (st, eff) = step(cfg, st, IslandInput::HotkeyToggle);
        assert_eq!(st, IslandState::Expanded { focus_armed: false });
        assert_eq!(
            eff,
            vec![
                IslandEffect::CaptureForegroundWindow,
                IslandEffect::ShowHostWindow,
                IslandEffect::ExpandHostWindow,
                IslandEffect::EmitExpand,
            ]
        );
    }

    #[test]
    fn fullscreen_ignored_when_disabled_in_config() {
        let cfg = IslandConfig {
            hide_on_fullscreen: false,
        };
        let (st, eff) = step(cfg, IslandState::Collapsed, IslandInput::FullscreenChanged(true));
        assert_eq!(st, IslandState::Collapsed);
        assert!(eff.is_empty());
    }
}
