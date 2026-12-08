//! Where the words come from, one subscription each.
//!
//! The one that is left out is left out for a reason rather than for want of an
//! afternoon. A source is held on the first `listen` for its event group and
//! never before, so an event group no one is listening to costs nothing at all:
//! what decides whether one belongs here is whether the thing that says a
//! change has happened already exists as a program, not whether anyone is
//! asking yet. What an event group with no source does is say so on the journal
//! and hand out nothing, which is an event group that is quiet rather than a
//! pool that is broken.
//!
//! **`Units` has no source because nothing on this machine emits one.** systemd
//! sends `UnitNew`, `JobRemoved` and the rest only while some connection is
//! holding a `Subscribe` open, and a monitor sees what is sent rather than
//! asking for it -- so a `busctl monitor` here would sit watching a bus that
//! stays silent and report a machine where no unit ever changes, which is worse
//! than an event group that says it is quiet. What it wants is a connection
//! that subscribes and stays, and that is a program rather than a line in this
//! file.
//!
//! **`Path` is a folder, and the kernel is its source.** Every other event
//! group here is one watcher for the whole machine; a path is a watcher per
//! path, and that fits the same shape because an `EventGroup::Path` names its
//! folder: two folders are two event groups, held once each like any other.
//! `watching` is the watcher. A path that is not absolute is not a folder
//! anyone can mean, and is refused rather than read against wherever the pool
//! was started.
//!
//! Nothing a program says is passed on. There was one event group a program
//! could publish on, a download finishing, and it was a program speaking for
//! the machine about one kind of change; the folder the download landed in says
//! the same thing now, for every kind of change and every program, and a pool
//! that took words from programs was a pool that had to decide which of them to
//! believe.
//!
//! **What the bus watches is narrowed where it is asked rather than where it is
//! read.** `busctl monitor` given a name is not filtered to that name -- traffic
//! to the music player turns up in a monitor of the notification service -- so
//! without a match the pool would relay every message on the session bus to
//! whoever asked about notifications. The match is the pool spelling what it *asks*,
//! which is its own business the way `pactl subscribe` and `nmcli monitor`
//! already are; what an answer means is still the subscriber's, and the names
//! are exported so that the one filter that reads them does not spell them a
//! second time.
//!
//! **Bluetooth is a connection of the pool's own, like the compositor.** It
//! was `gdbus monitor --dest org.bluez`, because `busctl --system monitor`
//! asks the bus to make it a monitor and the system bus answers that for root
//! alone, and gdbus asked for nothing so large: an ordinary match for the
//! signals one name sends, which any connection may add. That is still what
//! is asked -- `console-bus` adds the same match itself now -- and `bluetooth`
//! reads each signal as the message it is rather than as gdbus's printing of
//! it, which is also where the last of the narrowing happens: a match rule
//! cannot say which keys a changed dictionary holds.
//!
//! **The Wi-Fi is NetworkManager's scan signals on the system bus.**
//! `nmcli monitor` is `Network`, and it says a device connected and never how
//! strong anything is. What the bus says that it does not is every access
//! point's strength and the moment a scan finished, which is when a list of
//! what is in range is new. The Wi-Fi group sends a scan completion separately
//! so the bar's `Network` subscription can keep updating connection state.
//!
//! **The battery is the kernel's `power_supply` uevents, which is a netlink
//! socket.** `udevadm monitor` on the subsystem rather than on a name, because
//! what changes when this device is plugged in is a USB-C supply one day and
//! the adapter another. It is the one source here that is not a socket in the
//! runtime directory or a bus, and so the one that asked the unit for
//! `AF_NETLINK`, which is a socket to the kernel and still no way off this
//! machine. UPower would have said the same thing on the bus, and it is not in
//! `[packages]`: a daemon installed so that one line could be read from it is a
//! daemon polling the battery so that nothing here has to, which is what the
//! bar's tick already is.
//!
//! **A source that is someone else's program is started `alongside`.** The
//! pool is the only thing holding it, so it dies when the pool does -- by a
//! death signal and by a drop, because a pool that was killed outright must not
//! leave a `pactl subscribe` behind it. Leaving one behind is the exact fault
//! this crate exists to end, and it would be a poor joke to commit it here.
//!
//! **What a source says is not read.** `pactl subscribe` writes a line per
//! event and the line is passed on whole; whoever asked for `Sound` is the one
//! that knows a sink from a source, and the pool that decided would be
//! deciding for every listener at once.
//!
//! What the sound was watched doing, under the unit's own confinement rather
//! than in a shell. `PrivateDevices=yes` and `RestrictAddressFamilies=AF_UNIX`
//! do not stop it: `pactl` reaches the server over a socket in the runtime
//! directory and never opens `/dev/snd`, so the sandbox the pool already had
//! is the sandbox this runs in. Killed outright it is started again and
//! whoever was listening goes on hearing without reconnecting, because the
//! reaching-again is on this side of the pool rather than the far side. And a
//! pool killed with `-9` leaves nothing behind, which was the thing to check
//! rather than assume.

