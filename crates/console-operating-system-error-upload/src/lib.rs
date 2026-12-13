//! Supply a platform's queued diagnostic uploader.

use std::io;

use console_core_never::Never;

#[cfg(target_os = "linux")]
mod linux;

pub type Upload = fn() -> io::Result<()>;

pub fn local() -> Result<Option<Upload>, Never> {
  cfg_select! {
    target_os = "linux" => Ok(Some(linux::upload)),
    _ => Ok(None),
  }
}
