mod app;
mod auth;
mod backend;
mod components;
mod config;
mod pages;
mod push;
mod router;
mod services;
mod shell_actions;
mod storage;
mod store;
mod sw_update;
mod sync;
mod theme;

use app::App;
use leptos::prelude::*;

fn main() {
    console_error_panic_hook::set_once();
    mount_to_body(App);
}
