use std::error::Error;
use std::path::{Path, PathBuf};

use console_concurrency::Cores;
use console_core_geometry::{Point, Size};
use console_core_never::Never;
use console_core_number_conversion::toward_zero_i64;
use console_core_subtitle_files::{Seconds, Written};
use console_film_decoding::{
  Bitmap, Effect, Facts, Film, FramesPerSecond, LocalFilmFiles, Picture, Pictures, Sound, open,
  run_shared,
};

const EVERY_CODEC: [(&str, Sound); 4] = [
  ("red-then-blue.h264.mp4", Sound::Silent),
  ("red-then-blue.hevc.mp4", Sound::Silent),
  ("red-then-blue.vp9.webm", Sound::Audible),
  ("red-then-blue.av1.mkv", Sound::Silent),
];

const STORED: Size<u32> = Size {
  width: 96,
  height: 64,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Colour {
  Red,
  Blue,
  Neither,
}

#[cfg_attr(
  dylint_lib = "explicit086_no_climbing_join",
  expect(
    explicit086_no_climbing_join,
    reason = "the fixture name is checked to be a single path component before joining"
  )
)]
#[cfg(test)]
fn film(named: &str) -> Result<Film, Box<dyn Error>> {
  assert_eq!(
    Path::new(named).file_name(),
    Some(std::ffi::OsStr::new(named))
  );
  let at: PathBuf = Path::new(env!("CARGO_MANIFEST_DIR"))
    .join("tests/films")
    .join(named);
  let opened = LocalFilmFiles::run(open(&at))?;
  let film = opened.ok_or(format!("{named} was not read as a film"))?;

  Ok(film)
}

fn middle_of(bitmap: &Bitmap) -> Result<Colour, Box<dyn Error>> {
  let middle = Point {
    x: ::core::primitive::u32::wrapping_div(bitmap.size.width, 2),
    y: ::core::primitive::u32::wrapping_div(bitmap.size.height, 2),
  };
  let Ok(pixel) = bitmap.pixel_at(middle);
  let said = pixel.ok_or("the middle is past the end of the picture")?;

  Ok(match said {
    [201..=255, 0..=59, 0..=200, u8::MAX] => Colour::Red,
    [0..=200, 0..=59, 201..=255, u8::MAX] => Colour::Blue,
    _ => Colour::Neither,
  })
}

#[cfg(feature = "soundtrack")]
#[test]
fn a_soundtrack_cursor_cannot_read_the_picture_track_or_change_another_cursor()
-> Result<(), Box<dyn Error>> {
  use console_core_audio_decoding::core::errors::Error as AudioError;
  use console_core_audio_decoding::core::units::Time;
  use console_core_audio_decoding::soundtrack::{Cursor, Soundtrack};

  let silent = film("with-subtitles.av1.mkv")?;
  assert!(silent.select(Time::default())?.is_none());
  assert!(matches!(
    silent.packet(Cursor {
      track: 0,
      sample: 0
    }),
    Err(AudioError::DecodeError(_))
  ));

  let movie = film("red-then-blue.vp9.webm")?;
  let beginning = movie.select(Time::default())?.ok_or("no audio track")?;
  let middle = movie
    .select(Time::from(1u32))?
    .ok_or("seek lost the track")?;
  assert_eq!(beginning.track.id, middle.track.id);
  assert_eq!(beginning.first_sample, 0);
  assert!(middle.first_sample > 0);
  let first = Cursor {
    track: beginning.track.id,
    sample: beginning.first_sample,
  };
  let second = Cursor {
    sample: middle.first_sample,
    ..first
  };
  let Ok(at) = movie.packet(second)?.ts();
  assert!(at > 0);
  assert_eq!(movie.packet(first)?.ts(), Ok(0));
  assert!(matches!(
    movie.packet(Cursor { sample: u32::MAX, ..first }),
    Err(AudioError::IoError(fault)) if fault.kind() == std::io::ErrorKind::UnexpectedEof
  ));
  assert_eq!(movie.packet(second)?.ts(), Ok(at));
  Ok(())
}

