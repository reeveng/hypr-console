//! Say that a piece of the desktop died. Run by every console unit as it stops.
//!
//!     ExecStopPost=-/usr/local/bin/console-report-crash %n
//!
//! systemd puts the reason in the environment, and a clean stop is most of what
//! this sees: the target stopping at logout stops all of them. Only a service
//! that fell over says anything.
//!
//! The card is a name and a sentence: what fell, and that it was not asked to.
//! The reason systemd gives for the fall is a word like `core-dump`, which is a
//! thing to look up rather than a thing to read, so it goes to the journal line
//! and not to the screen.
//!
//! Services normally restart on failure. The lock screen exits with 78 when
//! it has no usable unlock method, and its unit leaves it stopped in that case.

use console_core_time::Duration;
use std::process::{ExitCode, Stdio};

use console_core_arguments::{Command, Operands, read};
use console_core_external_programs::Program;
use console_core_never::Never;
use console_notifications_client::saying::{
  Content, StatePath, fault, for_the_journal, journal, raise,
};
use console_operating_system::Effect;
use console_operating_system::program_runtime::commands::{CaptureBudget, capture_command};

const SOMETHING_OF_THE_DESKTOPS: &str = "Part of the desktop";

const SUCCESS: &str = "success";

const DECLINED: &str = "exec-condition";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stopped<'a> {
  pub unit: &'a str,
  pub said: &'a str,
  pub exit_status: Option<&'a str>,
}

pub fn crashed(
  stopped: Stopped<'_>,
  result: Option<&str>,
) -> Result<Option<(String, String, String)>, Never> {
  let Ok(how) = how_it_stopped(result);
  let Ok(worth) = worth_saying(how);

  match worth {
    Worth::No => Ok(None),
    Worth::Yes => {
      let Ok((summary, body)) = wording(&stopped, how);

      Ok(Some((format!("unit-{}", stopped.unit), summary, body)))
    }
  }
}

enum Worth {
  Yes,
  No,
}

fn how_it_stopped<'a>(result: Option<&'a str>) -> Result<&'a str, Never> {
  Ok(match result {
    Some(how) => how,
    None => SUCCESS,
  })
}

fn worth_saying(how: &str) -> Result<Worth, Never> {
  match how {
    SUCCESS | DECLINED => Ok(Worth::No),
    _ => Ok(Worth::Yes),
  }
}

fn wording(stopped: &Stopped<'_>, how: &str) -> Result<(String, String), Never> {
  let what = match stopped.said.trim().as_bytes() {
    [] => stopped.unit.to_string(),
    [_, ..] => stopped.said.trim().to_string(),
  };

  match (stopped.unit, how, stopped.exit_status) {
    ("console-lock.service", "exit-code", Some("78")) => Ok((
      format!("{what} unavailable"),
      "There is no available unlock method. Check your unlock methods in Security settings."
        .to_owned(),
    )),
    (_, _, _) => Ok((
      format!("{what} restarted"),
      "It quit unexpectedly.".to_owned(),
    )),
  }
}

fn described(unit: &str) -> Result<String, Never> {
  let Ok(mut asking) = Program::Systemctl.command();

  asking
    .args(["--user", "show", "-p", "Description", "--value", unit])
    .stdin(Stdio::null());
  let output = capture_command(CaptureBudget {
    time: Duration::from_secs(2),
    stdout_bytes: 4096,
    stderr_bytes: 4096,
  })
  .run(&mut asking);
  let said = match output {
    Ok(message) => message,
    Err(fault) => {
      console_core_logging::debug!("could not read the description of {unit}: {fault}");
      return Ok(String::new());
    }
  };

  Ok(match std::str::from_utf8(&said.stdout) {
    Ok(description) => description.trim().to_string(),
    Err(_invalid_description_uses_the_unit_name) => String::new(),
  })
}

const COMMAND: Command = Command {
  name: "console-report-crash",
  about: "say that a piece of the desktop dies; every console unit runs this as it stops, with its own name",
  flags: &[],
  operands: Operands::Optional("UNIT"),
};

fn main() -> ExitCode {
  let words: Vec<String> = std::env::args().skip(1).collect();

  let line = match read(&COMMAND, &words) {
    Ok(line) => line,
    Err(refusal) => {
      let Ok(code) = refusal.print();

      return ExitCode::from(code);
    }
  };

  let Ok(operands) = line.operands();
  let unit = match operands.first() {
    Some(unit) => unit.as_str(),
    None => SOMETHING_OF_THE_DESKTOPS,
  };
  let Ok(()) = report(unit);

  ExitCode::SUCCESS
}

fn report(unit: &str) -> Result<(), Never> {
  #[cfg_attr(
    dylint_lib = "explicit026_env_read_once",
    allow(
      explicit026_env_read_once,
      reason = "systemd supplies the stopped unit's result to ExecStopPost"
    )
  )]
  let result = match std::env::var("SERVICE_RESULT") {
    Ok(result) => result,
    Err(_unset) => return Ok(()),
  };
  let Ok(exit_status) = exit_status();
  let Ok(described) = described(unit);
  let stopped = Stopped {
    unit,
    said: &described,
    exit_status: exit_status.as_deref(),
  };

  say_crash(stopped, &result)
}

