//! A sound from the catalogue, for anything that is not a Rust program.
//!
//!     console-sound-effect confirm
//!     console-sound-effect --list
//!
//! A binding, a script or a Lua file names the sound by its word. The switch on
//! the Sound tab is asked here as it is everywhere else, so a machine with
//! sound effects off stays quiet whoever asked.

use std::process::ExitCode;

use console_core_arguments::{Command, Flag, Operands, Presence, Takes, read};
use console_media_sound_effects::catalogue::{EVERY, Sound};
use console_media_sound_effects::gain::{self, LocalGain};
use console_media_sound_effects::preview;
use console_media_sound_effects::{Degree, SoundEffects};

#[path = "console-sound-effect/playback_graph.rs"]
mod playback_graph;

const LIST: Flag = Flag {
  spelling: "--list",
  takes: Takes::None,
  about: "the word for every sound there is, one to a line",
};

const PREPARE_GAIN_METER: Flag = Flag {
  spelling: "--prepare-gain-meter",
  takes: Takes::None,
  about: "install the gain meter for this PipeWire session",
};

const WATCH_GAIN: Flag = Flag {
  spelling: "--watch-gain",
  takes: Takes::None,
  about: "show the live leveling and limiter gain in dB by PipeWire node",
};

const PREPARE_GRAPHS: Flag = Flag {
  spelling: "--prepare-playback-graphs",
  takes: Takes::None,
  about: "install the filter-chain templates used by WirePlumber",
};

const COMMAND: Command = Command {
  name: "console-sound-effect",
  about: "play SOUND from the catalogue, unless sound effects are off on the Sound tab",
  flags: &[
    LIST,
    PREPARE_GAIN_METER,
    WATCH_GAIN,
    PREPARE_GRAPHS,
    preview::DRAIN,
  ],
  operands: Operands::Optional("SOUND"),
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

  let Ok(draining) = line.presence(preview::DRAIN);
  let Ok(graphs) = line.presence(PREPARE_GRAPHS);

  match graphs {
    Presence::Present => {
      let Ok(status) = playback_graph::prepare();

      return status;
    }
    Presence::Absent => {}
  }

  match draining {
    Presence::Present => {
      return match preview::LocalPreview::run(preview::drain()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(fault) => {
          eprintln!("console-sound-effect: {fault}");
          ExitCode::FAILURE
        }
      };
    }
    Presence::Absent => {}
  }

  let Ok(preparing) = line.presence(PREPARE_GAIN_METER);
  let Ok(watching) = line.presence(WATCH_GAIN);

  match (preparing, watching) {
    (Presence::Present, Presence::Absent) => {
      let prepared = LocalGain::run(gain::prepare());
      let Ok(code) = meter_result(prepared);
      return code;
    }
    (Presence::Absent, Presence::Present) => {
      let mut output = std::io::stdout().lock();
      let watched = LocalGain::run(gain::watch(&mut output));
      let Ok(code) = meter_result(watched);
      return code;
    }
    (Presence::Present, Presence::Present) => {
      eprintln!("console-sound-effect: use either --prepare-gain-meter or --watch-gain");
      return ExitCode::from(2);
    }
    (Presence::Absent, Presence::Absent) => {}
  }

  let Ok(listing) = line.presence(LIST);

  match listing {
    Presence::Present => {
      for sound in EVERY {
        let Ok(word) = sound.word();

        println!("{word}");
      }

      return ExitCode::SUCCESS;
    }
    Presence::Absent => {}
  }

  let word = match line.exactly(["SOUND"]) {
    Ok([word]) => word,
    Err(refusal) => {
      let Ok(code) = refusal.print();

      return ExitCode::from(code);
    }
  };

  let Ok(named) = Sound::from_word(word);

  let sound = match named {
    Some(sound) => sound,
    None => {
      eprintln!("console-sound-effect: no sound called {word}; --list says which there are");

      return ExitCode::from(2);
    }
  };

  let Ok(chosen) = console_media_sound_effects::LocalDefaults::run(SoundEffects::current());

  match chosen {
    SoundEffects::On => {}
    SoundEffects::Off => {
      eprintln!("console-sound-effect: sound effects are off on the Sound tab");

      return ExitCode::SUCCESS;
    }
  }

  let Ok(cue) = sound.cue();

  match console_media_sound_effects::LocalAudio::run(console_media_sound_effects::play(&cue, Degree(0))) {
    Ok(()) => ExitCode::SUCCESS,
    Err(fault) => {
      eprintln!("console-sound-effect: {fault}");

      ExitCode::FAILURE
    }
  }
}

fn meter_result(changed: std::io::Result<()>) -> Result<ExitCode, console_core_never::Never> {
  Ok(match changed {
    Ok(()) => ExitCode::SUCCESS,
    Err(fault) => {
      eprintln!("console-sound-effect: {fault}");
      ExitCode::FAILURE
    }
  })
}
