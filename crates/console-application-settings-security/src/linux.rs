use crate::Security;
use console_application_settings_controls::Linux;
use console_device_external_programs::{LocalPrograms, Program};
use console_device_internal_programs::InternalProgram;
use console_core_never::Never;
use console_device_lock_configuration::{LocalPreferences, LockScreen, LockSettings, Method, idle};
use console_login_window::stored_pattern::{self, PatternStoreError, StoredPattern};
use console_panel_user_interface::page::Aside;
use console_panel_user_interface::page::{Handler, Row, Showing};
use console_program_contract::Command;
use console_program_response_times::measuring;
use console_program_response_times::measuring::Measuring;

impl crate::LockTiming for Linux {
  fn lock_screen() -> Result<LockScreen, Never> {
    let Ok(state) = LocalPreferences::run(stored_pattern::session_state());
    let Ok(settings) = LocalPreferences::run(LockSettings::read(state));
    Ok(settings.lock)
  }

  fn apply_timing(showing: &dyn Showing) -> Result<(), Never> {
    apply_lock_timing(showing)
  }
}

impl Security for Linux {
  fn pattern() -> Result<Result<StoredPattern, PatternStoreError>, Never> {
    LocalPreferences::run(stored_pattern::session_pattern())
  }

  fn lock_settings(
    pattern: &Result<StoredPattern, PatternStoreError>,
  ) -> Result<LockSettings, Never> {
    let Ok(state) = stored_pattern::state(pattern);
    LocalPreferences::run(LockSettings::read(state))
  }

  fn choose_lock(lock: LockScreen) -> Result<(), Never> {
    LocalPreferences::run(console_device_lock_configuration::choose(lock))
  }

  fn prefer(method: Option<Method>) -> Result<(), Never> {
    LocalPreferences::run(console_device_lock_configuration::prefer(method))
  }

  fn measurements() -> Result<Measuring, Never> {
    measuring::LocalDefaults::run(measuring::current())
  }

  fn measure(next: Measuring) -> Result<(), Never> {
    measuring::LocalDefaults::run(measuring::choose(next))
  }

  fn pattern_actions() -> Result<(Handler, Handler), Never> {
    let Ok(setter) = InternalProgram::SettingsLoginPattern.name();
    let Ok(chooses) = Handler::run(&[setter]);
    let Ok(forgets) = Handler::run(&[setter, "off"]);

    Ok((chooses, forgets))
  }

  fn permissions() -> Result<Vec<Row>, Never> {
    crate::permissions::rows()
  }

  fn password() -> Result<Row, Never> {
    const LABEL: &str = "Change Account Password";
    let Ok(name) = Program::Passwd.name();
    let Ok(terminal) = Program::Alacritty.name();

    match (
      LocalPrograms::run(console_device_external_programs::installed(name)),
      LocalPrograms::run(console_device_external_programs::installed(terminal)),
    ) {
      (
        Ok(console_device_external_programs::Installed::Yes),
        Ok(console_device_external_programs::Installed::Yes),
      ) => {
        let Ok(run) = Handler::run(&[terminal, "--hold", "-e", name]);
        Row::new(LABEL, Aside(""), run)
      }
      (Ok(console_device_external_programs::Installed::No), _) => {
        Row::text(LABEL, Aside("Password tool unavailable"))
      }
      (_, Ok(console_device_external_programs::Installed::No)) => {
        Row::text(LABEL, Aside("Terminal unavailable"))
      }
    }
  }

  fn enroll() -> Result<Option<Command>, Never> {
    let Ok(name) = Program::FprintdEnroll.name();

    match LocalPrograms::run(console_device_external_programs::installed(name)) {
      Ok(console_device_external_programs::Installed::Yes) => {
        Command::external(Program::FprintdEnroll, &[]).map(Some)
      }
      Ok(console_device_external_programs::Installed::No) => Ok(None),
    }
  }
}

pub fn apply_lock_timing(
  showing: &dyn Showing,
) -> core::result::Result<(), console_core_never::Never> {
  {
    let Ok(command) = Program::Systemctl.arguments(&["--user", "try-restart", idle::SERVICE]);
    let submitted = console_panel_user_interface::running::LocalThreads::run(
      console_panel_user_interface::running::on_exit(command, |result| match result {
        console_panel_user_interface::running::Exit::Success => {}
        console_panel_user_interface::running::Exit::Failure { said } => {
          let Ok(()) = report_lock_timing_failure(&said);
        }
      }),
    );

    match submitted {
      Ok(()) => {}
      Err(fault) => {
        let Ok(()) = report_lock_timing_failure(&fault.to_string());
      }
    }

    showing.refresh();
  };

  Ok(())
}

fn report_lock_timing_failure(said: &str) -> Result<(), console_core_never::Never> {
  console_core_logging::warn!("applying screen and lock preferences: {said}");
  console_notifications_client::LocalNotifications::run(
    console_notifications_client::saying::report(
      console_notifications_client::Application("Settings"),
      "idle-settings",
      console_notifications_client::saying::Content {
        summary: "Could not apply inactivity settings",
        body: said,
      },
    ),
  )
}