use std::fmt;
use std::fs::File;
use std::io::{self, BufReader};
use std::ops::ControlFlow;
use std::os::fd::{AsFd, OwnedFd};
use std::process::{Command, Stdio};
use std::sync::mpsc::SyncSender;
use std::time::Duration;

use console_bus::cli;
use console_bus::connection::Effect;
use console_bus::connection::{Bus, ConnectionError};
use console_bus::messages::Message;
use console_compositor::LocalCompositor;
use console_core_bounded_reads::{Line, LineEnding, LinePart, ReadError};
use console_core_effect::{Cause, Clock, Exit, LiveClock, Scope, acquire_release};
use console_core_external_programs::Program;
use console_core_never::Never;
use console_core_reconnect::{Round, retry_with};
use console_core_text_encodings::decode;
use console_operating_system_linux::latch::{self, Ready, Wakeups};
use console_operating_system_linux::program_lifetime::{
  BoundToParent, alongside, read_line_until,
};
use console_operating_system_linux::unix_stream::Transfer;
use console_program_contract::{Change, EventGroup};

use crate::serving::Publisher;

type Run = Box<dyn FnOnce() -> Exit<(), io::Error> + Send>;

pub struct Worker {
  stop: File,
  run: Run,
}

pub(crate) type Workers = Scope<File, (), io::Error, Origin>;

impl Worker {
  pub(crate) fn new(
    stop: File,
    run: impl FnOnce() -> Exit<(), io::Error> + Send + 'static,
  ) -> Result<Self, Never> {
    Ok(Self {
      stop,
      run: Box::new(run),
    })
  }

  pub(crate) fn fork_in(self, scope: &mut Workers, name: Origin) -> io::Result<()> {
    console_program_lifetime::threads::LocalThreads::run(
      scope.fork_scoped(name, self.stop, self.run),
    )
  }
}

pub(crate) type Attempt = Result<Round, Cause<io::Error>>;

#[derive(Debug)]
pub enum Origin {
  Group(EventGroup),
  Workspace,
}

impl fmt::Display for Origin {
  fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Group(group) => write!(to, "{group:?}"),
      Self::Workspace => to.write_str("workspace"),
    }
  }
}

pub enum Subscribed {
  Yes,
  No,
  Worker(Worker),
}

pub const NOTIFICATIONS: &str = "org.freedesktop.Notifications";

pub const APPLICATION: &str = "console.Notifications";

pub const PLAYERS: &str = "/org/mpris/MediaPlayer2";

pub(crate) const SOURCE_FRAME_BYTES: u32 = 1 << 20;
const CHILD_CLEANUP_TIME: Duration = Duration::from_secs(1);

pub fn handed_to(
  waiting: Option<&SyncSender<Publisher>>,
  wanted: &EventGroup,
  event_group: &EventGroup,
  say: Publisher,
) -> io::Result<Subscribed> {
  Ok(match (event_group == wanted, waiting) {
    (true, Some(waiting_2)) => match waiting_2.send(say) {
      Ok(()) => Subscribed::Yes,
      Err(_nobody_waiting_any_more) => Subscribed::No,
    },
    (true, None) | (false, _) => Subscribed::No,
  })
}

pub trait SourceStarter {
  fn clock(&mut self) -> Result<LiveClock, Never>;

