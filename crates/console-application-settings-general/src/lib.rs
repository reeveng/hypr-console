pub mod about;
mod contract;
pub mod defaults;
mod haptics;
pub mod hours;
mod linux;
pub mod machine;
pub mod named;
mod page;
mod pointer;
pub mod preferences;
pub mod quick_workspace;
pub mod rows;
pub mod search_sources;
#[cfg(test)]
mod viewer;
pub mod window_placement;

pub use contract::*;
pub use page::{page, page_with};
