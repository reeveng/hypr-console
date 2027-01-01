//! Exercise panel requests and wait for their reported milestones.

use console_core_time::Duration;
use std::io;
use std::os::unix::fs::FileTypeExt;
use std::path::Path;

use console_device_internal_programs::InternalProgram;
use console_core_never::Never;
use console_device_locations::Base;
use console_device_locations::LocalPlaces;
use console_operating_system::program_lifetime::alongside;
use console_panel_user_interface::completion::{ENVIRONMENT, Progress};
use console_operating_system_waiting::{Schedule, until_some_handed};

const POLL: Duration = Duration::from_millis(50);
const DEADLINE: Duration = Duration::from_secs(10);

pub struct Request<'a> {
  pub count: &'a str,
  pub save_to: &'a Path,
  pub program: &'a str,
  pub arguments: &'a [String],
}

pub fn run(request: Request<'_>) -> io::Result<()> {
  let count = request
    .count
    .parse::<u32>()
    .map_err(|fault| io::Error::new(io::ErrorKind::InvalidInput, fault))?;
  let Ok(runtime) = LocalPlaces::run(console_device_locations::runtime_or_user());
  let scratch = console_operating_system_temporary_directories::LocalTemporaryDirectories::run(
    console_operating_system_temporary_directories::private_under(&runtime, "panel-completion"),
  )
  .map_err(io::Error::other)?;

  let result = cycle(
    count,
    &scratch,
    &runtime,
    request.program,
    request.arguments,
  )
  .and_then(|()| {
    let Ok(configured) = LocalPlaces::run(Base::State.configured());
    let state = configured
      .ok_or_else(|| io::Error::other("XDG_STATE_HOME is missing from the staged session"))?;
    console_operating_system_atomic_writes::LocalFiles::run(console_operating_system_atomic_writes::filesystem::copy(
      state.join("console/waited.jsonl"),
      request.save_to,
    ))
    .map(|_| ())
  });

  result.and(console_test_desktop::session::remove_tree(&scratch))
}

struct RequestFilename(String);

impl From<u32> for RequestFilename {
  fn from(request: u32) -> Self {
    Self(request.to_string())
  }
}

impl AsRef<Path> for RequestFilename {
  fn as_ref(&self) -> &Path {
    Path::new(&self.0)
  }
}

fn cycle(
  count: u32,
  scratch: &Path,
  runtime: &Path,
  program: &str,
  arguments: &[String],
) -> io::Result<()> {
  let mut host = start_host()?;
  let socket = runtime
    .join(console_device_locations::APPLICATION)
    .join(console_panel_user_interface::handoff::SOCKET);
  let () = await_socket(&socket)?;
  let Ok(put_away) = InternalProgram::PutAway.name();
  let Ok(mut sending) = console_device_external_programs::command_for(program);
  sending.args(arguments);
  let Ok(mut close) = console_device_external_programs::command_for(put_away);
  let () = press_each(&mut sending, &mut close, count, scratch)?;

  stop_host(&mut host)
}

fn start_host() -> io::Result<console_operating_system::program_lifetime::BoundToParent> {
  let Ok(panels) = InternalProgram::Panels.name();

  console_operating_system::Effect::run(alongside(), &mut {
    let Ok(prepared_command) = console_device_external_programs::command_for(panels);
    prepared_command
  })
}

fn await_socket(socket: &Path) -> io::Result<()> {
  let Ok(schedule) = Schedule::asking_every(DEADLINE, POLL);
  let Ok(listening) =
    console_operating_system_waiting::clock::LiveClock::run(until_some_handed(schedule, &mut (), |()| {
      socket_ready(socket)
    }));
  let () = listening
    .ok_or_else(|| io::Error::other(format!("panel host did not bind {}", socket.display())))?;

  Ok(())
}

fn socket_ready(socket: &Path) -> Result<Option<()>, Never> {
  Ok(
    console_operating_system_atomic_writes::LocalFiles::run(
      console_operating_system_atomic_writes::filesystem::link_metadata(socket),
    )
    .is_ok_and(|file| file.file_type().is_socket())
    .then_some(()),
  )
}

fn press_each(
  sending: &mut std::process::Command,
  close: &mut std::process::Command,
  count: u32,
  scratch: &Path,
) -> io::Result<()> {
  for request in 0..count {
    let () = one_press(sending, close, scratch, request)?;
  }

  Ok(())
}

fn one_press(
  sending: &mut std::process::Command,
  close: &mut std::process::Command,
  scratch: &Path,
  request: u32,
) -> io::Result<()> {
  let completion = scratch.join(RequestFilename::from(request));
  sending.env(ENVIRONMENT, &completion);
  let _request = console_operating_system::Effect::run(alongside(), sending)?;
  let () = wait(&completion, Progress::Accepted)?;
  let () = wait(&completion, Progress::Visible)?;
  let closed =
    console_program_lifetime::Effect::run(console_program_lifetime::wait_for_exit(), close)?;

  closed_panel(&completion, &closed)
}

fn closed_panel(completion: &Path, closed: &std::process::ExitStatus) -> io::Result<()> {
  match closed.code() {
    Some(0) => wait(completion, Progress::Gone),
    Some(_) | None => Err(io::Error::other(format!("console-put-away: {closed}"))),
  }
}

fn stop_host(
  host: &mut console_operating_system::program_lifetime::BoundToParent,
) -> io::Result<()> {
  let _status = console_operating_system::program_lifetime::LocalSignals::run(
    host.terminate_and_wait(Duration::from_secs(2)),
  )?;

  Ok(())
}

fn wait(completion: &Path, wanted: Progress) -> io::Result<()> {
  let Ok(word) = wanted.word();
  let Ok(schedule) = Schedule::asking_every(DEADLINE, POLL);
  let Ok(mut clock) = console_operating_system_waiting::clock::LiveClock::started();
  let observed = console_operating_system_waiting::Effect::run(
    console_operating_system_waiting::until_some_handed_result(schedule, &mut (), |()| {
      seen(completion, wanted, &word)
    }),
    &mut clock,
  )?;

  observed.ok_or_else(|| {
    io::Error::new(
      io::ErrorKind::TimedOut,
      format!("panel did not report {word}"),
    )
  })
}

fn seen(completion: &Path, wanted: Progress, word: &str) -> io::Result<Option<()>> {
  let contents = match console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::read_text(completion),
  ) {
    Ok(contents) => contents,
    Err(cause) => return unread(cause),
  };
  let mut progress = contents.lines().flat_map(|line| {
    let Ok(progress) = Progress::read(line);

    progress
  });
  let observed = progress.find(|mark| match mark {
    Progress::Failed | Progress::Gone => true,
    Progress::Accepted | Progress::Visible => *mark == wanted,
  });

  reported(observed, wanted, word)
}

fn unread(cause: io::Error) -> io::Result<Option<()>> {
  match cause.kind().cmp(&io::ErrorKind::NotFound) {
    ::core::cmp::Ordering::Equal => Ok(None),
    ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => Err(cause),
  }
}

fn reported(observed: Option<Progress>, wanted: Progress, word: &str) -> io::Result<Option<()>> {
  match observed.map(|mark| (mark, (mark == wanted).then_some(()))) {
    Some((_, Some(()))) => Ok(Some(())),
    Some((mark, None)) => Err(io::Error::other(format!(
      "panel reported {mark:?} before {word}"
    ))),
    None => Ok(None),
  }
}
