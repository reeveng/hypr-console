//! Speaking instead of typing.
//!
//! A handheld has no keyboard, and the one it draws on the screen is a thumb
//! hunting for letters over half the picture. So the bottom left paddle takes
//! what is said and writes it into whatever holds the focus, which is the same
//! thing a keyboard does and none of the walking.
//!
//! The audio service captures the microphone, `whisper-cli` turns the recording
//! into words, and `wtype` writes them into the focused application. This
//! library prepares the commands and chooses where recordings wait between
//! presses.
//!
//! Nothing in this file touches a device or starts a program, so what would be
//! run can be asked for and looked at without a microphone in the room.

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsDivide, WithinLimitsMultiply};
pub mod comparing;
pub mod languages;

use console_core_places::LocalPlaces;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use console_audio_streams::{Pcm, Sample};
use console_core_arguments::{Command, Flag, Operands, Takes};
use console_core_external_programs::Program;
use console_core_iteration::Step;
use console_core_never::Never;
use console_core_number_conversion::{fitted, index};
use console_core_schema::{Identity, Schema};

pub const FETCH: Flag = Flag {
  spelling: "--fetch",
  takes: Takes::None,
  about: "download the language and build the hearing, and listen to nothing",
};

pub const BUILD: Flag = Flag {
  spelling: "--build",
  takes: Takes::None,
  about: "build the hearing, and listen to nothing",
};

pub const COMMAND: Command = Command {
  name: "console-dictate",
  about: "start listening, or write down what was heard when it already is",
  flags: &[FETCH, BUILD],
  operands: Operands::None,
};

pub const MODEL: &str = "ggml-large-v3-turbo-q5_0.bin";

pub const MODEL_FROM: &str =
  "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-large-v3-turbo-q5_0.bin";

pub const RECORDING_FORMAT: Pcm = Pcm {
  rate_hz: 16_000,
  channels: 1,
  sample: Sample::I16,
};

pub const RECORDING_STOP_TIMEOUT: console_core_time::Duration =
  console_core_time::Duration::from_secs(2);

pub const THREADS: &str = "12";

fn runtime() -> Result<PathBuf, Never> {
  let Ok(root) = LocalPlaces::run(console_core_places::runtime_or_user());

  Ok(root.join(console_core_places::APPLICATION).join("voice"))
}

pub fn models_path() -> Result<Option<PathBuf>, Never> {
  let ours = LocalPlaces::run(console_core_places::Base::Share.ours())?;

  Ok(ours.map(|ours_2| ours_2.join("voice")))
}

pub fn recording_path(press: u32) -> Result<PathBuf, Never> {
  let Ok(runtime) = runtime();
  let name = RecordingName(format!("said-{press}.wav"));

  Ok(runtime.join(name))
}

struct RecordingName(String);

impl AsRef<Path> for RecordingName {
  fn as_ref(&self) -> &Path {
    Path::new(&self.0)
  }
}

