//! Power actions run in a separate process so they outlive the Settings panel.

use std::io;
use std::process::ExitCode;

use console_device_external_programs::ExternalCommand as _;
use console_device_external_programs::{LocalPrograms, Program, Programs};
use console_device_internal_programs::InternalCommand as _;
use console_device_internal_programs::InternalProgram;
use console_device_internal_programs::LocalInternalPrograms;
use console_core_never::Never;
use console_core_state_machine::{
  EffectDependencies, Service, SingleEffectMachine, SingleTransition,
};
use console_core_words::Words;
use console_notifications_client::Application;
use console_notifications_client::saying::{Content, LiveNotification, report};
use console_panel_user_interface::page::{ActionOutcome, Aside, Handler, Row};
use console_program_contract::Command;

pub const FLAG: &str = "--power-action";
const APPLICATION: Application = Application("Settings");

#[derive(Clone, Copy, Debug, PartialEq, Eq, Words)]
pub enum Request {
  #[words(
    word = "sleep",
    verb = "sleep",
    about = "put the device to sleep",
    label = "Sleep",
    failure = "Could not put the device to sleep"
  )]
  Sleep,
  #[words(
    word = "hibernate",
    verb = "hibernate",
    about = "hibernate",
    label = "Hibernate Now",
    failure = "Could not hibernate"
  )]
  Hibernate,
  #[words(
    word = "restart",
    verb = "reboot",
    about = "restart",
    label = "Restart",
    failure = "Could not restart"
  )]
  Restart,
  #[words(
    word = "shut-down",
    verb = "poweroff",
    about = "shut down",
    label = "Shut Down",
    failure = "Could not shut down"
  )]
  ShutDown,
  #[words(
    word = "log-out",
    verb = "logout",
    about = "log out",
    label = "Log Out",
    failure = "Could not log out"
  )]
  LogOut,
  #[words(
    word = "lock",
    verb = "start",
    about = "lock the device",
    label = "Lock Now",
    failure = "Could not lock the device"
  )]
  Lock,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Outcome {
  Accepted,
  Failed,
}

#[derive(Debug)]
enum Phase {
  PausingMusic,
  Requesting(Request),
  ReportingFailure,
  Finished(Outcome),
}

enum Reply {
  MusicPauseFinished,
  PowerFinished(io::Result<()>),
  FailureReported,
}

#[derive(Debug)]
enum Effect {
  PauseMusic,
  RequestPower(Request),
  ReportFailure { request: Request, fault: io::Error },
}

impl EffectDependencies for Effect {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::PauseMusic => &[Service::MediaPlayer, Service::Notifications],
      Self::RequestPower(request) => return request.services(),
      Self::ReportFailure { .. } => &[Service::Notifications],
    })
  }
}

struct Power;

type Turn = SingleTransition<Phase, Effect>;

#[doc = "Reject unknown services."]
#[doc = "Owner = Power settings command"]
#[doc = "Lifetime = 1 power request"]
#[doc = "Cost = 1 power operation with at most one pause and one failure report"]
#[doc = "Failure = Power errors trigger a report."]
#[doc = "Recovery = Acknowledge the report and finish the request."]
#[doc = "Late events = Only the expected phase accepts a reply."]
#[doc = "Authorize Initialize by power controls -> PauseMusic, RequestPower"]
#[doc = "Authorize MusicPauseFinished by music controller -> RequestPower"]
#[doc = "Authorize PowerFinished by power provider -> ReportFailure"]
#[doc = "Authorize FailureReported by notifications -> none"]
impl SingleEffectMachine for Power {
  type Input = Request;
  type State = Phase;
  type Request = Reply;
  type Effect = Effect;

  fn initialize(input: &Request, _previous: Option<Phase>) -> Result<Turn, Never> {
    Ok(match *input {
      Request::Sleep => Turn {
        state: Phase::PausingMusic,
        effect: Some(Effect::PauseMusic),
      },
      request @ (Request::Hibernate
      | Request::Restart
      | Request::ShutDown
      | Request::LogOut
      | Request::Lock) => {
        let Ok(turn) = requesting(request);
        turn
      }
    })
  }

