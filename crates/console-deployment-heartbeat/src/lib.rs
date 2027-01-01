//! Hold a remote sleep inhibitor for the lifetime of a deployment or check.
//! The device sends a periodic heartbeat so a lost SSH connection eventually
//! releases the inhibitor. Older installations use the bundled shell fallback.

use console_core_never::Never;
use console_device_external_programs::ExternalCommand as _;
use console_device_external_programs::Program;
use console_device_external_programs::shell;
use console_device_internal_programs::InternalProgram;
use console_operating_system_sleep_inhibition::{
  Effect, InhibitReason, InhibitResult, Inhibitor, Staying,
};
use std::process::Stdio;
pub mod heartbeat;

const LEGACY_HEARTBEAT: &str = include_str!("scripts/legacy-heartbeat.sh");

fn remote_inhibitor(kept: InhibitReason) -> Result<String, Never> {
  let Ok(inhibit) = Program::SystemdInhibit.name();
  let Ok(console) = InternalProgram::Console.path();
  let Ok(what) = kept.what();
  let Ok(who) = kept.who();
  let Ok(why) = kept.why();
  let options = [
    format!("--what={what}"),
    format!("--who={who}"),
    format!("--why={why}"),
  ];
  let prefix = [inhibit, "--mode=block"]
    .into_iter()
    .chain(options.iter().map(String::as_str));
  let Ok(native) = shell::join(prefix.clone().chain([console, heartbeat::COMMAND]));

  Ok(match kept {
    InhibitReason::FromDeploying => {
      let Ok(sh) = Program::Sh.name();
      let interval = heartbeat::EVERY.as_secs().to_string();
      let Ok(legacy) =
        shell::join(prefix.chain([sh, "-c", LEGACY_HEARTBEAT, "heartbeat", &interval]));
      format!("{native}; code=$?; case $code in 2|127) {legacy} ;; *) exit \"$code\" ;; esac")
    }
    InhibitReason::FromStopping | InhibitReason::FromSleeping | InhibitReason::FromChecking => {
      native
    }
  })
}

#[must_use = "this effect does nothing until it is run"]
pub fn taking_on<InhibitorService: Inhibitor>(
  host: &str,
  kept: InhibitReason,
) -> impl Effect<InhibitResult, Never, InhibitorService> {
  move |inhibitor: &mut InhibitorService| {
    let Ok(mut asking) = Program::Ssh.command();
    let Ok(there) = remote_inhibitor(kept);
    let Ok(why) = kept.why();

    asking
      .args(["--", host, &there])
      .stdin(Stdio::piped())
      .stdout(Stdio::null())
      .stderr(Stdio::null());

    Ok(match inhibitor.start(&mut asking) {
      Ok(holding) => InhibitResult::Acquired(Staying::new(holding)),
      Err(fault) => InhibitResult::Failed(format!(
        "{host} could not be asked to stay up ({fault}), so it may sleep while {why}"
      )),
    })
  }
}
