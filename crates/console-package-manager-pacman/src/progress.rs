//! What pacman says while it installs, read for how far it has got.
//!
//! The packages stage is nothing on almost every apply and minutes on the one
//! after someone adds a package, and for those minutes the line under it did
//! not move: pacman was told to be quiet, its output went to the terminal
//! unread, and nothing here knew whether it was fetching, unpacking or hung.
//!
//! Pacman is read instead of guessed at. Two of the lines it prints say where
//! it is and both are stable enough to lean on -- ` name downloading...` while
//! it fetches, which is the shape it takes when no one is watching it from a
//! terminal, and `(2/3) installing name` while it writes, which carries its own
//! count and its own total. Everything else it says is passed through to the
//! screen and counted as nothing: the keyring, the integrity check and the file
//! conflicts each print counts of their own, restarting at one, and a bar that
//! believed them would fill four times over.
//!
use console_core_never::Never;

const VERBS: [&str; 5] = [
  "installing",
  "upgrading",
  "reinstalling",
  "downgrading",
  "removing",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PacmanOutput {
  Downloading(String),
  Installing { done: u32, many: u32, name: String },
  Other,
}

pub(super) fn parse_line(line: &str) -> Result<PacmanOutput, Never> {
  let Ok(plain) = console_program_terminal_progress::plain(line);
  let said = plain.trim();

  let downloading = match said.strip_suffix("downloading...") {
    Some(downloading) => downloading,
    None => return counted(said),
  };

  Ok(PacmanOutput::Downloading(downloading.trim().to_string()))
}

struct CountParts<'a> {
  count: &'a str,
  doing: &'a str,
}

struct Counts {
  done: u32,
  many: u32,
}

fn counted(said: &str) -> Result<PacmanOutput, Never> {
  let Ok(parts) = count_parts(said);
  let found = match parts {
    Some(parts_2) => parts_2,
    None => return Ok(PacmanOutput::Other),
  };
  let Ok(numbers) = parsed_counts(found.count);
  let counts = match numbers {
    Some(numbers_2) => numbers_2,
    None => return Ok(PacmanOutput::Other),
  };

  installing(found.doing, counts)
}

fn count_parts(said: &str) -> Result<Option<CountParts<'_>>, Never> {
  let rest = match said.strip_prefix('(') {
    Some(rest) => rest,
    None => return Ok(None),
  };
  let (count, doing) = match rest.split_once(')') {
    Some(pair) => pair,
    None => return Ok(None),
  };

  Ok(Some(CountParts { count, doing }))
}

struct WrittenCounts<'a> {
  done: &'a str,
  many: &'a str,
}

fn parsed_counts(count: &str) -> Result<Option<Counts>, Never> {
  let written = match count.split_once('/') {
    Some((done, many)) => WrittenCounts { done, many },
    None => return Ok(None),
  };

  both_numbers(written)
}

fn both_numbers(counts: WrittenCounts<'_>) -> Result<Option<Counts>, Never> {
  let Ok(parsed_done) = number(NumberText { text: counts.done });
  let done = match parsed_done {
    Some(value) => value,
    None => return Ok(None),
  };
  let Ok(parsed_many) = number(NumberText { text: counts.many });
  let many = match parsed_many {
    Some(value) => value,
    None => return Ok(None),
  };

  Ok(Some(Counts { done, many }))
}

struct NumberText<'a> {
  text: &'a str,
}

fn number(text: NumberText<'_>) -> Result<Option<u32>, Never> {
  Ok(match text.text.trim().parse::<u32>() {
    Ok(value) => Some(value),
    Err(_not_a_number) => None,
  })
}

fn installing(doing: &str, numbers: Counts) -> Result<PacmanOutput, Never> {
  let doing_2 = doing.trim();
  let verb = match VERBS.iter().find(|verb| doing_2.starts_with(*verb)) {
    Some(verb) => verb,
    None => return Ok(PacmanOutput::Other),
  };

  Ok(PacmanOutput::Installing {
    done: numbers.done,
    many: numbers.many,
    name: doing_2.trim_start_matches(*verb).trim().to_string(),
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn the_line_that_names_a_package_being_written_carries_its_own_count() {
    assert_eq!(
      parse_line("(2/3) installing console-fonts"),
      Ok(PacmanOutput::Installing {
        done: 2,
        many: 3,
        name: "console-fonts".to_string()
      })
    );
    assert_eq!(
      parse_line("( 7/12) upgrading linux-firmware"),
      Ok(PacmanOutput::Installing {
        done: 7,
        many: 12,
        name: "linux-firmware".to_string()
      })
    );
  }

  #[test]
  fn a_count_that_is_not_about_a_package_moves_nothing() {
    for line in [
      "(3/3) checking keys in keyring",
      "(1/3) checking package integrity",
      "(2/3) loading package files",
      "(3/3) checking for file conflicts",
      "(1/1) checking available disk space",
    ] {
      assert_eq!(
        parse_line(line),
        Ok(PacmanOutput::Other),
        "{line} was counted"
      );
    }
  }

  #[test]
  fn the_line_pacman_prints_when_no_one_is_watching_it_names_a_download() {
    assert_eq!(
      parse_line(" linux-firmware-20240909.1-1-any downloading..."),
      Ok(PacmanOutput::Downloading(
        "linux-firmware-20240909.1-1-any".to_string()
      ))
    );
  }

  #[test]
  fn what_it_says_in_color_is_read_the_same_as_what_it_says_plain() {
    assert_eq!(
      parse_line("\u{1b}[0;1m(2/3)\u{1b}[0m installing console-fonts"),
      Ok(PacmanOutput::Installing {
        done: 2,
        many: 3,
        name: "console-fonts".to_string()
      })
    );
  }

  #[test]
  fn everything_else_it_says_is_passed_through_and_counted_as_nothing() {
    for line in [
      ":: Retrieving packages...",
      ":: Processing package changes...",
      "warning: console-fonts-1.0 is up to date -- reinstalling",
      "",
      "(",
      "(x/3) installing nothing",
      "(1/) installing nothing",
    ] {
      assert_eq!(
        parse_line(line),
        Ok(PacmanOutput::Other),
        "{line:?} was read as progress"
      );
    }
  }
}