#[test]
fn every_codec_says_how_long_how_big_and_whether_it_sounds() -> Result<(), Box<dyn Error>> {
  for (named, sound) in EVERY_CODEC {
    let film = film(named)?;
    let Ok(facts) = film.facts();
    let Facts {
      seconds: Seconds(seconds),
      rate: FramesPerSecond(rate),
      size,
      sound: heard,
      subtitles,
    } = facts.ok_or(format!("{named} has no pictures"))?;

    assert!((seconds - 2.0).abs() < 0.1, "{named} lasts {seconds}");
    assert!((rate - 25.0).abs() < 0.5, "{named} runs at {rate}");
    assert_eq!(size, STORED, "{named}");
    assert_eq!(heard, sound, "{named}");
    assert!(subtitles.is_empty(), "{named}");
  }

  Ok(())
}

fn pictures_from<'a>(
  film: &'a Film,
  named: &str,
  from: Seconds,
) -> Result<Pictures<'a>, Box<dyn Error>> {
  let pictures = film.pictures(from, &console_core_parallel_execution::Serial)?;

  pictures.ok_or_else(|| Box::<dyn Error>::from(format!("{named} has no pictures")))
}

fn decoded_pictures(pictures: &mut Pictures<'_>) -> Result<Vec<Picture>, Box<dyn Error>> {
  let mut seen = Vec::new();

  'over_pictures: for _each in 0..60 {
    let next = Pictures::next_picture().run(pictures)?;

    match next {
      Some(picture) => seen.push(picture),
      None => break 'over_pictures,
    }
  }

  Ok(seen)
}

fn endpoints(seen: &[Picture]) -> Result<(Size<u32>, Colour, Colour), Box<dyn Error>> {
  let first = seen.first().ok_or("no first")?;
  let last = seen.last().ok_or("no last")?;
  let (Ok(opening), Ok(closing)) = (first.color_pixels(), last.color_pixels());
  let starting = middle_of(&opening)?;
  let ending = middle_of(&closing)?;

  Ok((opening.size, starting, ending))
}

#[test]
fn every_codec_starts_red_and_ends_blue_and_shows_every_picture() -> Result<(), Box<dyn Error>> {
  for (named, _) in EVERY_CODEC {
    let film = film(named)?;
    let mut pictures = pictures_from(&film, named, Seconds(0.0))?;
    let seen = decoded_pictures(&mut pictures)?;

    assert_eq!(seen.len(), 50, "{named}");

    let (size, starting, ending) = endpoints(&seen)?;

    assert_eq!(size, STORED, "{named}");
    assert_eq!(starting, Colour::Red, "{named}");
    assert_eq!(ending, Colour::Blue, "{named}");

    let moments: Vec<f64> = seen.iter().flat_map(|picture| picture.at()).collect();

    assert!(
      moments.is_sorted(),
      "{named} came back out of order: {moments:?}"
    );
  }

  Ok(())
}

fn first_after_seek(film: &Film, named: &str) -> Result<Picture, Box<dyn Error>> {
  let mut pictures = pictures_from(film, named, Seconds(1.5))?;
  let next = Pictures::next_picture().run(&mut pictures)?;

  next.ok_or_else(|| {
    Box::<dyn Error>::from(format!("{named} has nothing after a second and a half"))
  })
}

#[test]
fn a_film_started_from_the_middle_starts_at_that_moment() -> Result<(), Box<dyn Error>> {
  for (named, _) in EVERY_CODEC {
    let film = film(named)?;
    let picture = first_after_seek(&film, named)?;
    let Ok(at) = picture.at();
    let Ok(drawn) = picture.color_pixels();
    let seen = middle_of(&drawn)?;

    assert!((at - 1.5).abs() < 0.03, "{named} started at {at}");
    assert_eq!(seen, Colour::Blue, "{named}");
  }

  Ok(())
}