  fn subscribe(
    &mut self,
    clock: LiveClock,
    event_group: &EventGroup,
    say: Publisher,
  ) -> io::Result<Subscribed>;
}

pub struct LocalSources;

impl LocalSources {
  pub fn run<Value, Error>(effect: impl Effect<Value, Error, Self>) -> Result<Value, Error> {
    effect.run(&mut Self)
  }
}

impl SourceStarter for LocalSources {
  fn clock(&mut self) -> Result<LiveClock, Never> {
    LiveClock::started()
  }

  fn subscribe(
    &mut self,
    clock: LiveClock,
    event_group: &EventGroup,
    say: Publisher,
  ) -> io::Result<Subscribed> {
    hold_with(clock, event_group, say)
  }
}

#[must_use]
pub fn hold<Dependency: SourceStarter>(
  event_group: &EventGroup,
  say: Publisher,
) -> impl Effect<Subscribed, io::Error, Dependency> {
  move |sources: &mut Dependency| {
    let Ok(clock) = sources.clock();
    sources.subscribe(clock, event_group, say)
  }
}

#[must_use]
pub(crate) fn hold_at<Dependency: SourceStarter>(
  clock: LiveClock,
  event_group: &EventGroup,
  say: Publisher,
) -> impl Effect<Subscribed, io::Error, Dependency> {
  move |sources: &mut Dependency| sources.subscribe(clock, event_group, say)
}

pub(crate) fn hold_with(
  clock: LiveClock,
  event_group: &EventGroup,
  say: Publisher,
) -> io::Result<Subscribed> {
  match event_group {
    EventGroup::Compositor => crate::compositor::start(
      clock,
      || LocalCompositor::run(console_onscreen::events()),
      say,
    )
    .map(Subscribed::Worker),
    EventGroup::Sound => command(
      clock,
      EventGroup::Sound,
      || event_command(Program::Pactl, &["subscribe"]),
      say,
    )
    .map(Subscribed::Worker),
    EventGroup::Network => command(
      clock,
      EventGroup::Network,
      || event_command(Program::Nmcli, &["monitor"]),
      say,
    )
    .map(Subscribed::Worker),
    EventGroup::Wifi => {
      latch::LocalWakeups::run(crate::wifi::hold(clock, say)).map(Subscribed::Worker)
    }
    EventGroup::Bluetooth => {
      latch::LocalWakeups::run(crate::bluetooth::hold(clock, say)).map(Subscribed::Worker)
    }
    EventGroup::Battery => command(
      clock,
      EventGroup::Battery,
      || {
        event_command(
          Program::Udevadm,
          &["monitor", "--udev", "--subsystem-match=power_supply"],
        )
      },
      say,
    )
    .map(Subscribed::Worker),
    EventGroup::Notifications => {
      let rules = [
        format!("--match=interface={NOTIFICATIONS}"),
        format!("--match=interface={APPLICATION}"),
      ];

      command(
        clock,
        EventGroup::Notifications,
        move || cli::monitor_session(&rules),
        say,
      )
      .map(Subscribed::Worker)
    }
    EventGroup::Player => {
      let rules = [format!("--match=path={PLAYERS}")];

      command(
        clock,
        EventGroup::Player,
        move || cli::monitor_session(&rules),
        say,
      )
      .map(Subscribed::Worker)
    }
    EventGroup::Units => Ok(Subscribed::No),
    EventGroup::Path(folder) => match folder.is_absolute().then_some(folder) {
      Some(absolute) => {
        latch::LocalWakeups::run(crate::watching::watch(clock, absolute.clone(), say))
          .map(Subscribed::Worker)
      }
      None => Ok(Subscribed::No),
    },
  }
}

fn event_command(program: Program, arguments: &[&str]) -> Result<Command, Never> {
  let Ok(mut command) = program.command();
  command.args(arguments);

  Ok(command)
}

pub(crate) enum Outage {
  Unreported,
  Reported,
}

