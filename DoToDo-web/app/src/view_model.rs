//! Web view-model re-exports backed by the shared `dotodo_protocol::views` single source of truth.
//!
//! Both `DoToDo-web` and `DoToDo-win` consume these canonical grouping/sorting functions
//! from `dotodo-protocol` so there is never duplicated date/view filtering logic across clients.

pub use dotodo_protocol::{
    all_open_items, done_items_desc, today_active_items, tomorrow_active_items, trash_items_desc,
};
