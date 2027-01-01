//! The installed Console build and basic information about its host.

use console_operating_system_atomic_writes::LocalFiles;
use console_device_internal_programs::InternalProgram;
use std::path::Path;

use console_core_never::Never;
use console_device_locations::LocalPlaces;
use console_core_schema::Text;
use console_manifest_records::generations::{self, Generation};
use console_panel_user_interface::page::{Aside, Handler, Row, Subject};
use console_panel_user_interface::tasks::Task;
use console_program_contract::Command;
use console_session::{Effect, switching_compositor};

pub fn rows() -> Result<Vec<Row>, Never> {
  let Ok(heading) = Row::naming("About Console", Aside(""));
  let generation = match generations::read(Path::new(generations::KEPT)) {
    Ok(records) => {
      let Ok(newest) = generations::newest(&records);
      newest.cloned()
    }
    Err(fault) => {
      console_core_logging::warn!("settings-panel: reading installed Console build: {fault}");
      None
    }
  };
  let Ok(build) = build_label(generation.as_ref());
  let Ok(console) = Row::text("Console build", Aside(&build));
  let Ok(system) = operating_system();
  let Ok(system_row) = Row::text("Operating system", Aside(&system));
  let Ok(kernel) = fact(Path::new("/proc/sys/kernel/osrelease"));
  let Ok(kernel_row) = Row::text("Kernel", Aside(&kernel));
  let Ok(hardware) = fact(Path::new("/sys/devices/virtual/dmi/id/product_version"));
  let Ok(hardware_row) = Row::text("Hardware model", Aside(&hardware));

  Ok(vec![heading, console, system_row, kernel_row, hardware_row])
}

pub fn compositor_row() -> Result<Row, Never> {
  const LABEL: &str = "Desktop compositor (advanced)";
  let unavailable = || Row::text(LABEL, Aside("Switching unavailable in this login"));
  let Ok(socket) = switching_compositor::socket().run(&mut LocalPlaces);
  let at = match socket {
    Some(at) => at,
    None => return unavailable(),
  };

  match LocalFiles::run(console_operating_system_atomic_writes::filesystem::link_metadata(&at)) {
    Ok(_socket_exists) => {}
    Err(_login_ended) => return unavailable(),
  }

  let Ok(current) = console_compositor::socket::Connection::native_control(
    &mut console_compositor::LocalCompositor::default(),
  );
  let (name, question) = current.map_or(
    (
      "Hyprland",
      "Restart the desktop with the Console compositor?",
    ),
    |_control| ("Console", "Restart the desktop with Hyprland?"),
  );
  let Ok(command) = Command::internal(
    InternalProgram::SessionStart,
    &[switching_compositor::REQUEST],
  );
  let Ok(task) = Task::of(command);
  let Ok(switch) = Handler::and_stay(move |showing| {
    let confirmed_task = task.clone();
    showing.sure(
      question,
      Subject("Open apps will close. Save your work first."),
      &["Restart Desktop"],
      Box::new(move |confirmed, _| confirmed.run(confirmed_task)),
    );
  });
  Row::new(LABEL, Aside(name), switch)
}

fn build_label(generation: Option<&Generation>) -> Result<String, Never> {
  let Ok(root) = console_repository::LocalFiles::run(console_repository::installed_root());
  let Ok(release) = build_release(generation, root);

  Ok(match (release, generation) {
    (Some(tag), _) => tag,
    (None, Some(installed)) => match installed.state {
      generations::State::Finished => format!("Local build {}", installed.commit),
      generations::State::Started => format!("Update incomplete ({})", installed.commit),
    },
    (None, None) => "Version unrecorded".to_owned(),
  })
}

fn build_release(generation: Option<&Generation>, root: &Path) -> Result<Option<String>, Never> {
  let marker = root.join(console_repository::RELEASE_MARKER);
  let Ok(record) = LocalFiles::run(console_operating_system_atomic_writes::read(&marker));
  Ok(match record {
    console_operating_system_atomic_writes::Stored::Text(text) => {
      let Ok(tag) = release_tag(&text, generation);
      tag.map(str::to_owned)
    }
    console_operating_system_atomic_writes::Stored::Absent => None,
    console_operating_system_atomic_writes::Stored::Failed(fault) => {
      console_core_logging::warn!("settings-panel: reading Console release record: {fault}");
      None
    }
  })
}

