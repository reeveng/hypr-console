use console_application_settings_controls::rows::{OFF, ON, choices, turned};
use console_core_controls::Switch;
use console_core_external_programs::Program;
use console_core_internal_programs::InternalProgram;
use console_core_never::Never;
use console_lock_screen::idle;
use console_lock_screen::{LockScreen, Method};
use console_login_window::stored_pattern::{PatternStoreError, StoredPattern};
use console_panel_user_interface::page::{Aside, Handler, Row, Showing};
use console_response_times::measuring::{self, Measuring};

const LOCK_SCREEN: &str = "Lock Screen";

pub fn lock_screen(chosen: LockScreen) -> Result<Row, Never> {
  lock_switch(LOCK_SCREEN, chosen, console_lock_screen::choose)
}

pub fn lock_switch(
  label: &str,
  chosen: LockScreen,
  save: fn(LockScreen) -> Result<(), Never>,
) -> Result<Row, Never> {
  let state = match chosen {
    LockScreen::On => Switch::On,
    LockScreen::Off => Switch::Off,
  };
  let Ok(turning) = Handler::and_stay(move |showing| {
    let Ok(turned) = chosen.flipped();
    let Ok(()) = save(turned);

    let Ok(()) = apply_lock_timing(showing);
  });

  turned(label, state, turning)
}

pub fn apply_lock_timing(
  showing: &dyn Showing,
) -> core::result::Result<(), console_core_never::Never> {
  {
    let Ok(command) = Program::Systemctl.arguments(&["--user", "try-restart", idle::SERVICE]);
    let Ok(()) = console_panel_user_interface::running::on_exit(command, |result| match result {
      console_panel_user_interface::running::Exit::Success => {}
      console_panel_user_interface::running::Exit::Failure { said } => {
        console_core_logging::warn!("applying screen and lock preferences: {said}");
        let Ok(()) = console_notifications::saying::report(
          console_notifications::Application("Settings"),
          "idle-settings",
          console_notifications::saying::Content {
            summary: "Could not apply inactivity settings",
            body: &said,
          },
        );
      }
    });
    showing.refresh();
  };

  Ok(())
}

fn unlock_method(preferred: Method) -> Result<Row, Never> {
  let Ok(chosen) = console_core_number_conversion::fitted::<_, u32>(
    match Method::ALL.iter().position(|method| *method == preferred) {
      ::core::option::Option::Some(present) => present,
      ::core::option::Option::None => 0,
    },
  );
  let labels = Method::ALL
    .iter()
    .map(|method| {
      let Ok(label) = method.label();
      label.to_owned()
    })
    .collect();
  let Ok(control) = choices(labels, chosen, |showing, which| {
    let Ok(index) = console_core_number_conversion::index(which);

    {
      match Method::ALL.get(index) {
        Some(method) => {
          let Ok(()) = console_lock_screen::prefer(*method);
          let Ok(()) = apply_lock_timing(showing);
        }
        ::core::option::Option::None => {}
      };
    }
  });
  Row::picking("Default Unlock Method", control)
}

const LOGIN_PATTERN: &str = "Login Pattern";

const TURN_OFF_LOGIN_PATTERN: &str = "Turn Off Login Pattern";

fn login_rows(stored: Result<StoredPattern, PatternStoreError>) -> Result<Vec<Row>, Never> {
  let Ok(setter) = InternalProgram::SettingsLoginPattern.name();
  let Ok(chooses) = Handler::run(&[setter]);
  let Ok(forgets) = Handler::run(&[setter, "off"]);

  match stored {
    Ok(StoredPattern::Hash(_)) => {
      let Ok(change) = Row::new(LOGIN_PATTERN, Aside(ON), chooses);
      let Ok(off) = Row::new(TURN_OFF_LOGIN_PATTERN, Aside(""), forgets);

      Ok(vec![change, off])
    }
    Ok(StoredPattern::Absent) => {
      let Ok(set) = Row::new(LOGIN_PATTERN, Aside(OFF), chooses);

      Ok(vec![set])
    }
    Err(why) => {
      let Ok(unread) = Row::new(LOGIN_PATTERN, Aside(&why.to_string()), chooses);

      Ok(vec![unread])
    }
  }
}

enum Credential {
  Fingerprint,
  Password,
}

fn credential_row(credential: Credential) -> Result<Row, Never> {
  let (label, program, unavailable) = match credential {
    Credential::Fingerprint => (
      "Enroll Fingerprint",
      Program::FprintdEnroll,
      "Requires fprintd",
    ),
    Credential::Password => (
      "Change Account Password",
      Program::Passwd,
      "Password tool unavailable",
    ),
  };
  let Ok(name) = program.name();
  let Ok(terminal) = Program::Alacritty.name();

  match (
    console_core_external_programs::installed(name),
    console_core_external_programs::installed(terminal),
  ) {
    (
      Ok(console_core_external_programs::Installed::Yes),
      Ok(console_core_external_programs::Installed::Yes),
    ) => {
      let Ok(run) = Handler::run(&[terminal, "--hold", "-e", name]);
      Row::new(label, Aside(""), run)
    }
    (Ok(console_core_external_programs::Installed::No), _) => {
      Row::text(label, Aside(unavailable))
    }
    (_, Ok(console_core_external_programs::Installed::No)) => {
      Row::text(label, Aside("Terminal unavailable"))
    }
  }
}

const MEASUREMENTS: &str = "Measurements";

pub fn measurements(measuring: Measuring) -> Result<Row, Never> {
  let state = match measuring {
    Measuring::On => Switch::On,
    Measuring::Off => Switch::Off,
  };
  let Ok(turning) = Handler::and_stay(move |showing| {
    let Ok(turned) = measuring.flipped();
    let Ok(()) = measuring::choose(turned);

    showing.refresh();
  });

  turned(MEASUREMENTS, state, turning)
}

pub fn security_rows() -> Result<Vec<Row>, Never> {
  let Ok(pattern) = console_lock_screen::session_pattern();
  let Ok(preferred) = console_lock_screen::preferred();
  let Ok(chosen) = console_lock_screen::for_method(&pattern, preferred);
  let Ok(lock) = lock_screen(chosen);
  let Ok(method) = unlock_method(preferred);
  let Ok(pattern_rows) = login_rows(pattern);
  let Ok(fingerprint) = credential_row(Credential::Fingerprint);
  let Ok(password) = credential_row(Credential::Password);
  let Ok(measuring) = measuring::current();
  let Ok(switch) = measurements(measuring);

  let mut rows = vec![lock, method];
  rows.extend(pattern_rows);
  rows.extend([fingerprint, password, switch]);

  Ok(rows)
}
