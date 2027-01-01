//! Deliver queued diagnostics to the configured Orbit space.

use std::{
  ffi::OsString,
  io::{self, Write},
  path::Path,
  process::{Command, Output, Stdio},
};

use console_device_external_programs::ExternalCommand as _;
use console_device_external_programs::Program;
use console_core_logging::orbit::{Destination, LocalOrbit};
use console_device_locations::LocalPlaces;
use console_program_lifetime::Effect;

pub(super) fn upload() -> io::Result<()> {
  let configured = LocalOrbit::run(Destination::configured())?;
  let destination = match configured {
    Some(destination) => destination,
    None => return Ok(()),
  };
  let Ok(queued) = LocalPlaces::run(destination.outbox());

  match queued {
    Some(outbox) => LocalOrbit::run(
      outbox.send_pending(|report| send(&destination, report).run(&mut LocalUpload)),
    ),
    None => Ok(()),
  }
}

trait UploadTransport {
  fn exchange(
    &mut self,
    command: &mut Command,
    authorization: &str,
  ) -> io::Result<(Output, io::Result<()>)>;
}

struct LocalUpload;

impl UploadTransport for LocalUpload {
  fn exchange(
    &mut self,
    command: &mut Command,
    authorization: &str,
  ) -> io::Result<(Output, io::Result<()>)> {
    let mut running = console_program_lifetime::let_go().run(command)?;
    let Ok(input) = running.take_stdin();
    let written = match input {
      Some(mut stdin) => writeln!(stdin, "{authorization}"),
      None => Err(io::Error::new(
        io::ErrorKind::BrokenPipe,
        "curl did not open its input",
      )),
    };
    let response = console_program_lifetime::LocalChildren::run(running.wait_with_output())?;

    Ok((response, written))
  }
}

#[must_use = "this effect does nothing until it is run"]
fn send<'request, Dependency: UploadTransport>(
  destination: &'request Destination,
  report: &'request Path,
) -> impl Effect<(), io::Error, Dependency> + 'request {
  move |transport: &mut Dependency| upload_report(destination, report, transport)
}

fn upload_report(
  destination: &Destination,
  report: &Path,
  transport: &mut impl UploadTransport,
) -> io::Result<()> {
  let mut file = OsString::from("@");
  file.push(report);
  let Ok(endpoint) = destination.endpoint();
  let Ok(authorization) = destination.authorization();
  let Ok(mut command) = Program::Curl.command();
  command
    .args([
      "--disable",
      "--silent",
      "--proto",
      "=https",
      "--max-time",
      "8",
      "--header",
      "Content-Type: application/x-sentry-envelope",
      "--header",
      "@-",
      "--output",
      "/dev/null",
      "--write-out",
      "%{http_code}",
      "--data-binary",
    ])
    .arg(file)
    .args(["--", endpoint])
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .stderr(Stdio::null());
  let (response, written) = transport.exchange(&mut command, &authorization)?;
  let Ok(status) = upload_report_from_utf(&response);

  match (status, response.status.success()) {
    (Some(200..=299), true) => written,
    (None | Some(0), _) => Err(io::Error::from(io::ErrorKind::NotConnected)),
    (Some(code), _) => Err(io::Error::other(format!(
      "Orbit upload returned HTTP {code}"
    ))),
  }
}

fn upload_report_from_utf(response: &Output) -> Result<Option<u16>, console_core_never::Never> {
  Ok(match std::str::from_utf8(&response.stdout) {
    Ok(code) => match code.parse::<u16>() {
      Ok(status) => Some(status),
      Err(_not_status) => None,
    },
    Err(_invalid_status_bytes) => None,
  })
}
