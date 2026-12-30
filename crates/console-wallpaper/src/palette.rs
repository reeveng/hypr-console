//! Every color as it was solved, read out of the report.
//!
//! Read rather than resolved, because the engine that solves it is
//! `console-palette`. Resolving it a second time here would be a second place a
//! color could be decided, which is the thing this whole arrangement exists
//! to prevent. `theme/report.md` is the palette written down, and a test in
//! `console-palette` fails if it has fallen behind what `theme/palette.toml`
//! says.

use std::collections::BTreeMap;

use console_core_never::Never;

use crate::Unpainted;

fn row(line: &str) -> Result<Option<(String, String)>, Never> {
  let (name, written) = match line
    .strip_prefix("| ")
    .and_then(|row| row.split_once(" | "))
  {
    Some((name, rest)) => (name.trim_matches('`'), rest),
    None => return Ok(None),
  };
  let color = written
    .split_once(" | ")
    .map_or(written, |(first, _)| first);
  let code = match color.trim_matches('`').strip_prefix('#') {
    Some(code) => code,
    None => return Ok(None),
  };

  color_entry(name, code)
}

fn color_entry(name: &str, code: &str) -> Result<Option<(String, String)>, Never> {
  match (name, code.len()) {
    ("", _) => return Ok(None),
    (_, 6) => {}
    (_, _) => return Ok(None),
  }

  let named = name
    .bytes()
    .all(|byte| matches!(byte, b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'_'));
  let hexadecimal = code.bytes().all(|digit| digit.is_ascii_hexdigit());

  Ok(match (named, hexadecimal) {
    (true, true) => Some((name.to_owned(), code.to_owned())),
    _ => None,
  })
}

pub fn read(report: &str) -> Result<BTreeMap<String, String>, Unpainted> {
  let mut colors: BTreeMap<String, String> = BTreeMap::new();

  for line in report.lines() {
    let Ok(row) = row(line);

    match row {
      Some((name, code)) => {
        let _ = colors.insert(name, code);
      }
      None => {}
    }
  }

  match colors.len() {
    0 => Err(Unpainted::NoColors),
    1.. => Ok(colors),
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_color_is_read_out_of_a_row_of_the_table() {
    assert_eq!(
      row("| `night` | `#110b12` | the deepest ground |"),
      Ok(Some(("night".to_string(), "110b12".to_string())))
    );
  }

  #[test]
  fn a_row_that_is_not_a_color_is_not_one() {
    assert_eq!(row("| name | ratio | where |"), Ok(None));
    assert_eq!(row("| `night` | `#110b1` | short |"), Ok(None));
    assert_eq!(row("nothing at all"), Ok(None));
  }

  #[test]
  fn a_report_holding_no_colors_says_to_run_the_theme() {
    assert!(matches!(read("# nothing here\n"), Err(Unpainted::NoColors)));
  }
}