fn exit_status() -> Result<Option<String>, Never> {
  #[cfg_attr(
    dylint_lib = "explicit026_env_read_once",
    allow(
      explicit026_env_read_once,
      reason = "systemd supplies the main process's exit status to ExecStopPost when available"
    )
  )]
  let exit_status = match std::env::var("EXIT_STATUS") {
    Ok(status) => Some(status),
    Err(std::env::VarError::NotPresent) => None,
    Err(std::env::VarError::NotUnicode(_)) => {
      console_core_logging::warn!("systemd supplied a non-UTF-8 exit status");

      None
    }
  };

  Ok(exit_status)
}

fn say_crash(stopped: Stopped<'_>, result: &str) -> Result<(), Never> {
  let Ok(crashed) = crashed(stopped, Some(result));
  let (kind, summary, body) = match crashed {
    Some((kind, summary, body)) => (kind, summary, body),
    None => return Ok(()),
  };
  let reasoned = format!("{body} ({result})");
  let Ok(said) = for_the_journal(
    &kind,
    Content {
      summary: &summary,
      body: &reasoned,
    },
  );
  let Ok(()) = console_notifications_client::LocalNotifications::run(journal(&said));
  let Ok(()) = console_core_logging::orbit::keep_crash(stopped.unit, format_args!("{said}"));
  let Ok(counting) = console_core_places::LocalPlaces::run(StatePath::counting(&kind));
  let Ok(again) = console_core_atomic_writes::LocalFiles::run(counting.again());
  let Ok(fault) = fault(
    Content {
      summary: &summary,
      body: &reasoned,
    },
    again,
  );

  match fault {
    Some(notification) => {
      let Ok(_) = console_notifications_client::LocalNotifications::run(raise(&notification));
    }
    None => {}
  }

  Ok(())
}

#[cfg(test)]
mod tests {
  use super::{Stopped, crashed};

  const BAR: Stopped<'static> = Stopped {
    unit: "console-bar.service",
    said: "Status bar",
    exit_status: None,
  };

  #[test]
  fn a_unit_that_was_stopped_on_purpose_says_nothing() {
    assert_eq!(crashed(BAR, Some("success")), Ok(None));
  }

  #[test]
  fn a_stop_with_no_reason_given_is_taken_as_a_clean_one() {
    assert_eq!(crashed(BAR, None), Ok(None));
  }

  #[test]
  fn a_unit_whose_condition_said_not_to_start_says_nothing() {
    assert_eq!(
      crashed(
        Stopped {
          unit: "console-warm.service",
          said: "The color of the screen, on a clock",
          exit_status: None,
        },
        Some("exec-condition")
      ),
      Ok(None),
    );
  }

  #[test]
  fn a_unit_that_fell_over_says_so_in_a_line_anyone_can_read() -> Result<(), &'static str> {
    let Ok(fell) = crashed(BAR, Some("exit-code"));
    let (kind, summary, body) = fell.ok_or("it did not fall")?;

    assert_eq!(kind, "unit-console-bar.service");
    assert_eq!(summary, "Status bar restarted");
    assert!(
      !summary.contains("console-bar.service"),
      "the top line names a unit: {summary}"
    );
    assert_eq!(body, "It quit unexpectedly.");

    Ok(())
  }

  #[test]
  fn a_unit_with_no_description_is_said_by_its_name() -> Result<(), &'static str> {
    let untitled = Stopped {
      unit: "something-else.service",
      said: "",
      exit_status: None,
    };
    let Ok(fell) = crashed(untitled, Some("exit-code"));
    let (_, summary, _) = fell.ok_or("it did not fall")?;

    assert!(summary.starts_with("something-else.service"), "{summary}");

    Ok(())
  }

  #[test]
  fn a_lock_without_an_unlock_method_reports_why_it_could_not_start() -> Result<(), &'static str>
  {
    let stopped = Stopped {
      unit: "console-lock.service",
      said: "Lock Screen",
      exit_status: Some("78"),
    };
    let Ok(report) = crashed(stopped, Some("exit-code"));
    let (_, summary, body) = report.ok_or("the missing unlock method was not reported")?;

    assert_eq!(summary, "Lock Screen unavailable");
    assert!(body.contains("no available unlock method"));

    Ok(())
  }

  #[test]
  fn one_unit_is_one_kind_however_many_ways_it_falls() -> Result<(), &'static str> {
    let Ok(exited) = crashed(BAR, Some("exit-code"));
    let Ok(signalled) = crashed(BAR, Some("signal"));
    let (one, _, _) = exited.ok_or("it did not fall")?;
    let (other, _, _) = signalled.ok_or("it did not fall")?;

    assert_eq!(one, other);

    Ok(())
  }
}
