use crate::bridge;
use crate::views::island::IslandView;
use crate::views::main::MainWindowView;
use leptos::prelude::*;

#[component]
pub fn App() -> impl IntoView {
    let label = bridge::current_window_label();
    if label == "main" {
        bridge::set_document_compact(false);
        view! { <MainWindowView /> }.into_any()
    } else {
        bridge::set_document_compact(true);
        view! { <IslandView /> }.into_any()
    }
}
