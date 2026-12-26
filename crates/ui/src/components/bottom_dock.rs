use crate::icons::{IconPlus, IconRedo, IconUndo};
use leptos::prelude::*;

/// Unified bottom dock shared by Web and Windows Main Window.
///
/// Renders "新提醒事项" on the left (when `show_new_button` is true) and Undo / Redo circular
/// icon buttons on the right so both platforms expose identical controls and placement.
#[component]
pub fn BottomDock(
    #[prop(into)] show_new_button: Signal<bool>,
    #[prop(into)] can_undo: Signal<bool>,
    #[prop(into)] can_redo: Signal<bool>,
    #[prop(optional, into)] busy: Signal<bool>,
    on_open_new: Callback<()>,
    on_undo: Callback<()>,
    on_redo: Callback<()>,
) -> impl IntoView {
    view! {
        <footer class="dtd-bottom-dock">
            <div class="dtd-bottom-inner">
                <Show
                    when=move || show_new_button.get()
                    fallback=|| view! { <span class="dtd-bottom-spacer"></span> }
                >
                    <button
                        type="button"
                        class="dtd-new-btn"
                        on:click=move |_| on_open_new.run(())
                    >
                        <span class="dtd-plus-circle" aria-hidden="true">
                            <IconPlus size=14 />
                        </span>
                        <span>"新提醒事项"</span>
                    </button>
                </Show>

                <div class="dtd-undo-group" role="toolbar" aria-label="撤回与重做">
                    <button
                        type="button"
                        class="dtd-undo-btn"
                        aria-label="撤回"
                        title="撤回 (Ctrl+Z)"
                        disabled=move || busy.get() || !can_undo.get()
                        on:click=move |_| on_undo.run(())
                    >
                        <IconUndo size=18 />
                    </button>
                    <button
                        type="button"
                        class="dtd-undo-btn"
                        aria-label="重做"
                        title="重做 (Ctrl+Y)"
                        disabled=move || busy.get() || !can_redo.get()
                        on:click=move |_| on_redo.run(())
                    >
                        <IconRedo size=18 />
                    </button>
                </div>
            </div>
        </footer>
    }
}

/// Unified floating status / error toast pill shared by Web and Windows Main Window.
#[component]
pub fn ToastPill(#[prop(into)] message: Signal<Option<String>>) -> impl IntoView {
    view! {
        {move || {
            message.get().map(|m| {
                view! {
                    <div class="dtd-toast-pill" role="status" aria-live="polite">
                        {m}
                    </div>
                }
            })
        }}
    }
}