  fn handle(state: Phase, reply: Reply) -> Result<Turn, Never> {
    Ok(match (state, reply) {
      (Phase::PausingMusic, Reply::MusicPauseFinished) => {
        let Ok(turn) = requesting(Request::Sleep);
        turn
      }
      (Phase::Requesting(request), Reply::PowerFinished(Err(fault))) => Turn {
        state: Phase::ReportingFailure,
        effect: Some(Effect::ReportFailure { request, fault }),
      },
      (Phase::Requesting(_), Reply::PowerFinished(Ok(()))) => Turn {
        state: Phase::Finished(Outcome::Accepted),
        effect: None,
      },
      (Phase::ReportingFailure, Reply::FailureReported) => Turn {
        state: Phase::Finished(Outcome::Failed),
        effect: None,
      },
      (waiting @ Phase::PausingMusic, Reply::PowerFinished(_) | Reply::FailureReported)
      | (waiting @ Phase::Requesting(_), Reply::MusicPauseFinished | Reply::FailureReported)
      | (
        waiting @ Phase::ReportingFailure,
        Reply::MusicPauseFinished | Reply::PowerFinished(_),
      )
      | (waiting @ Phase::Finished(_), _) => Turn {
        state: waiting,
        effect: None,
      },
    })
  }
}

fn requesting(request: Request) -> Result<Turn, Never> {
  Ok(Turn {
    state: Phase::Requesting(request),
    effect: Some(Effect::RequestPower(request)),
  })
}

pub fn row(request: Request) -> Result<Row, Never> {
  let Ok(label) = request.label();
  let Ok(word) = request.word();
  let Ok(command) = Command::internal(InternalProgram::SettingsPanel, &[FLAG, word]);
  let Ok(chosen) = Handler::call(move |_| {
    match console_panel_user_interface::running::pressed(
      console_panel_user_interface::running::start_in_background(&command),
    ) {
      Ok(()) => ActionOutcome::Close,
      Err(fault) => {
        let Ok(()) = request.report(&fault.to_string());

        ActionOutcome::Stay
      }
    }
  });

  Row::new(label, Aside(""), chosen)
}

impl Request {
  fn services(self) -> Result<&'static [Service], Never> {
    Ok(match self {
      Self::Lock => &[Service::Session, Service::Process, Service::Notifications],
      Self::LogOut => &[Service::Session, Service::Process],
      Self::Sleep => &[
        Service::Power,
        Service::Process,
        Service::Notifications,
        Service::Session,
      ],
      Self::Hibernate => &[Service::Power, Service::Process, Service::Notifications],
      Self::Restart | Self::ShutDown => &[Service::Power, Service::Process],
    })
  }

  fn show_progress(self, progress: &mut LiveNotification) -> Result<(), Never> {
    match self {
      Self::Lock => console_notifications_client::saying::Effect::run(
        LiveNotification::update("Locking the device…"),
        progress,
      ),
      Self::Sleep | Self::Hibernate => console_notifications_client::saying::Effect::run(
        LiveNotification::update("Preparing to sleep…"),
        progress,
      ),
      Self::Restart | Self::ShutDown | Self::LogOut => Ok(()),
    }
  }

  pub fn run(self) -> Result<ExitCode, Never> {
    const MAX_EFFECTS: u32 = 3;
    let Ok(first) = Power::initialize(&self, None);
    let Ok(mut progress) = LiveNotification::new(APPLICATION);
    let finished = Power::run_effects(first, MAX_EFFECTS, &mut progress, |notice, effect| {
      let Ok(reply) = carry_out(notice, effect);

      reply
    });

    Ok(match finished {
      Ok(Phase::Finished(Outcome::Accepted)) => ExitCode::SUCCESS,
      Ok(Phase::Finished(Outcome::Failed)) => ExitCode::FAILURE,
      Ok(incomplete @ (Phase::PausingMusic | Phase::Requesting(_) | Phase::ReportingFailure)) => {
        let Ok(()) = self.report(&format!("The power request stopped in {incomplete:?}"));

        ExitCode::FAILURE
      }
      Err(pending) => {
        let Ok(()) = self.report(&format!(
          "The power request still had {:?} pending",
          pending.effect
        ));

        ExitCode::FAILURE
      }
    })
  }

  #[must_use = "this effect does nothing until it is run"]
  fn perform<Dependency: Programs>(
    self,
  ) -> impl console_device_external_programs::Effect<(), io::Error, Dependency> {
    move |programs: &mut Dependency| self.request_power(programs)
  }

  fn request_power(self, programs: &mut impl Programs) -> io::Result<()> {
    let Ok(mut command) = self.command();
    let output = programs.capture(&mut command)?;

    match output.status.code() {
      Some(0) => Ok(()),
      Some(_) | None => {
        let Ok(said) = failure_detail(&output);
        Err(io::Error::other(said))
      }
    }
  }

  fn command(self) -> Result<std::process::Command, Never> {
    let Ok(verb) = self.verb();

    match self {
      Self::Sleep => systemctl(&[verb]),
      Self::Lock => systemctl(&["--user", verb, console_device_lock_configuration::LOCK_SERVICE]),
      Self::Hibernate => resume(&[verb]),
      Self::Restart | Self::ShutDown | Self::LogOut => {
        resume(&["finish", "--show-progress", verb])
      }
    }
  }

  fn report(self, body: &str) -> Result<(), Never> {
    let Ok(summary) = self.failure();

    console_notifications_client::LocalNotifications::run(report(
      APPLICATION,
      "power-settings",
      Content { summary, body },
    ))
  }
}

