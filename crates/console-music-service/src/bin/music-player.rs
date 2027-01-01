//! The player, started once and then only ever asked.
//!
//! One argument, and it is the folder the music is under. The player is told
//! where the library is rather than reading it out of someone else's settings:
//! `console_application_music::library` used to open kew's `kewrc` to find out, and that
//! file goes wherever the fork goes.
//!
//! The loop is the bus. Nothing is drawn and no toolkit is started -- this is a
//! program whose whole surface is a set of method calls -- so what it costs to
//! have running is a thread carrying samples and a name on the session bus.
//! There was a glib main loop here, for no reason except that the bus was
//! gio's; `console-bus-freedesktop` hands over a socket to wait on instead, and waiting on
//! it is this loop.
//!
//! A song ending is the one thing that happens without anyone asking, beside
//! the clock moving on, which is only said. A private socket wakes the bus loop
//! when the audio worker has an update. The same loop owns the playlist and
//! sends every reply and notification.

use console_bus_freedesktop::connection::{
  Bus, ConnectionError, Deferred, Incoming, NameRequestResult, Receiver, Sender,
};
use console_bus_freedesktop::connection::{Effect, LocalBus};
use console_bus_freedesktop::messages::{Kind, Message, Value, Whom};
use console_core_arguments::{Command, Flag, Operands, Reason, Takes, ValidationError};
use console_core_iteration::{Endless, Step};
use console_core_never::Never;
use console_core_state_machine::MultiEffectMachine;
use console_music_playback::sounding::{Completion, LocalPlayback, Progress, Sounding};
use console_music_service::bus::{
  LocalPlayer, Modified, PlaybackRequest, PlayerState, changed, handle_message, moved,
};
use console_operating_system::descriptor_wait::{
  Conditions, LocalPolling, Polling, Wake, WatchSource,
};
use console_operating_system::recovery::Participant;
use console_operating_system::{run_shared, unix_datagram};
#[path = "music-player/checkpoints.rs"]
#[doc = "Uses no services."]
mod checkpoints;
use checkpoints::{Checkpoints, Work};
use std::io::ErrorKind;
use std::os::fd::AsFd;
use std::os::unix::net::UnixDatagram;
use std::path::PathBuf;
use std::process::ExitCode;

use console_music_client::answers;

struct Answering {
  player: PlayerState,
  services: LocalPlayer,
  hearing: Receiver,
  saying: Sender,
  wakeup: UnixDatagram,
  participant: Option<Participant>,
  since_checkpoint: u8,
}

const SECOND: u8 = b'p';
const ENDED: u8 = b'e';
const CHECKPOINT_SECONDS: u8 = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Dispatch {
  Idle,
  Bus,
  Audio,
}

struct Pending {
  requests: Conditions,
  next: Dispatch,
}

impl Pending {
  fn observed(
    deferred: Deferred,
    [bus, audio, requests]: [Conditions; 3],
  ) -> Result<Self, Never> {
    let next = match (deferred, bus, audio) {
      (Deferred::Empty, Conditions::EMPTY, Conditions::EMPTY) => Dispatch::Idle,
      (_, _, Conditions::EMPTY) => Dispatch::Bus,
      _ => Dispatch::Audio,
    };

    Ok(Self { requests, next })
  }
}

impl Answering {
  fn turn(&mut self) -> Result<(), ConnectionError> {
    let participant = match &self.participant {
      Some(participant) => participant,
      None => return self.receive(),
    };
    let pending = self.wait(participant)?;

    match pending {
      Some(ready) => self.dispatch(ready),
      None => Ok(()),
    }
  }

  fn wait(&self, participant: &Participant) -> Result<Option<Pending>, ConnectionError> {
    let Ok(deferred) = self.hearing.deferred();
    let timeout = match deferred {
      Deferred::Ready => Some(Default::default()),
      Deferred::Empty => None,
    };
    let mut sources = [
      WatchSource::from((&self.hearing, Conditions::READABLE)),
      WatchSource::from((&self.wakeup, Conditions::READABLE)),
      WatchSource::from((participant, Conditions::READABLE)),
    ];
    let wake = LocalPolling.wait(&mut sources, timeout)?;

    match wake {
      Wake::Interrupted => Ok(None),
      Wake::TimedOut | Wake::Ready => {
        let Ok(pending) = Pending::observed(deferred, sources.map(|source| source.observed));
        Ok(Some(pending))
      }
    }
  }