#[test]
fn a_film_shot_on_its_side_is_measured_and_drawn_upright() -> Result<(), Box<dyn Error>> {
  let film = film("turned.h264.mp4")?;
  let Ok(facts) = film.facts();
  let upright = Size {
    width: STORED.height,
    height: STORED.width,
  };

  assert_eq!(facts.map(|facts_2| facts_2.size), Some(upright));

  let first = run_shared(
    Film::first_picture(&console_core_parallel_execution::Serial),
    &film,
  )?;
  let picture = first.ok_or("no first picture")?;
  let Ok(drawn) = picture.color_pixels();
  let seen = middle_of(&drawn)?;

  assert_eq!(drawn.size, upright);
  assert_eq!(seen, Colour::Red);

  Ok(())
}

#[test]
fn a_file_that_is_not_a_film_is_no_film() -> Result<(), Box<dyn Error>> {
  let at = Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");

  let opened = LocalFilmFiles::run(open(&at))?;

  assert!(opened.is_none());

  Ok(())
}

#[test]
fn a_subtitle_track_in_a_film_is_named_and_read_with_its_moments() -> Result<(), Box<dyn Error>> {
  let film = film("with-subtitles.av1.mkv")?;
  let Ok(facts) = film.facts();
  let facts_2 = facts.ok_or("no pictures")?;
  let subtitles = facts_2.subtitles;
  let only = subtitles.first().ok_or("no subtitle track")?;

  assert_eq!(subtitles.len(), 1);
  assert_eq!(
    (only.language.0.as_str(), only.name.as_str(), only.written),
    ("nld", "Nederlands", Written::SubRip)
  );

  let cues = run_shared(Film::cues(only), &film)?;
  let said: Vec<(i64, i64, Vec<String>)> = cues
    .iter()
    .map(|cue| {
      let (Ok(from), Ok(until)) = (whole_milliseconds(cue.from), whole_milliseconds(cue.until));

      (from, until, cue.lines.clone())
    })
    .collect();

  assert_eq!(
    said,
    vec![
      (500, 1200, vec![String::from("Red, at first")]),
      (1300, 1900, vec![String::from("then blue")])
    ]
  );

  Ok(())
}

fn whole_milliseconds(seconds: Seconds) -> Result<i64, Never> {
  toward_zero_i64((seconds.0 * 1000.0).round())
}

#[test]
fn a_picture_drawn_smaller_is_its_own_colours_upright_at_that_size() -> Result<(), Box<dyn Error>>
{
  let Ok(one) = Cores::one();
  let workers = std::num::NonZeroU32::new(3).ok_or("expected three workers")?;
  let Ok(three) = Cores::limited(workers);
  let landscape = Size {
    width: 48,
    height: 32,
  };
  let portrait = Size {
    width: 32,
    height: 48,
  };

  for cores in [one, three] {
    let pictures = EVERY_CODEC
      .into_iter()
      .map(|(named, _)| (named, landscape))
      .chain([("turned.h264.mp4", portrait)]);

    for (named, size) in pictures {
      let drawn = scaled_first_picture(named, size, cores)?;
      let seen = middle_of(&drawn)?;

      assert_eq!((drawn.size, drawn.bytes.len()), (size, 6144), "{named}");
      assert_eq!(seen, Colour::Red, "{named}");
    }
  }

  Ok(())
}

fn scaled_first_picture(
  named: &str,
  size: Size<u32>,
  cores: Cores,
) -> Result<Bitmap, Box<dyn Error>> {
  let film = film(named)?;
  let first = run_shared(
    Film::first_picture(&console_core_parallel_execution::Serial),
    &film,
  )?;
  let picture = first.ok_or(format!("{named} has no first picture"))?;
  let Ok(drawn) = picture.color_pixels_at(size, cores);

  Ok(drawn)
}