fn carry_out(progress: &mut LiveNotification, effect: Effect) -> Result<Reply, Never> {
  Ok(match effect {
    Effect::PauseMusic => {
      let Ok(()) = console_notifications_client::saying::Effect::run(
        LiveNotification::update("Pausing music…"),
        progress,
      );
      let Ok(()) =
        console_music_client::player::LocalPlayer::run(console_music_client::player::pause());

      Reply::MusicPauseFinished
    }
    Effect::RequestPower(request) => {
      let Ok(()) = request.show_progress(progress);

      match request {
        Request::Sleep => {
          use console_operating_system::recovery::{self, Reason};
          let Ok(()) =
            recovery::best_effort(Reason::Sleep, console_core_time::Duration::from_secs(2));
        }
        Request::Hibernate
        | Request::Restart
        | Request::ShutDown
        | Request::LogOut
        | Request::Lock => {}
      }

      Reply::PowerFinished(LocalPrograms::run(request.perform()))
    }
    Effect::ReportFailure { request, fault } => {
      let Ok(()) = request.report(&fault.to_string());

      Reply::FailureReported
    }
  })
}

fn failure_detail(output: &std::process::Output) -> Result<String, Never> {
  let said = match std::str::from_utf8(&output.stderr) {
    Ok(details) => match details.trim() {
      "" => output.status.to_string(),
      detail => detail.to_owned(),
    },
    Err(_invalid) => format!("{} (diagnostics were not UTF-8)", output.status),
  };

  Ok(said)
}

fn systemctl(arguments: &[&str]) -> Result<std::process::Command, Never> {
  let Ok(mut command) = Program::Systemctl.command();
  command.args(arguments);
  Ok(command)
}

fn resume(arguments: &[&str]) -> Result<std::process::Command, Never> {
  let Ok(mut command) = LocalInternalPrograms::run(InternalProgram::Resume.command());
  command.args(arguments);
  Ok(command)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn finishing_a_session_and_locking_use_their_own_command_arguments() {
    for (request, action) in [
      (Request::Restart, "reboot"),
      (Request::ShutDown, "poweroff"),
      (Request::LogOut, "logout"),
    ] {
      let Ok(command) = request.command();
      assert!(command.get_args().eq(["finish", "--show-progress", action]));
    }

    let Ok(lock) = Request::Lock.command();
    assert!(
      lock
        .get_args()
        .eq(["--user", "start", console_device_lock_configuration::LOCK_SERVICE])
    );
  }

  #[test]
  fn hibernating_keeps_the_live_session_intact() {
    let Ok(first) = Power::initialize(&Request::Hibernate, None);
    assert!(matches!(
      first.effect,
      Some(Effect::RequestPower(Request::Hibernate))
    ));
    let Ok(command) = Request::Hibernate.command();
    assert!(command.get_args().eq(["hibernate"]));
  }

  #[test]
  fn sleep_uses_the_system_sleep_policy() {
    let Ok(command) = Request::Sleep.command();
    assert!(command.get_args().eq(["sleep"]));
    let settings = include_str!("../../../files/etc/systemd/logind.conf.d/60-console.conf");

    for expected in [
      "SleepOperation=suspend-then-hibernate suspend",
      "HandleLidSwitch=sleep",
      "HandleLidSwitchExternalPower=sleep",
    ] {
      assert!(settings.lines().any(|line| line == expected));
    }
  }

  #[test]
  fn sleep_waits_for_music_before_requesting_sleep_and_reports_a_refusal() {
    let Ok(first) = Power::initialize(&Request::Sleep, None);
    assert!(matches!(first.effect, Some(Effect::PauseMusic)));

    let Ok(second) = Power::handle(first.state, Reply::MusicPauseFinished);
    assert!(matches!(
      second.effect,
      Some(Effect::RequestPower(Request::Sleep))
    ));

    let denied = io::Error::other("sleep inhibited");
    let Ok(third) = Power::handle(second.state, Reply::PowerFinished(Err(denied)));
    assert!(matches!(
      third.effect,
      Some(Effect::ReportFailure {
        request: Request::Sleep,
        ..
      })
    ));

    let Ok(finished) = Power::handle(third.state, Reply::FailureReported);
    assert!(matches!(finished.state, Phase::Finished(Outcome::Failed)));
    assert!(finished.effect.is_none());
  }
}
