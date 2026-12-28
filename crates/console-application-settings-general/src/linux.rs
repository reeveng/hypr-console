use crate::General;
use crate::defaults;
use crate::{hours, machine::MachineSetting, named};
use console_application_settings_controls::Linux;
use console_application_settings_controls::Reading;
use console_compositor::quick_workspace;
use console_compositor::quick_workspace::{Assignment, Workspaces};
use console_core_atomic_writes::{Effect, LocalFiles};
use console_core_external_programs::{LocalPrograms, Program};
use console_core_internal_programs::InternalProgram;
use console_core_never::Never;
use console_core_places::LocalPlaces;
use console_default_applications::{clock, editors, engines};
use console_default_applications::{clock::Clock, editors::Application};
use console_panel_user_interface::before::{LocalObservations, last, run_and_note};
use console_panel_user_interface::page::{Handler, Row};
use console_program_contract::Command;

impl General for Linux {
  fn zones() -> Result<Vec<String>, Never> {
    zones()
  }

  fn zone(reading: Reading) -> Result<Option<String>, Never> {
    match reading {
      Reading::Fresh => here(),
      Reading::Cached => {
        let Ok(zone) = LocalObservations::run(last(TIMEZONE));
        hours::parse_zone(&zone)
      }
    }
  }

  fn hostname(reading: Reading) -> Result<String, Never> {
    match reading {
      Reading::Fresh => called(),
      Reading::Cached => {
        let Ok(name) = LocalObservations::run(last(HOSTNAME));
        named::read(&name)
      }
    }
  }

  fn rename(name: &str) -> Result<Command, Never> {
    let Ok(key) = MachineSetting::Name.word();
    Command::external(Program::Sudo, &["-n", "console-machine", key, name])
  }

  fn set_zone(zone: &str) -> Result<Command, Never> {
    let Ok(key) = MachineSetting::Hour.word();
    Command::external(Program::Sudo, &["-n", "console-machine", key, zone])
  }

  fn clock() -> Result<Clock, Never> {
    clock::LocalDefaults::run(clock::clock())
  }

  fn set_clock(next: Clock) -> Result<(), Never> {
    clock::LocalDefaults::run(clock::choose(next))
  }

  fn engine() -> Result<String, Never> {
    engines::LocalDefaults::run(engines::current())
  }

  fn set_engine(key: &str) -> Result<(), Never> {
    engines::LocalDefaults::run(engines::choose(key))
  }

  fn engine_command(engine: &str) -> Result<Command, Never> {
    Command::external(Program::Sudo, &["-n", "console-engine", engine])
  }

  fn applications() -> Result<Vec<Application>, Never> {
    console_default_applications::LocalDesktopPreferences::run(editors::installed())
  }

  fn opening(kind: &defaults::Kind, applications: &[Application]) -> Result<String, Never> {
    opening(kind, applications)
  }

  fn set_default(kind: &defaults::Kind, id: &str) -> Result<(), Never> {
    kind
      .set_default(id)
      .run(&mut (editors::LocalDefaults, LocalPrograms))
  }

  fn buttons() -> Result<Handler, Never> {
    let Ok(mapping) = InternalProgram::MappingPanel.path();
    Handler::run(&[mapping])
  }

  fn game() -> Result<Handler, Never> {
    let Ok(game) = InternalProgram::SessionGame.path();
    Handler::run(&[game])
  }

  fn workspace_names() -> Result<Vec<String>, Never> {
    console_input_mapping::table::LocalMappings::run(
      console_input_mapping::table::special_workspaces(),
    )
  }

  fn workspaces() -> std::io::Result<Workspaces> {
    load()
  }

  fn save_workspace(assignment: &Assignment) -> Result<(), Never> {
    let mut services = (
      console_compositor::quick_workspace::LocalWorkspace::default(),
      console_notifications_client::LocalNotifications::default(),
    );
    console_compositor::Effect::run(crate::quick_workspace::save(assignment), &mut services)
  }

  fn search_sources() -> Result<Vec<Row>, Never> {
    crate::search_sources::rows()
  }

  fn placement() -> Result<Option<Row>, Never> {
    crate::window_placement::row().run(&mut (LocalPlaces, LocalFiles))
  }

  fn pointer() -> Result<Vec<Row>, Never> {
    crate::pointer::rows()
  }

  fn about() -> Result<Vec<Row>, Never> {
    let Ok(mut rows) = crate::about::rows();
    let Ok(compositor) = crate::about::compositor_row();
    rows.push(compositor);
    Ok(rows)
  }
}

fn opening(kind: &defaults::Kind, applications: &[Application]) -> Result<String, Never> {
  match kind.editor {
    Some(editor) => {
      let Ok(app) = editors::LocalDefaults::run(editor.preferred(&kind.mime, applications));

      opening_for_editor(app)
    }
    None => Ok(
      match console_default_applications::opening::LocalPrograms::run(
        console_default_applications::opening::default_for(&kind.mime),
      ) {
        Ok(application) => application,
        Err(_default_unavailable) => String::new(),
      },
    ),
  }
}

fn opening_for_editor(app: Option<&Application>) -> Result<String, Never> {
  Ok(match app.map(|app_2| app_2.id.clone()) {
    ::core::option::Option::Some(present) => present,
    ::core::option::Option::None => ::std::string::String::new(),
  })
}

const ZONES: &str = "zones";

const TIMEZONE: &str = "timezone";

const HOSTNAME: &str = "hostname";

fn zones() -> Result<Vec<String>, Never> {
  let Ok(said) = LocalObservations::run(run_and_note(
    ZONES,
    Program::Timedatectl,
    &["list-timezones"],
  ));

  hours::zones(&said)
}

fn here() -> Result<Option<String>, Never> {
  let Ok(said) = LocalObservations::run(run_and_note(
    TIMEZONE,
    Program::Timedatectl,
    &["show", "--property=Timezone", "--value"],
  ));

  hours::parse_zone(&said)
}

fn called() -> Result<String, Never> {
  let Ok(said) =
    LocalObservations::run(run_and_note(HOSTNAME, Program::Hostnamectl, &["--static"]));

  named::read(&said)
}

fn load() -> std::io::Result<Workspaces> {
  let Ok(at) = quick_workspace::LocalPlaces::run(quick_workspace::path());
  let file = at.ok_or_else(|| std::io::Error::other("No configuration directory"))?;

  quick_workspace::LocalFiles::run(quick_workspace::load_workspaces(&file))
}
