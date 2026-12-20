use crate::bridge;
use crate::views::island::IslandView;
use crate::views::main_shell::MainShellView;
use leptos::prelude::*;

#[component]
pub fn App() -> impl IntoView {
    let label = bridge::current_window_label();
    if label == "main" {
        view! { <MainShellView /> }.into_any()
    } else {
        view! { <IslandView /> }.into_any()
    }
}
