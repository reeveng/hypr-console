//! What the browser says its bookmarks are, written where the menu looks.
//!
//! Read on the standard input rather than asked for, because the only thing
//! that can answer is the browser and the browser is what starts this: the
//! add-on gathers them and hands them over the privileged door in `around.js`,
//! one line per bookmark. Nothing here opens a browser, a profile or a
//! database, and a machine with no browser on it runs this never.

use console_device_bookmarks::Indexed;
use console_operating_system_atomic_writes::{Effect, LocalFiles};
use console_device_locations::LocalPlaces;

const WHO: &str = "bookmarks-index";

const BOOKMARK_BYTES: u32 = 16 * 1024 * 1024;

fn main() {
  let said = match console_core_bounded_reads::run(
    std::io::stdin().lock(),
    console_core_bounded_reads::text(BOOKMARK_BYTES),
  ) {
    Ok(said) => said,
    Err(fault) => {
      eprintln!("{WHO}: reading what the browser said: {fault}");

      return;
    }
  };

  let Ok(bookmarks) = console_device_bookmarks::read(&said);
  let Ok(bookmarks_2) = console_device_bookmarks::apart(bookmarks);

  match console_device_bookmarks::index(&bookmarks_2).run(&mut (LocalPlaces, LocalFiles)) {
    Ok(Indexed::Published) => {}
    Ok(Indexed::NoDataDirectory) => {
      eprintln!("{WHO}: no home to keep them in; leaving the menu as it is");
    }
    Err(fault) => eprintln!("{WHO}: {fault}"),
  }
}
