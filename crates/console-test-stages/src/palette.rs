//! The colors as the machine spends them.
//!
//! Read out of the file every themed surface is themed from, so a palette that
//! moves moves its checks with it. A check carrying its own copy of a color is
//! a check that goes red for someone else's good reason, or worse, stays green
//! against a color nothing uses any more.

use std::collections::BTreeMap;

pub use console_core_color::palette::read;

pub const SPENT: &str = "files/usr/local/lib/console/palette.sh";

pub fn palette() -> Result<BTreeMap<String, String>, console_core_never::Never> {
  let Ok(root) = crate::root();
  let at = root.join(SPENT);

  let said = match console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::read_text(&at),
  ) {
    Ok(said) => said,
    Err(fault) => {
      console_core_logging::warn!("console-test-stages: {}: {fault}", at.display());

      String::new()
    }
  };

  let Ok(settings) =
    console_operating_system_palette::LocalPalette::run(console_device_palette::current_settings());

  match console_core_color::palette::with_theme(&said, &settings) {
    Ok(colors) => Ok(colors),
    Err(fault) => {
      console_core_logging::warn!("console-test-stages: wearing the palette: {fault}");
      read(&said)
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn the_palette_this_machine_spends_is_read_off_the_file_that_spends_it() {
    let Ok(found) = palette();

    assert!(!found.is_empty(), "no colors in {SPENT}");
  }
}
