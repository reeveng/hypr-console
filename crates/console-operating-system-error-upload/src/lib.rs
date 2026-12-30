//! Supply a platform's queued diagnostic uploader.

use std::io;

use console_core_never::Never;

pub type Upload = fn() -> io::Result<()>;

cfg_select! {
  target_os = "linux" => {
    mod linux;
    const UPLOAD: Option<Upload> = Some(linux::upload);
  }
  _ => {
    const UPLOAD: Option<Upload> = None;
  }
}

pub fn local() -> Result<Option<Upload>, Never> {
  Ok(UPLOAD)
}
