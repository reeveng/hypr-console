//! Console Browser and the toolbar workload used by its benchmark.

mod chooser;
mod clipboard;
mod download_catalogue;
mod download_refresh;
mod download_view;
mod downloads;
mod engine_start;
mod file_picker;
mod native;
mod presentation;
mod reader;
mod renderer;
mod session;
mod settings;
mod toolbar;

pub mod toolbar_workload;

pub use native::run;