impl Outage {
  pub(crate) fn retry(
    &mut self,
    source: &EventGroup,
    cause: fmt::Arguments<'_>,
  ) -> Result<Round, Never> {
    match self {
      Self::Unreported => {
        console_core_logging::warn!("{source:?} subscription interrupted: {cause}; retrying");
        *self = Self::Reported;
      }
      Self::Reported => {}
    }

    Ok(Round::Another)
  }
}

#[must_use]
pub(crate) fn start<Dependency: Wakeups>(
  clock: LiveClock,
  once: impl FnMut(&OwnedFd) -> Attempt + Send + 'static,
) -> impl Effect<Worker, io::Error, Dependency> {
  move |wakeups: &mut Dependency| prepare_worker(clock, once, wakeups)
}

fn prepare_worker(
  clock: LiveClock,
  once: impl FnMut(&OwnedFd) -> Attempt + Send + 'static,
  wakeups: &mut impl Wakeups,
) -> io::Result<Worker> {
  let stop = latch::pipe().run(wakeups)?;

  let Ok(worker) = Worker::new(stop.saying, move || {
    let mut round = once;
    let Ok(ended) = retry_with(
      &mut round,
      |attempt| {
        let tried = match check_stop(&stop.waiting) {
          Ok(()) => attempt(&stop.waiting),
          Err(cause) => Err(cause),
        };

        match tried {
          Ok(Round::Another) => ControlFlow::Continue(()),
          Ok(Round::Finished) => ControlFlow::Break(Exit::Success(())),
          Err(cause) => ControlFlow::Break(Exit::Failure(cause)),
        }
      },
      || clock.elapsed(),
      |_, gap| match wait_for_retry(&stop.waiting, gap) {
        Ok(Ready::Elapsed | Ready::Readable) => ControlFlow::Continue(()),
        Ok(Ready::Stopped) => ControlFlow::Break(Exit::Failure(Cause::Interrupt)),
        Err(fault) => ControlFlow::Break(Exit::Failure(Cause::Fail(fault))),
      },
    );

    match ended {
      Some(exit) => exit,
      None => Exit::Success(()),
    }
  });

  Ok(worker)
}

pub(crate) fn wait_for_retry(stopped: &OwnedFd, gap: Duration) -> io::Result<Ready> {
  latch::LocalWakeups::run(latch::wait(stopped.as_fd(), None, Some(gap)))
}

pub(crate) fn check_stop(stopped: &OwnedFd) -> Result<(), Cause<io::Error>> {
  let ready = latch::LocalWakeups::run(latch::wait(stopped.as_fd(), None, Some(Duration::ZERO)))
    .map_err(Cause::Fail)?;

  match ready {
    Ready::Elapsed | Ready::Readable => Ok(()),
    Ready::Stopped => Err(Cause::Interrupt),
  }
}

#[must_use]
pub(crate) fn bus<Dependency: Wakeups>(
  clock: LiveClock,
  group: EventGroup,
  say: Publisher,
  listen: impl Fn(&OwnedFd) -> Result<Bus, ConnectionError> + Send + 'static,
  event: impl Fn(&Message) -> Result<Option<String>, Never> + Send + 'static,
) -> impl Effect<Worker, io::Error, Dependency> {
  let mut outage = Outage::Unreported;

  start(clock, move |stopped| {
    let Ok(connection) = acquire_release(
      |_: &mut Outage| listen(stopped),
      |bus: Bus, _: &Exit<Attempt, ConnectionError>| {
        drop(bus);

        Ok(())
      },
    );
    let ended = connection.scoped(&mut outage, |reporting, bus| {
      match bus_events(&group, &say, &event, reporting, bus, stopped) {
        Ok(round) => Exit::Success(round),
        Err(fault) => Exit::Failure(Cause::Fail(fault)),
      }
    });

    match ended {
      Exit::Success(round) => round,
      Exit::Failure(Cause::Interrupt | Cause::Fail(ConnectionError::Stopped)) => {
        Err(Cause::Interrupt)
      }
      Exit::Failure(Cause::Fail(fault)) => {
        let Ok(round) = outage.retry(&group, format_args!("{fault}"));

        Ok(round)
      }
      Exit::Failure(cause @ (Cause::Die(_) | Cause::Sequential(..))) => {
        let Ok(failure) = cause.map_error(io::Error::other);

        Err(failure)
      }
    }
  })
}