  fn dispatch(&mut self, pending: Pending) -> Result<(), ConnectionError> {
    match pending.requests {
      Conditions::EMPTY => {}
      _ => {
        let Ok(()) = self.prepare();
      }
    }

    match pending.next {
      Dispatch::Idle => Ok(()),
      Dispatch::Audio => self.progress(),
      Dispatch::Bus => self.receive_message(),
    }
  }

  fn receive_message(&mut self) -> Result<(), ConnectionError> {
    let message = Receiver::receive().run(&mut self.hearing)?;
    self.answer(&message)
  }

  fn prepare(&mut self) -> Result<(), Never> {
    let request = match self.participant.as_ref().map(Participant::poll).transpose() {
      Ok(Some(Some(request))) => request,
      Ok(Some(None) | None) => return Ok(()),
      Err(fault) => {
        console_core_logging::warn!("music-player: receiving checkpoint request: {fault}");
        return Ok(());
      }
    };
    let Ok(outcome) = self.player.checkpoint().run(&mut self.services);

    match request.reply(outcome) {
      Ok(()) => {}
      Err(fault) => {
        console_core_logging::warn!("music-player: replying to checkpoint request: {fault}")
      }
    }

    Ok(())
  }

  fn receive(&mut self) -> Result<(), ConnectionError> {
    let arrived = Receiver::receive_with(self.wakeup.as_fd()).run(&mut self.hearing)?;

    match arrived {
      Incoming::Message(message) => self.answer(&message),
      Incoming::Wake => self.progress(),
    }
  }

  fn answer(&mut self, message: &Message) -> Result<(), ConnectionError> {
    let Ok(turn) = handle_message(&mut self.player, message).run(&mut self.services);

    match turn.say {
      Some(say) => {
        let _answered_serial = Sender::say(&say).run(&mut &self.saying)?;
      }
      None => {}
    }

    match turn.changed {
      Modified::Yes => {
        let Ok(()) = run_shared(changed(&self.player), &self.saying);
      }
      Modified::No => {}
    }

    Ok(())
  }

  fn progress(&mut self) -> Result<(), ConnectionError> {
    let mut signal = [0];
    let heard =
      wakeup_heard(run_shared(unix_datagram::receive(&mut signal), &self.wakeup).map(drop))?;

    match heard {
      WakeupHeard::Quiet => return Ok(()),
      WakeupHeard::Ready => {}
    }

    let Ok(completed) = self.player.sounding.completed();
    let Ok(turn) = Checkpoints::transition(self.since_checkpoint, (completed, signal));
    self.since_checkpoint = turn.state;

    for effect in turn.effects {
      self.apply_work(effect)?;
    }

    Ok(())
  }

  fn apply_work(&mut self, effect: Work) -> Result<(), ConnectionError> {
    match effect {
      Work::Advance => {
        let Ok(()) = self
          .player
          .apply(PlaybackRequest::Ended)
          .run(&mut self.services);

        Ok(())
      }
      Work::Save => {
        let Ok(()) = self
          .player
          .apply(PlaybackRequest::SavePosition)
          .run(&mut self.services);

        Ok(())
      }
      Work::NotifyChange => {
        let Ok(()) = run_shared(changed(&self.player), &self.saying);

        Ok(())
      }
      Work::Moved => {
        let Ok(()) = run_shared(moved(), &self.saying);

        Ok(())
      }
    }
  }
}

enum WakeupHeard {
  Quiet,
  Ready,
}

fn wakeup_heard(received: Result<(), std::io::Error>) -> Result<WakeupHeard, ConnectionError> {
  match received {
    Ok(()) => Ok(WakeupHeard::Ready),
    Err(fault) => match (!matches!(fault.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted))
      .then_some(fault)
    {
      Some(failure) => Err(ConnectionError::from(failure)),
      None => Ok(WakeupHeard::Quiet),
    },
  }
}

