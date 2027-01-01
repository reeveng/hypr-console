//! A transient user service opens browser windows outside the OBS monitor's sandbox.

mod holds;
mod host;
mod log_changes;
mod obs;

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use console_operating_system_atomic_writes::{gone, whole_with_folders};
use console_core_computer_concepts::Equality;
use console_device_locations::{Locations, application_runtime};
use console_core_state_machine::Never;
use console_operating_system::Effect;
use console_operating_system::program_runtime::{self, Clock, Interpreter, Subscribed, Tell};
use console_program_contract::Event;
use console_device_stream_privacy_service::{
  DesktopEffect, Inhibition, Obs, Observation, Output, StreamPrivacy,
};

use holds::{Holds, Protection};
use host::{Host, LocalHost};
use obs::{LogFiles, Logs};

fn main() -> ExitCode {
  let Ok(code) = serve::<LocalHost>(Path::new("/proc"))
    .provide_default()
    .run(&mut ());

  code
}

#[must_use = "this effect does nothing until it is run"]
fn serve<Dependency: Host>(processes: &Path) -> impl Effect<ExitCode, Never, Dependency> {
  move |host: &mut Dependency| {
    let Ok(runtime) = application_runtime().run(host.places());
    let runtime_dir = match runtime {
      Some(dir) => dir,
      None => {
        console_core_logging::error!("XDG_RUNTIME_DIR is required for the OBS status applet");

        return Ok(ExitCode::FAILURE);
      }
    };
    let Ok(uid) = host.places().user_id();
    let mut desktop = Desktop {
      host,
      processes,
      logs: Logs::default(),
      uid,
      holds: Holds::default(),
      path: runtime_dir.join("bar-applets/obs.txt"),
      published: None,
      observing_error: None,
      notification_error: None,
      screen_error: None,
      publishing_error: None,
    };

    program_runtime::run::<StreamPrivacy, _>("stream-privacy", &()).run(&mut desktop)
  }
}

struct Desktop<'host, Dependency> {
  host: &'host mut Dependency,
  processes: &'host Path,
  logs: Logs,
  uid: u32,
  holds: Holds,
  path: PathBuf,
  published: Option<&'static str>,
  observing_error: Option<String>,
  notification_error: Option<String>,
  screen_error: Option<String>,
  publishing_error: Option<String>,
}

impl<Dependency: Host> Interpreter for Desktop<'_, Dependency> {
  type Event = Observation;
  type Effect = DesktopEffect;
  type Error = Never;

  fn listen(&mut self, tell: Tell<Observation>) -> Result<Subscribed, Never> {
    Ok(match self.logs.watch(tell) {
      Ok(()) => Subscribed::Yes,
      Err(fault) => {
        console_core_logging::warn!("watching OBS logs: {fault}");
        Subscribed::No
      }
    })
  }

  fn interpret(
    &mut self,
    effect: &DesktopEffect,
    _: &Clock,
  ) -> Result<Vec<Event<Observation>>, Never> {
    let Ok(()) = match *effect {
      DesktopEffect::Observe => return self.observe(),
      DesktopEffect::SwitchBrowser => self.switch_browser(),
      DesktopEffect::Hold(target) => self.hold(target),
      DesktopEffect::Release => self.release(),
      DesktopEffect::Publish(obs) => self.publish(obs),
    };

    Ok(Vec::new())
  }

  fn finish(&mut self) -> Result<(), Never> {
    let Ok(()) = self.logs.stop_watching();
    let Ok(()) = self.release();
    self.publish(Output::Closed)
  }
}

impl Protection {
  fn label(self) -> Result<&'static str, Never> {
    Ok(match self {
      Self::Protected => "live",
      Self::Limited => "limited",
    })
  }
}

impl<Dependency: Host> Desktop<'_, Dependency> {
  fn observe(&mut self) -> Result<Vec<Event<Observation>>, Never> {
    let observed = self
      .logs
      .read(self.processes, self.uid)
      .run(self.host.files());
    let Ok(()) = report("read OBS state", &mut self.observing_error, &observed);
    let obs = match observed {
      Ok(obs) => obs,
      Err(_reported) => Obs::UNREADABLE,
    };

    Ok(vec![Event::Custom(Observation::State(obs))])
  }

  fn hold(&mut self, target: Inhibition) -> Result<(), Never> {
    let (bus, clock) = self.host.session();

    match target {
      Inhibition::Notifications => {
        let held = self.holds.notifications(clock).run(bus);
        report("silence notifications", &mut self.notification_error, &held)
      }
      Inhibition::Screen => {
        let held = self.holds.screen(clock).run(bus);
        report("inhibit screen idle", &mut self.screen_error, &held)
      }
    }
  }

  fn switch_browser(&mut self) -> Result<(), Never> {
    match self.host.open_private_window() {
      Ok(()) => {}
      Err(fault) => console_core_logging::warn!("could not switch browser context: {fault}"),
    }

    Ok(())
  }

  fn release(&mut self) -> Result<(), Never> {
    let Ok(()) = self.holds.release();
    self.notification_error = None;
    self.screen_error = None;

    Ok(())
  }

  fn state(&self, streaming: Output) -> Result<&'static str, Never> {
    Ok(match streaming {
      Output::Closed => "",
      Output::Idle => "idle",
      Output::Invalid => "unavailable",
      Output::Active => {
        let Ok(protection) = self.holds.protection();
        let Ok(label) = protection.label();
        label
      }
    })
  }

  fn publish(&mut self, streaming: Output) -> Result<(), Never> {
    let Ok(state) = self.state(streaming);

    match Equality::from(self.published == Some(state)) {
      Equality::Equal => {
        return Ok(());
      }
      Equality::Unequal => {}
    }

    self.write_status(state)
  }

  fn write_status(&mut self, state: &'static str) -> Result<(), Never> {
    let result = match state {
      "" => gone(&self.path)
        .run(self.host.files().files())
        .map_err(|fault| fault.to_string()),
      _ => whole_with_folders(&self.path, state.as_bytes())
        .run(self.host.files().files())
        .map_err(|fault| fault.to_string()),
    };
    let Ok(()) = report("publish OBS status", &mut self.publishing_error, &result);

    match result {
      Ok(()) => {
        self.published = Some(state);
        Ok(())
      }
      Err(_retry_on_next_observation) => Ok(()),
    }
  }
}

fn report<T, E: std::fmt::Display>(
  action: &str,
  previous: &mut Option<String>,
  result: &Result<T, E>,
) -> Result<(), Never> {
  let current = {
    let Ok(selected) = report_fault(result);
    selected
  };

  match Equality::from(current == *previous) {
    Equality::Unequal => match current.as_deref() {
      Some(fault) => console_core_logging::warn!("could not {action}: {fault}"),
      None => {}
    },
    Equality::Equal => return Ok(()),
  }

  *previous = current;
  Ok(())
}

fn report_fault<T, E: std::fmt::Display>(result: &Result<T, E>) -> Result<Option<String>, Never> {
  Ok(match result {
    Ok(_value) => None,
    Err(fault) => Some(fault.to_string()),
  })
}
