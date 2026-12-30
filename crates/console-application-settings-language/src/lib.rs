mod contract;
pub mod keyboard_layouts;
pub mod languages;
mod linux;
mod page;
pub mod rows;

pub use console_input_dictation::languages::DICTATION;
pub use contract::*;
pub use page::{page, page_with};
