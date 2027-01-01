//! Subscribe to desktop changes and query the event relay.

pub mod again;
pub mod bus;
pub mod ipc;
pub use console_operating_system::events::{place, subscription, wire};
