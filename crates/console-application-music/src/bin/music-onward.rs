//! Enable shuffle and queue repeat, optionally opening a track first.

use std::path::PathBuf;
use std::process::ExitCode;

use console_core_arguments::{Command, Flag, Operands, Reason, Takes, ValidationError, read};
use console_music_client::player;

const SONG_URI: Flag = Flag {
  spelling: "--song-uri",
  takes: Takes::Value("FILE_URI"),
  about: "the song as a local file URI",
};

const COMMAND: Command = Command {
  name: "music-onward",
  about: "leave the player going: the library, in any order, round for ever, starting from SONG if there is one",
  flags: &[SONG_URI],
  operands: Operands::Optional("SONG"),
};

fn main() -> ExitCode {
  let words: Vec<String> = std::env::args().skip(1).collect();

  let song = match chosen(&words) {
    Ok(song) => song,
    Err(refusal) => {
      let Ok(code) = refusal.print();

      return ExitCode::from(code);
    }
  };

  match song {
    Some(song_2) => {
      let Ok(()) = player::LocalPlayer::run(player::onward(&song_2));
    }
    None => {
      let Ok(_) = player::LocalPlayer::run(player::onward_only());
    }
  }

  ExitCode::SUCCESS
}

fn chosen(words: &[String]) -> Result<Option<PathBuf>, ValidationError> {
  let line = read(&COMMAND, words)?;
  let Ok(operands) = line.operands();
  let Ok(uri) = line.value(SONG_URI);

  match uri {
    Some(text) => {
      let Ok(path) = console_operating_system_file_uniform_resource_locators::path(text);

      match path {
        Some(path_2) => Ok(Some(path_2)),
        None => {
          let Ok(refusal) = line.refusal(Reason::InvalidValue {
            of: SONG_URI.spelling,
            value: text.to_owned(),
          });

          Err(refusal)
        }
      }
    }
    None => Ok(operands.first().map(PathBuf::from)),
  }
}