pub fn taking() -> Result<PathBuf, Never> {
  let Ok(runtime) = runtime();

  Ok(runtime.join("taking.pid"))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Note {
  pub recorder: u32,
  pub press: u32,
}

pub fn serialize_note(note: Note) -> Result<String, Never> {
  let Note { recorder, press } = note;

  Ok(format!("{recorder} {press}"))
}

pub fn told_by(note: &str) -> Result<Option<(i32, u32)>, Never> {
  let mut words = note.split_whitespace();

  let first = match words.next() {
    Some(first) => first,
    None => return Ok(None),
  };

  let recorder = match first.parse() {
    Ok(recorder) => recorder,
    Err(_not_a_number) => return Ok(None),
  };

  told_by_with_recorder(&mut words, recorder)
}

fn told_by_with_recorder(
  words: &mut std::str::SplitWhitespace<'_>,
  recorder: i32,
) -> Result<Option<(i32, u32)>, Never> {
  let second = match words.next() {
    Some(second) => second,
    None => return Ok(None),
  };

  let press = match second.parse() {
    Ok(press) => press,
    Err(_not_a_number) => return Ok(None),
  };

  Ok(Some((recorder, press)))
}

pub fn model() -> Result<Option<PathBuf>, Never> {
  let kept = models_path()?;

  Ok(kept.map(|kept_2| kept_2.join(MODEL)))
}

pub const WHISPER_FROM: &str = "https://github.com/ggml-org/whisper.cpp";

pub const WHISPER_AT: &str = "v1.9.1";

const WHISPER_CLI: &str = {
  let Ok(name) = Program::WhisperCli.name();
  name
};

pub fn whisper() -> Result<Option<PathBuf>, Never> {
  let kept = models_path()?;

  Ok(kept.map(|kept_2| kept_2.join(WHISPER_CLI)))
}

pub fn making() -> Result<PathBuf, Never> {
  let Ok(runtime) = runtime();

  Ok(runtime.join("whisper.cpp"))
}

pub fn cloning(into: &Path) -> Result<Vec<OsString>, Never> {
  let Ok(git) = Program::Git.name();

  Ok(vec![
    OsString::from(git),
    OsString::from("clone"),
    OsString::from("--quiet"),
    OsString::from("--depth"),
    OsString::from("1"),
    OsString::from("--branch"),
    OsString::from(WHISPER_AT),
    OsString::from(WHISPER_FROM),
    into.as_os_str().to_os_string(),
  ])
}

pub fn configuring(at: &Path) -> Result<Vec<OsString>, Never> {
  let Ok(cmake) = Program::Cmake.name();

  Ok(vec![
    OsString::from(cmake),
    OsString::from("-S"),
    at.as_os_str().to_os_string(),
    OsString::from("-B"),
    at.join("build").into_os_string(),
    OsString::from("-DGGML_VULKAN=ON"),
    OsString::from("-DBUILD_SHARED_LIBS=OFF"),
    OsString::from("-DCMAKE_BUILD_TYPE=Release"),
    OsString::from("-DWHISPER_BUILD_TESTS=OFF"),
  ])
}

pub fn compiling(at: &Path) -> Result<Vec<OsString>, Never> {
  let Ok(cmake) = Program::Cmake.name();

  Ok(vec![
    OsString::from(cmake),
    OsString::from("--build"),
    at.join("build").into_os_string(),
    OsString::from("--target"),
    OsString::from(WHISPER_CLI),
    OsString::from("--parallel"),
  ])
}

pub fn whisper_binary(at: &Path) -> Result<PathBuf, Never> {
  Ok(at.join("build").join("bin").join(WHISPER_CLI))
}

pub fn whisper_arguments(
  whisper: &Path,
  model: &Path,
  said: &Path,
  language: &str,
) -> Result<Vec<OsString>, Never> {
  Ok(vec![
    whisper.as_os_str().to_os_string(),
    OsString::from("--model"),
    model.as_os_str().to_os_string(),
    OsString::from("--file"),
    said.as_os_str().to_os_string(),
    OsString::from("--language"),
    OsString::from(language),
    OsString::from("--threads"),
    OsString::from(THREADS),
    OsString::from("--no-timestamps"),
    OsString::from("--no-prints"),
  ])
}

pub fn typing(words: &str) -> Result<Vec<String>, Never> {
  let Ok(wtype) = Program::Wtype.name();

  Ok([wtype, "--", words].map(str::to_string).to_vec())
}

pub fn fetching(into: &Path) -> Result<Vec<OsString>, Never> {
  let Ok(curl) = Program::Curl.name();

  Ok(vec![
    OsString::from(curl),
    OsString::from("--location"),
    OsString::from("--fail"),
    OsString::from("--silent"),
    OsString::from("--show-error"),
    OsString::from("--output"),
    into.as_os_str().to_os_string(),
    OsString::from(MODEL_FROM),
  ])
}

const FRAME: u16 = 320;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  expect(
    explicit067_no_unit_less_quantity,
    reason = "the scalar representation of RMS sample amplitude relative to full scale"
  )
)]
pub struct Amplitude(pub f32);

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Level {
  pub middle: Amplitude,
  pub loud: Amplitude,
}