fn wake(socket: &UnixDatagram, progress: Progress) -> Result<(), Never> {
  let signal = match progress {
    Progress::Ended => ENDED,
    Progress::ASecondPlayed => SECOND,
  };

  let woken = console_core_iteration::iterate((socket, signal), wake_step);

  match woken {
    Ok(()) | Err(Endless) => Ok(()),
  }
}

fn wake_step(
  (socket, signal): (&UnixDatagram, u8),
) -> Result<Step<(&UnixDatagram, u8), ()>, Never> {
  match run_shared(unix_datagram::send(&[signal]), socket) {
    Ok(()) => Ok(Step::Halt(())),
    Err(fault) => wake_fault((socket, signal), fault),
  }
}

fn wake_fault(
  state: (&UnixDatagram, u8),
  fault: std::io::Error,
) -> Result<Step<(&UnixDatagram, u8), ()>, Never> {
  Ok(
    match (
      fault.kind() == ErrorKind::Interrupted,
      fault.kind() == ErrorKind::WouldBlock,
    ) {
      (true, _) => Step::Again(state),
      (false, true) => Step::Halt(()),
      (false, false) => {
        console_core_logging::warn!("could not wake the player for an audio update: {fault}");

        Step::Halt(())
      }
    },
  )
}

fn main() -> ExitCode {
  let words: Vec<String> = std::env::args().skip(1).collect();
  let Ok(code) = console_core_arguments::run_main(&COMMAND, &words, starting, |asked| {
    answering(asked).provide(LocalBus).run(&mut ())
  });

  code
}

const FOLDER_URI: Flag = Flag {
  spelling: "--folder-uri",
  takes: Takes::Value("FILE_URI"),
  about: "the library folder as a local file URI",
};

const OPEN_URI: Flag = Flag {
  spelling: "--open-uri",
  takes: Takes::Value("FILE_URI"),
  about: "open a track in the session's player",
};

const ALBUM_URIS: Flag = Flag {
  spelling: "--album-uris",
  takes: Takes::Value("FILE_URIS"),
  about: "play an ordered album from newline-separated local file URIs",
};

const TRACK_URIS: Flag = Flag {
  spelling: "--tracks-uris",
  takes: Takes::Value("FILE_URIS"),
  about: "play these tracks in order using per-track loudness",
};

const COMMAND: Command = Command {
  name: "music-player",
  about: "the player, answering on the session bus, with the music under FOLDER",
  flags: &[FOLDER_URI, OPEN_URI, ALBUM_URIS, TRACK_URIS],
  operands: Operands::Optional("FOLDER"),
};

#[derive(Debug, PartialEq, Eq)]
struct Starting {
  folder: Option<PathBuf>,
  song: Option<PathBuf>,
  ordered: Option<Ordered>,
}

#[derive(Debug, PartialEq, Eq)]
enum Ordered {
  Album(String),
  Tracks(String),
}

fn starting(words: &[String]) -> Result<Starting, ValidationError> {
  let line = console_core_arguments::read(&COMMAND, words)?;
  let Ok(named) = line.operands();
  let ordered = ordered_from(&line)?;
  let folder_uri = uri_path(&line, FOLDER_URI)?;
  let song = uri_path(&line, OPEN_URI)?;

  Ok(Starting {
    ordered,
    folder: folder_uri.or_else(|| named.first().map(PathBuf::from)),
    song,
  })
}

fn uri_path(
  line: &console_core_arguments::CommandLine<console_core_arguments::NoSubcommand>,
  flag: Flag,
) -> Result<Option<PathBuf>, ValidationError> {
  let Ok(uri) = line.value(flag);
  let text = match uri {
    Some(matched_text) => matched_text,
    ::core::option::Option::None => return Ok(None),
  };
  let Ok(location) = console_operating_system_file_uniform_resource_locators::path(text);

  match location {
    Some(path) => Ok(Some(path)),
    None => {
      let Ok(refusal) = line.refusal(Reason::InvalidValue {
        of: flag.spelling,
        value: text.to_owned(),
      });

      Err(refusal)
    }
  }
}