fn release_tag<'a>(
  record: &'a str,
  generation: Option<&Generation>,
) -> Result<Option<&'a str>, Never> {
  let mut lines = record.lines();
  let (tag, commit) = match (lines.next(), lines.next()) {
    (Some(tag), Some(commit)) => (tag, commit),
    _ => return Ok(None),
  };

  release_build((tag, commit), generation)
}

struct InvalidCommit;

const RELEASE_COMMIT: Text<InvalidCommit> = Text(|commit| match commit.len() {
  40 => commit.bytes().try_for_each(|byte| match byte {
    b'0'..=b'9' | b'A'..=b'F' | b'a'..=b'f' => Ok(()),
    _ => Err(InvalidCommit),
  }),
  _ => Err(InvalidCommit),
});

fn release_build<'a>(
  (tag, commit): (&'a str, &str),
  generation: Option<&Generation>,
) -> Result<Option<&'a str>, Never> {
  let recognized = tag
    .strip_prefix("console-v")
    .or_else(|| tag.strip_prefix("legion-go-v"));

  match (recognized, RELEASE_COMMIT.validate_str(commit)) {
    (None, _) | (Some(_), Err(InvalidCommit)) => return Ok(None),
    (Some(_), Ok(_)) => {}
  }

  Ok(match generation {
    None => Some(tag),
    Some(held) => match (held.state, held.commit.as_str()) {
      (generations::State::Started, _) | (generations::State::Finished, "") => None,
      (generations::State::Finished, prefix) => commit.strip_prefix(prefix).map(|_| tag),
    },
  })
}

fn operating_system() -> Result<String, Never> {
  let fields = match console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::read_text("/etc/os-release"),
  ) {
    Ok(fields) => fields,
    Err(fault) => {
      console_core_logging::warn!("settings-panel: reading operating system name: {fault}");
      return Ok("Unknown".to_owned());
    }
  };
  let name = fields
    .lines()
    .find_map(|line| line.strip_prefix("PRETTY_NAME="));

  Ok(
    name
      .map_or("Unknown", |value| value.trim_matches('"'))
      .to_owned(),
  )
}

fn fact(at: &Path) -> Result<String, Never> {
  let Ok(held) = LocalFiles::run(console_operating_system_atomic_writes::read(at));

  Ok(match held {
    console_operating_system_atomic_writes::Stored::Text(text) => text.trim().to_owned(),
    console_operating_system_atomic_writes::Stored::Absent => "Unknown".to_owned(),
    console_operating_system_atomic_writes::Stored::Failed(fault) => {
      console_core_logging::warn!("settings-panel: reading {}: {fault}", at.display());
      "Unknown".to_owned()
    }
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn release_markers_require_a_known_prefix_and_a_full_hex_commit() {
    let commit = "ABCDEF1234567890123456789012345678901234";
    let tag = "legion-go-v1";
    assert_eq!(release_build((tag, commit), None), Ok(Some(tag)));
    assert_eq!(release_build(("other-v1", commit), None), Ok(None));
    assert_eq!(release_build((tag, "ABCDEF"), None), Ok(None));
    assert_eq!(
      release_build((tag, &commit.replace('F', "G")), None),
      Ok(None)
    );
  }

  #[test]
  fn a_release_marker_must_match_the_finished_generation()
  -> Result<(), Box<dyn std::error::Error>> {
    let marker = "console-v0.1.8\n1234567890123456789012345678901234567890\n";
    let pending = generations::next(&[], generations::Commit("1234567"), None)?;
    let Ok(installed) = pending.finished();
    let later = generations::next(&[], generations::Commit("9876543"), None)?;
    let Ok(other) = later.finished();

    assert_eq!(release_tag(marker, None), Ok(Some("console-v0.1.8")));
    assert_eq!(
      release_tag(marker, Some(&installed)),
      Ok(Some("console-v0.1.8"))
    );
    assert_eq!(release_tag(marker, Some(&pending)), Ok(None));
    assert_eq!(release_tag(marker, Some(&other)), Ok(None));
    Ok(())
  }
}