pub fn level(wav: &[u8]) -> Result<Level, Never> {
  let Ok(data) = data(wav);

  let sound = match data {
    Some(sound) => sound,
    None => return Ok(Level::default()),
  };

  let Ok(frame) = index(FRAME);
  let mut frames: Vec<f32> = sound
    .as_chunks::<2>()
    .0
    .chunks_exact(frame.max(1))
    .map(|samples| {
      let squared = samples.iter().map(|pair| {
        let amplitude = f32::from(i16::from_le_bytes(*pair)) / 32768.0;

        amplitude * amplitude
      });

      (squared.sum::<f32>() / f32::from(FRAME)).sqrt()
    })
    .collect();

  let Ok(counted) = fitted::<_, u32>(frames.len());

  match ::core::cmp::PartialOrd::partial_cmp(&(counted), &(ENOUGH)) {
    Some(::core::cmp::Ordering::Less) => return Ok(Level::default()),
    Some(::core::cmp::Ordering::Equal | ::core::cmp::Ordering::Greater) | None => {}
  }

  frames.sort_by(f32::total_cmp);

  let middle = frames.get(frames.len().within_limits_divide(2)).copied();
  let loud = frames
    .get(
      frames
        .len()
        .within_limits_multiply(9)
        .within_limits_divide(10),
    )
    .copied();

  level_with_loud(middle, loud)
}

fn level_with_loud(middle: Option<f32>, loud: Option<f32>) -> Result<Level, Never> {
  Ok(match (middle, loud) {
    (Some(middle_2), Some(loud_2)) => Level {
      middle: Amplitude(middle_2),
      loud: Amplitude(loud_2),
    },
    (Some(_), None) | (None, _) => Level::default(),
  })
}

fn data(wav: &[u8]) -> Result<Option<&[u8]>, Never> {
  let rest = match (wav.get(..4), wav.get(8..12), wav.get(12..)) {
    (Some(b"RIFF"), Some(b"WAVE"), Some(chunks)) => chunks,
    _ => return Ok(None),
  };

  Ok(match console_core_iteration::iterate(rest, wave_chunk) {
    Ok(found) => found,
    Err(_endless) => None,
  })
}

fn wave_chunk(rest: &[u8]) -> Result<Step<&[u8], Option<&[u8]>>, Never> {
  let (header, body) = match rest.split_first_chunk::<8>() {
    Some(chunk) => chunk,
    None => return Ok(Step::Halt(None)),
  };
  let [_, _, _, _, a, b, c, d] = *header;
  let size = u32::from_le_bytes([a, b, c, d]);

  match header {
    [b'd', b'a', b't', b'a', ..] => samples(size, body),
    _ => skip_chunk(size, body),
  }
}

fn samples(size: u32, body: &[u8]) -> Result<Step<&[u8], Option<&[u8]>>, Never> {
  let Ok(long) = index(size);

  Ok(Step::Halt(Some(match body.get(..long) {
    Some(chunk) => chunk,
    None => body,
  })))
}

fn skip_chunk(size: u32, body: &[u8]) -> Result<Step<&[u8], Option<&[u8]>>, Never> {
  let Ok(padded) = index(size.within_limits_add(size & 1));

  Ok(match body.get(padded..) {
    Some(rest) => Step::Again(rest),
    None => Step::Halt(None),
  })
}

const ENOUGH: u32 = 10;

pub const SPEAKS: f32 = 2.5;

pub const LOUD: f32 = 0.20;