fn ordered_from(
  line: &console_core_arguments::CommandLine<console_core_arguments::NoSubcommand>,
) -> Result<Option<Ordered>, ValidationError> {
  let Ok(album) = line.value(ALBUM_URIS);
  let Ok(tracks) = line.value(TRACK_URIS);

  match (album, tracks) {
    (Some(album_uris), None) => Ok(Some(Ordered::Album(album_uris.to_owned()))),
    (None, Some(track_uris)) => Ok(Some(Ordered::Tracks(track_uris.to_owned()))),
    (None, None) => Ok(None),
    (Some(_), Some(_)) => {
      let Ok(refusal) = line.refusal(Reason::ExtraArgument(TRACK_URIS.spelling.to_owned()));

      Err(refusal)
    }
  }
}

enum OpenRequest<'a> {
  Album(&'a str),
  Tracks(&'a str),
  Song(&'a str),
}

fn tell_existing(bus: &mut Bus, request: OpenRequest<'_>) -> Result<(), ConnectionError> {
  let (method, location) = match request {
    OpenRequest::Album(tracks) => ("OpenAlbum", tracks),
    OpenRequest::Tracks(tracks) => ("OpenTracks", tracks),
    OpenRequest::Song(uri) => ("OpenUri", uri),
  };
  let Ok(asked) = Message::call(&Whom {
    to: answers::NAME,
    at: answers::OBJECT,
    on: answers::PLAYER,
    calling: method,
  });
  let Ok(value) = Value::word(location);
  let Ok(asked_2) = asked.carrying("s", vec![value]);
  let answer = Bus::call(&asked_2).run(bus)?;

  accepted(answer)
}

fn accepted(answer: Message) -> Result<(), ConnectionError> {
  match answer.kind {
    Kind::Answer => Ok(()),
    Kind::Call | Kind::ErrorReply | Kind::Signal => {
      Err(ConnectionError::Rejected(match answer.fault {
        ::core::option::Option::Some(present) => present,
        ::core::option::Option::None => "the player did not accept playback".to_owned(),
      }))
    }
  }
}

#[must_use = "this effect does nothing until it is run"]
fn answering(asked: Starting) -> impl Effect<(), ConnectionError, LocalBus> {
  move |bus: &mut LocalBus| answer_with(asked, bus)
}

fn answer_with(
  Starting {
    folder,
    song,
    ordered,
  }: Starting,
  provider: &mut LocalBus,
) -> Result<(), ConnectionError> {
  let mut bus = Bus::session().run(provider)?;
  let got = Bus::request_name(answers::NAME).run(&mut bus)?;

  match got {
    NameRequestResult::PrimaryOwner | NameRequestResult::AlreadyOwner => start_owner(
      Starting {
        folder,
        song,
        ordered,
      },
      bus,
    ),
    NameRequestResult::InQueue | NameRequestResult::Exists => {
      tell_or_idle(&mut bus, ordered, song)
    }
  }
}

fn tell_or_idle(
  bus: &mut Bus,
  ordered: Option<Ordered>,
  song: Option<PathBuf>,
) -> Result<(), ConnectionError> {
  match (ordered, song) {
    (Some(Ordered::Album(tracks)), _) => tell_existing(bus, OpenRequest::Album(&tracks)),
    (Some(Ordered::Tracks(tracks)), _) => tell_existing(bus, OpenRequest::Tracks(&tracks)),
    (None, Some(path)) => {
      let Ok(uri) = console_operating_system_file_uniform_resource_locators::url(&path);

      tell_existing(bus, OpenRequest::Song(&uri))
    }
    (None, None) => Ok(()),
  }
}

fn start_owner(starting: Starting, bus: Bus) -> Result<(), ConnectionError> {
  let owned = answering_ready(starting, bus)?;

  run_answering(owned)
}

fn answering_ready(starting: Starting, bus: Bus) -> Result<Answering, ConnectionError> {
  let Starting {
    folder,
    song,
    ordered,
  } = starting;
  let (wakeup, mut services, mut player) = player_ready(folder)?;
  apply_requested(
    &mut player,
    &mut services,
    ordered.as_ref(),
    song.as_deref(),
  )?;
  let Ok((hearing, saying)) = bus.split();
  let participant = match Participant::register() {
    Ok(participant) => Some(participant),
    Err(fault) => {
      console_core_logging::warn!("music-player: registering for checkpoints: {fault}");
      None
    }
  };

  Ok(Answering {
    participant,
    hearing,
    saying,
    wakeup,
    player,
    services,
    since_checkpoint: 0,
  })
}

fn player_ready(
  folder: Option<PathBuf>,
) -> Result<(UnixDatagram, LocalPlayer, PlayerState), ConnectionError> {
  use console_operating_system::unix_datagram::{DatagramPair, LocalDatagrams, PairMode, pair};

  let DatagramPair {
    receiver: wakeup,
    sender: audio,
  } = LocalDatagrams::run(pair(PairMode::Nonblocking))?;
  let Ok(sounding) = LocalPlayback::run(Sounding::new(move |progress| wake(&audio, progress)));
  let Ok(mut services) = LocalPlayer::new();
  let Ok(player) = PlayerState::new(sounding, folder).run(&mut services);

  Ok((wakeup, services, player))
}

fn apply_requested(
  player: &mut PlayerState,
  services: &mut LocalPlayer,
  ordered: Option<&Ordered>,
  song: Option<&std::path::Path>,
) -> Result<(), ConnectionError> {
  let Ok(requested) = requested_of(ordered, song);

  match requested {
    Some(request) => {
      let Ok(()) = player.apply(request).run(services);

      Ok(())
    }
    None => Ok(()),
  }
}

fn requested_of<'a>(
  ordered: Option<&'a Ordered>,
  song: Option<&'a std::path::Path>,
) -> Result<Option<PlaybackRequest<'a>>, Never> {
  Ok(match (ordered, song) {
    (Some(Ordered::Album(tracks)), _) => Some(PlaybackRequest::OpenAlbum(tracks)),
    (Some(Ordered::Tracks(tracks)), _) => Some(PlaybackRequest::OpenTracks(tracks)),
    (None, Some(path)) => Some(PlaybackRequest::OpenTrack(path)),
    (None, None) => None,
  })
}