fn bus_events(
  group: &EventGroup,
  say: &Publisher,
  event: &impl Fn(&Message) -> Result<Option<String>, Never>,
  outage: &mut Outage,
  bus: &mut Bus,
  stopped: &OwnedFd,
) -> Result<Attempt, ConnectionError> {
  #[cfg_attr(
    dylint_lib = "explicit054_no_loop",
    expect(
      explicit054_no_loop,
      reason = "each receive can be interrupted by the stop descriptor"
    )
  )]
  loop {
    match check_stop(stopped) {
      Ok(()) => {}
      Err(cause) => return Ok(Err(cause)),
    }

    let message = Bus::receive().run(bus)?;
    *outage = Outage::Unreported;
    let Ok(rendered) = event(&message);

    match rendered {
      Some(text) => match say.send(Change {
        event_group: group.clone(),
        text,
      }) {
        Ok(()) => {}
        Err(_no_listener) => return Ok(Ok(Round::Finished)),
      },
      None => {}
    }
  }
}

fn command(
  clock: LiveClock,
  about: EventGroup,
  command: impl Fn() -> Result<Command, Never> + Send + 'static,
  say: Publisher,
) -> io::Result<Worker> {
  let mut outage = Outage::Unreported;

  latch::LocalWakeups::run(start(clock, move |stopped| {
    let Ok(mut asking) = command();
    asking.stdout(Stdio::piped()).stderr(Stdio::null());
    let program = asking.get_program();
    let name = match program.to_str() {
      Some(text) => text.to_owned(),
      None => format!("{program:?}"),
    };

    let running = match console_operating_system_linux::Effect::run(alongside(), &mut asking) {
      Ok(running) => running,
      Err(fault) => {
        let Ok(round) = outage.retry(&about, format_args!("starting {name}: {fault}"));

        return Ok(round);
      }
    };
    let Ok(resource) = acquire_release(
      |_: &mut Outage| Ok(running),
      |mut child: BoundToParent, _exit: &Exit<Round, io::Error>| {
        let _status = console_operating_system_linux::program_lifetime::LiveClock::run(
          child.terminate_within(CHILD_CLEANUP_TIME),
        )?;

        Ok(())
      },
    );
    let ended = resource.scoped(&mut outage, |reporting, child| {
      let Ok(stdout) = child.take_stdout();
      let stream = match stdout {
        Some(stream) => stream,
        None => {
          let Ok(round) = reporting.retry(&about, format_args!("{name} has no event stream"));

          return Exit::Success(round);
        }
      };

      match relay(
        BufReader::new(stream),
        LineEnding::OptionalAtEof,
        &about,
        &say,
        reporting,
        |reading, frame| {
          latch::LocalWakeups::run(read_line_until(reading, frame, stopped.as_fd()))
        },
      ) {
        Ok(round) => Exit::Success(round),
        Err(cause) => Exit::Failure(cause),
      }
    });

    match ended {
      Exit::Success(round) => Ok(round),
      Exit::Failure(cause) => Err(cause),
    }
  }))
}

pub(crate) fn relay<Reader>(
  mut reading: Reader,
  ending: LineEnding,
  event_group: &EventGroup,
  say: &Publisher,
  outage: &mut Outage,
  read: impl FnMut(&mut Reader, &mut Line) -> Result<Transfer<LinePart>, ReadError>,
) -> Attempt {
  let mut context = (outage, read);
  let forwarded = forward(
    &mut reading,
    ending,
    event_group,
    say,
    &mut context,
    |(reported, _)| {
      **reported = Outage::Unreported;

      Ok(())
    },
    |(_, read_frame), input, frame| read_frame(input, frame),
  );
  let (reported, _) = context;

  match forwarded {
    Ok(Forwarded::Closed) => {
      let Ok(round) = reported.retry(event_group, format_args!("the event stream closed"));

      Ok(round)
    }
    Ok(Forwarded::Stopped) => Err(Cause::Interrupt),
    Ok(Forwarded::OutputClosed) => Ok(Round::Finished),
    Err(fault) => {
      let Ok(round) = reported.retry(event_group, format_args!("reading events: {fault}"));

      Ok(round)
    }
  }
}