pub fn detect_speech(wav: &[u8]) -> Result<VoiceActivity, Never> {
  let Ok(measured) = level(wav);
  measured.activity()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VoiceActivity {
  Speech,
  Silence,
}

impl Level {
  fn activity(self) -> Result<VoiceActivity, Never> {
    let Amplitude(middle) = self.middle;
    let Amplitude(loud) = self.loud;

    Ok(
      match (loud > 0.0, loud >= middle * SPEAKS, middle >= LOUD) {
        (true, true, _) | (_, _, true) => VoiceActivity::Speech,
        _ => VoiceActivity::Silence,
      },
    )
  }
}

pub fn tidy(heard: &str) -> Result<String, Never> {
  let words: Vec<_> = heard
    .lines()
    .map(str::trim)
    .flat_map(
      |line| match (line.chars().next(), line.chars().next_back()) {
        (None, _) | (Some('['), Some(']')) | (Some('('), Some(')')) | (Some('*'), Some('*')) => {
          None
        }
        _ => Some(line),
      },
    )
    .flat_map(str::split_whitespace)
    .collect();

  plainly(&words.join(" "))
}

pub const SHORT: u32 = 6;

pub fn plainly(said: &str) -> Result<String, Never> {
  use std::cmp::Ordering;

  let Ok(spoken) = count_words(said);
  let Ok(length) = Identity::<u32>::SCHEMA.compare(&spoken, &SHORT);

  match length {
    Ordering::Greater => return Ok(said.to_owned()),
    Ordering::Less | Ordering::Equal => {}
  }

  let mut bare = String::with_capacity(said.len());
  let mut previous = Neighbor::Boundary;
  let mut following = said.chars().skip(1).peekable();

  for current in said.chars() {
    let next = following.next();
    let Ok(position) = Neighbor::of(Some(current));
    let cleaned = match current {
      '\'' | '\u{2019}' | '-' => {
        let Ok(joiner) = previous.joiner(current, next, following.peek().copied());
        joiner
      }
      '\u{0e31}'..='\u{0e3a}' | '\u{0e47}'..='\u{0e4e}' => current,
      _ => match position {
        Neighbor::Alphabetic | Neighbor::Numeric => current,
        Neighbor::Boundary => ' ',
      },
    };
    bare.push(cleaned);
    previous = position;
  }

  Ok(bare.split_whitespace().collect::<Vec<&str>>().join(" "))
}

#[derive(Clone, Copy)]
enum Neighbor {
  Alphabetic,
  Numeric,
  Boundary,
}

impl Neighbor {
  fn of(character: Option<char>) -> Result<Self, Never> {
    Ok(match character {
      None => Self::Boundary,
      Some(one) => match (one.is_alphabetic(), one.is_numeric()) {
        (true, _) => Self::Alphabetic,
        (false, true) => Self::Numeric,
        (false, false) => Self::Boundary,
      },
    })
  }

  #[doc = "Keep marks inside a word and before a single letter, as in Dutch 's or 't."]
  fn joiner(self, mark: char, next: Option<char>, beyond: Option<char>) -> Result<char, Never> {
    let Ok(after) = Self::of(next);
    let Ok(end) = Self::of(beyond);

    Ok(match (self, after, end) {
      (Self::Alphabetic | Self::Numeric, Self::Alphabetic | Self::Numeric, _)
      | (Self::Boundary, Self::Alphabetic, Self::Boundary) => mark,
      _ => ' ',
    })
  }
}

fn count_words(said: &str) -> Result<u32, Never> {
  let mut spoken = 0u32;

  for word in said.split_whitespace() {
    let unspaced = word.chars().fold(0u32, |count, one| match one {
      '\u{0e00}'..='\u{0e7f}' => count.within_limits_add(1),
      _ => count,
    });
    spoken = spoken.within_limits_add(unspaced.max(1));
  }

  Ok(spoken)
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_arithmetic::{SignedValue, WithinLimitsAdd, WithinLimitsMultiply};

  #[test]
  fn a_recording_is_one_channel_at_the_rate_the_hearing_wants() {
    assert_eq!(
      RECORDING_FORMAT,
      Pcm {
        rate_hz: 16_000,
        channels: 1,
        sample: Sample::I16,
      }
    );
  }

  #[test]
  fn the_hearing_is_told_the_model_the_file_and_to_say_nothing_else() {
    let (whisper, model) = (Path::new("/keep/whisper-cli"), Path::new("/keep/model.bin"));
    let Ok(arguments) = whisper_arguments(whisper, model, Path::new("/run/said.wav"), "auto");
    assert_eq!(
      arguments,
      [
        "/keep/whisper-cli",
        "--model",
        "/keep/model.bin",
        "--file",
        "/run/said.wav",
        "--language",
        "auto",
        "--threads",
        THREADS,
        "--no-timestamps",
        "--no-prints",
      ]
      .map(OsString::from)
    );
  }

  #[test]
  fn the_hearing_listens_for_the_language_that_was_chosen() {
    for language in &languages::EVERY {
      let Ok(arguments) =
        whisper_arguments(Path::new("w"), Path::new("m"), Path::new("s"), language.key);
      assert_eq!(
        arguments.get(5..7),
        Some([OsString::from("--language"), OsString::from(language.key)].as_slice()),
        "{} was not asked for",
        language.says
      );
    }
  }

  #[test]
  fn what_is_typed_is_handed_over_as_words_and_not_as_options() {
    let Ok(wtype) = Program::Wtype.name();

    assert_eq!(
      typing("-n is a flag"),
      Ok(vec![
        wtype.to_string(),
        "--".to_string(),
        "-n is a flag".to_string()
      ])
    );
  }

  #[test]
  fn what_was_heard_comes_back_as_one_line() {
    let said = "  Hello there, it has been a while.\n\n  How have you been keeping?  \n";
    assert_eq!(
      tidy(said),
      Ok("Hello there, it has been a while. How have you been keeping?".to_string())
    );
  }

  #[test]
  fn a_short_thing_comes_back_with_no_marks_on_it() {
    assert_eq!(tidy("Settings."), Ok("Settings".to_string()));
    assert_eq!(tidy("Blåhaj, please?"), Ok("Blåhaj please".to_string()));
    assert_eq!(tidy("\"Where is it?\""), Ok("Where is it".to_string()));
  }

  #[test]
  fn punctuation_uses_the_original_neighbors_and_preserves_a_single_leading_letter() {
    assert_eq!(tidy("'s ’t -a -1"), Ok("'s ’t -a 1".to_string()));
    assert_eq!(
      tidy("a2-3 4’5 pre--fix"),
      Ok("a2-3 4’5 pre fix".to_string())
    );
    assert_eq!(
      tidy("[noise]\n  *cough*\n(Silence)\n hi!"),
      Ok("hi".to_string())
    );
    assert_eq!(tidy("a b c d e f g!"), Ok("a b c d e f g!".to_string()));
  }

  #[test]
  fn a_sentence_keeps_the_marks_it_came_with() {
    let said = "I'll be there at six, but I might be late, so don't wait for me.";
    assert_eq!(tidy(said), Ok(said.to_string()));
  }

  #[test]
  fn the_marks_inside_words_are_part_of_the_words() {
    assert_eq!(
      tidy("don't -- well-known, isn't it?"),
      Ok("don't well-known isn't it".to_string())
    );
  }

  #[test]
  fn a_language_with_no_spaces_is_counted_by_its_characters() {
    let said = "ฉันไปตลาดเมื่อเช้านี้ และซื้อผลไม้มาด้วย ทั้งหมดสดมาก";
    assert_eq!(tidy(said), Ok(said.to_string()));
  }

  #[test]
  fn the_marks_a_thai_word_is_written_with_are_part_of_the_word() {
    assert_eq!(tidy("สวัสดีค่ะ"), Ok("สวัสดีค่ะ".to_string()));
    assert_eq!(tidy("ขอบคุณ"), Ok("ขอบคุณ".to_string()));
    assert_eq!(tidy("ไปไหน?"), Ok("ไปไหน".to_string()));
  }

  #[test]
  fn a_dutch_plural_keeps_the_apostrophe_that_makes_it_one() {
    assert_eq!(
      tidy("Ik heb twee auto's."),
      Ok("Ik heb twee auto's".to_string())
    );
    assert_eq!(
      tidy("Waar zijn de foto's?"),
      Ok("Waar zijn de foto's".to_string())
    );
  }

  #[test]
  fn a_dutch_word_that_begins_with_an_apostrophe_keeps_it() {
    assert_eq!(
      tidy("'s Ochtends drink ik koffie"),
      Ok("'s Ochtends drink ik koffie".to_string())
    );
    assert_eq!(
      tidy("'t Is koud vandaag"),
      Ok("'t Is koud vandaag".to_string())
    );
    assert_eq!(
      tidy("Geef me 'n moment."),
      Ok("Geef me 'n moment".to_string())
    );
  }

  #[test]
  fn a_quotation_is_not_a_word_that_begins_with_an_apostrophe() {
    assert_eq!(tidy("'hello' she said"), Ok("hello she said".to_string()));
  }

  #[test]
  fn the_line_between_a_name_and_a_sentence_falls_where_it_says_it_does() {
    let asked = "Waar heb ik de sleutels gelaten?";
    assert_eq!(
      tidy(asked),
      Ok("Waar heb ik de sleutels gelaten".to_string()),
      "six words is a name"
    );
    let said = "Waar heb ik de blauwe sleutels gelaten?";
    assert_eq!(
      tidy(said),
      Ok(said.to_string()),
      "seven words is a sentence"
    );
  }

  #[test]
  fn the_thai_marks_that_are_not_letters_survive_a_short_thing() {
    assert_eq!(
      tidy("จันทร์"),
      Ok("จันทร์".to_string()),
      "the silent-letter mark"
    );
    assert_eq!(
      tidy("สัตว์"),
      Ok("สัตว์".to_string()),
      "the same, after a vowel mark"
    );
    assert_eq!(
      tidy("น้ำ"),
      Ok("น้ำ".to_string()),
      "a tone mark and a sara am"
    );
  }

  #[test]
  fn a_thai_word_still_loses_the_punctuation_beside_it() {
    assert_eq!(tidy("น้ำ?"), Ok("น้ำ".to_string()));
  }

  #[test]
  fn a_thai_line_is_counted_by_characters_across_the_gaps() {
    assert_eq!(tidy("หมา ม้า มา"), Ok("หมา ม้า มา".to_string()));
  }

  #[test]
  fn the_marks_for_what_is_not_speech_are_not_words() {
    assert_eq!(tidy("[BLANK_AUDIO]"), Ok("".to_string()));
    assert_eq!(tidy("(wind)\nHello\n*laughs*"), Ok("Hello".to_string()));
  }

  #[test]
  fn wave_reader_skips_odd_chunks_and_accepts_unfinished_recordings() {
    let chunks = b"RIFF....WAVEJUNK\x01\0\0\0x\0data\xff\xff\xff\xffab";
    assert_eq!(data(chunks), Ok(Some(b"ab".as_slice())));
    assert_eq!(data(b"RIFF....WAVEJUNK\x03\0\0\0xyz"), Ok(None));
    assert_eq!(data(b"RIFF....WAVEdata\x02"), Ok(None));
  }

  fn a_wav(samples: &[i16]) -> Result<Vec<u8>, Never> {
    let sound: Vec<u8> = samples.iter().flat_map(|one| one.to_le_bytes()).collect();
    let Ok(length) = console_core_number_conversion::fitted::<_, u32>(sound.len());
    let mut wav = Vec::new();

    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&length.within_limits_add(36).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&16000u32.to_le_bytes());
    wav.extend_from_slice(&32000u32.to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&length.to_le_bytes());
    wav.extend_from_slice(&sound);

    Ok(wav)
  }

  fn a_room(level: i16) -> Result<Vec<i16>, Never> {
    Ok(
      (0..8000)
        .flat_map(|_| [level, level.within_limits_reverse_sign()])
        .collect(),
    )
  }

  fn a_sentence((room, voice): (i16, i16)) -> Result<Vec<i16>, Never> {
    let Ok(mut said) = a_room(room);
    let Ok(spoken) = a_room(voice);

    for (one, spoken_2) in said.iter_mut().skip(4000).take(5000).zip(spoken) {
      *one = spoken_2;
    }

    Ok(said)
  }

  fn heard(samples: &[i16]) -> Result<VoiceActivity, Never> {
    let Ok(wav) = a_wav(samples);

    detect_speech(&wav)
  }

  #[test]
  fn the_quiet_and_the_loud_of_a_recording_are_measured_in_frames() {
    let Ok(room) = a_room(3277);
    let Ok(wav) = a_wav(&room);
    let Ok(heard) = level(&wav);

    assert!((heard.middle.0 - 0.1).abs() < 0.001, "{heard:?}");
    assert!((heard.loud.0 - 0.1).abs() < 0.001, "{heard:?}");
  }

  #[test]
  fn the_samples_are_found_past_whatever_else_the_writer_wrote() {
    let Ok(sentence) = a_sentence((300, 9000));
    let Ok(mut wav) = a_wav(&sentence);
    let extra = b"LIST\x04\x00\x00\x00abcd";

    wav.splice(12..12, extra.iter().copied());

    assert_eq!(detect_speech(&wav), Ok(VoiceActivity::Speech));
  }

  #[test]
  fn what_is_not_a_recording_is_not_a_sentence() {
    assert_eq!(level(b""), Ok(Level::default()));
    assert_eq!(level(b"this is not a wav at all"), Ok(Level::default()));
    assert_eq!(detect_speech(b""), Ok(VoiceActivity::Silence));
  }

  #[test]
  fn a_room_with_no_one_in_it_is_not_asked_about() {
    let Ok(silent) = a_room(0);
    let Ok(humming) = a_room(300);
    let Ok(mumbled) = a_sentence((300, 400));

    assert_eq!(heard(&silent), Ok(VoiceActivity::Silence));
    assert_eq!(heard(&humming), Ok(VoiceActivity::Silence));
    assert_eq!(heard(&mumbled), Ok(VoiceActivity::Silence));
  }

  #[test]
  fn the_gain_knob_moves_the_room_and_not_the_answer() {
    for level in [118_i16, 455, 1541, 4260] {
      let voice = level.within_limits_multiply(8).min(30_000);
      let Ok(room) = a_room(level);
      let Ok(sentence) = a_sentence((level, voice));

      assert_eq!(
        heard(&room),
        Ok(VoiceActivity::Silence),
        "{level} is a room"
      );
      assert_eq!(
        heard(&sentence),
        Ok(VoiceActivity::Speech),
        "{level} is spoken"
      );
    }
  }

  #[test]
  fn talking_all_the_way_through_is_talking() {
    let Ok(talking) = a_room(9000);

    assert_eq!(heard(&talking), Ok(VoiceActivity::Speech));
  }

  #[test]
  fn a_recording_too_short_to_have_a_middle_is_nothing_said() {
    let Ok(talking) = a_room(9000);
    let short: Vec<i16> = talking.into_iter().take(1000).collect();

    assert_eq!(heard(&short), Ok(VoiceActivity::Silence));
  }

  #[test]
  fn the_hearing_is_built_for_the_card_this_machine_has() {
    let Ok(arguments) = configuring(Path::new("/run/whisper.cpp"));
    assert!(arguments.contains(&OsString::from("-DGGML_VULKAN=ON")));
    assert!(arguments.contains(&OsString::from("-DBUILD_SHARED_LIBS=OFF")));
  }

  #[test]
  fn the_source_of_the_hearing_is_pinned() {
    let Ok(arguments) = cloning(Path::new("/run/whisper.cpp"));
    assert_eq!(
      arguments.get(5..8),
      Some(
        ["--branch", WHISPER_AT, WHISPER_FROM]
          .map(OsString::from)
          .as_slice()
      )
    );
    assert!(WHISPER_AT.starts_with('v'), "a tag, not a branch");
  }

  #[test]
  fn the_build_tree_does_not_outlive_the_build() {
    let Ok(making) = making();
    let Ok(runtime) = runtime();
    let Ok(kept) = models_path();
    let Ok(whisper) = whisper();
    let Ok(model) = model();
    let whisper_in = whisper.as_deref().and_then(Path::parent);

    assert!(making.starts_with(&runtime));
    assert_eq!(whisper_in, kept.as_deref());
    assert_eq!(
      whisper_in,
      model.as_deref().and_then(Path::parent),
      "beside the model"
    );
  }

  #[test]
  fn the_recording_waits_where_a_session_ending_clears_it() {
    let Ok(runtime) = runtime();
    let Ok(session) = LocalPlaces::run(console_core_places::application_runtime());
    let Ok(kept) = models_path();

    match session {
      Some(session_root) => assert!(runtime.starts_with(session_root), "{}", runtime.display()),
      None => assert!(runtime.starts_with("/run/user"), "{}", runtime.display()),
    }

    assert_eq!(recording_path(41), Ok(runtime.join("said-41.wav")));
    assert_eq!(taking(), Ok(runtime.join("taking.pid")));
    assert_eq!(model(), Ok(kept.map(|kept_2| kept_2.join(MODEL))));
  }

  #[test]
  fn two_presses_do_not_share_a_recording() {
    let Ok(later) = recording_path(42);

    assert_ne!(recording_path(41), Ok(later));
  }

  #[test]
  fn the_note_says_who_to_stop_and_what_to_read() {
    assert_eq!(
      serialize_note(Note {
        recorder: 1234,
        press: 99
      }),
      Ok("1234 99".to_string())
    );
    assert_eq!(told_by("1234 99"), Ok(Some((1234, 99))));
    assert_eq!(told_by(" 1234  99 \n"), Ok(Some((1234, 99))));
  }

  #[test]
  fn a_note_that_names_no_recording_is_refused() {
    assert_eq!(told_by("1234"), Ok(None));
    assert_eq!(told_by(""), Ok(None));
    assert_eq!(told_by("not a number at all"), Ok(None));
  }
}