fn run_answering(owned: Answering) -> Result<(), ConnectionError> {
  let heard = console_core_iteration::iterate(owned, answering_step);

  match heard {
    Ok(heard_2) => heard_2,
    Err(endless) => {
      eprintln!("music-player: {endless}");

      Ok(())
    }
  }
}

fn answering_step(
  mut answering: Answering,
) -> Result<Step<Answering, Result<(), ConnectionError>>, Never> {
  Ok(match answering.turn() {
    Ok(()) => Step::Again(answering),
    Err(fault) => {
      let Ok(()) = LocalPlayback::run(answering.player.sounding.close());

      Step::Halt(Err(fault))
    }
  })
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::os::unix::ffi::OsStrExt;

  #[test]
  fn checkpoint_requests_are_independent_of_audio_and_deferred_messages() {
    let ready = Conditions::READABLE;
    let idle = Conditions::EMPTY;

    for (deferred, bus, audio, next) in [
      (Deferred::Empty, idle, idle, Dispatch::Idle),
      (Deferred::Ready, idle, idle, Dispatch::Bus),
      (Deferred::Empty, ready, idle, Dispatch::Bus),
      (Deferred::Ready, ready, ready, Dispatch::Audio),
    ] {
      let Ok(pending) = Pending::observed(deferred, [bus, audio, ready]);
      assert_eq!(pending.requests, ready);
      assert_eq!(pending.next, next);
    }
  }

  #[test]
  fn only_the_uri_option_decodes_an_encoded_folder() {
    let literal = "file://a%FF".to_owned();
    let decoded = PathBuf::from(std::ffi::OsStr::from_bytes(b"a\xff"));

    assert_eq!(
      starting(std::slice::from_ref(&literal)),
      Ok(Starting {
        folder: Some(PathBuf::from(&literal)),
        song: None,
        ordered: None,
      })
    );
    assert_eq!(
      starting(&[FOLDER_URI.spelling.to_owned(), literal]),
      Ok(Starting {
        folder: Some(decoded),
        song: None,
        ordered: None,
      })
    );
  }
}