pub(crate) enum Forwarded {
  Closed,
  Stopped,
  OutputClosed,
}

pub(crate) fn forward<Reader, C>(
  reading: &mut Reader,
  ending: LineEnding,
  event_group: &EventGroup,
  say: &Publisher,
  context: &mut C,
  mut delivered: impl FnMut(&mut C) -> Result<(), Never>,
  mut read: impl FnMut(&mut C, &mut Reader, &mut Line) -> Result<Transfer<LinePart>, ReadError>,
) -> Result<Forwarded, ReadError> {
  let Ok(mut frame) = Line::new(SOURCE_FRAME_BYTES, ending);

  #[cfg_attr(
    dylint_lib = "explicit054_no_loop",
    expect(
      explicit054_no_loop,
      reason = "the source is a persistent stream and this owner exits on EOF, read error, or a closed output channel"
    )
  )]
  loop {
    let received = read(context, reading, &mut frame)?;

    match received {
      Transfer::Complete(LinePart::Complete) => {}
      Transfer::Complete(LinePart::End | LinePart::Partial) => return Ok(Forwarded::Closed),
      Transfer::Interrupted => return Ok(Forwarded::Stopped),
    }

    let Ok(change) = line_change(event_group.clone(), &frame);
    let sent = say.send(change);

    match sent {
      Ok(()) => {
        let Ok(()) = delivered(context);
      }
      Err(_no_one_is_listening) => return Ok(Forwarded::OutputClosed),
    }
  }
}

pub(crate) fn line_change(event_group: EventGroup, frame: &Line) -> Result<Change, Never> {
  let Ok(line) = frame.bytes();
  let ended = match line.strip_suffix(b"\r") {
    Some(stripped) => stripped,
    None => line,
  };
  let Ok(text) = decode(ended);
  Ok(Change {
    event_group,
    text: text.text.into_owned(),
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  fn passed_on(reading: &[u8], say: &Publisher) -> Attempt {
    relay(
      reading,
      LineEnding::OptionalAtEof,
      &EventGroup::Compositor,
      say,
      &mut Outage::Unreported,
      |input, frame| {
        let Ok(()) = frame.clear();
        let read = console_core_bounded_reads::Effect::run(frame.read(), input)?;

        Ok(Transfer::Complete(
          read.map_or(LinePart::End, |_| LinePart::Complete),
        ))
      },
    )
  }

  #[test]
  fn a_line_that_is_not_utf8_is_passed_on_and_so_is_every_line_after_it() -> std::io::Result<()> {
    let said: &[u8] =
      b"windowtitlev2>>5634f2a0,tradu\xe7\xe3ocoletiva.docx\nactivewindowv2>>5634f2a0\n";
    let wake = console_operating_system_linux::latch::LocalWakeups::run(
      console_operating_system_linux::latch::pipe(),
    )?;
    let Ok((say, heard)) = crate::serving::publication_channel(wake.saying);
    let ended = passed_on(said, &say);
    let Ok(published) = heard.try_iter();
    let lines: Vec<String> = published.map(|change| change.text).collect();

    assert!(matches!(ended, Ok(Round::Another)));
    assert_eq!(
      lines,
      [
        "windowtitlev2>>5634f2a0,traduçãocoletiva.docx",
        "activewindowv2>>5634f2a0"
      ]
    );

    Ok(())
  }

  #[test]
  fn a_line_is_passed_on_without_its_ending() -> std::io::Result<()> {
    let said: &[u8] = b"workspacev2>>2,2\r\nfocusedmonv2>>eDP-1,2";
    let wake = console_operating_system_linux::latch::LocalWakeups::run(
      console_operating_system_linux::latch::pipe(),
    )?;
    let Ok((say, heard)) = crate::serving::publication_channel(wake.saying);
    let ended = passed_on(said, &say);
    let Ok(published) = heard.try_iter();
    let lines: Vec<String> = published.map(|change| change.text).collect();

    assert!(matches!(ended, Ok(Round::Another)));
    assert_eq!(lines, ["workspacev2>>2,2", "focusedmonv2>>eDP-1,2"]);

    Ok(())
  }
}
