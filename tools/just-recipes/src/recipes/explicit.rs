use console_core_iteration::reject::*;
use console_core_arithmetic::WithinLimitsAdd;
use std::collections::BTreeMap;
use std::env;
use std::io::{self, BufReader};
use std::path::{Path, PathBuf};
use std::process::Command;

use console_core_atomic_writes::{LocalFiles, filesystem};
use console_core_external_programs::LocalPrograms;
use console_core_external_programs::{self, Installed, Program};
use console_program_lifetime::{Effect, LocalChildren, let_go};

use super::{
  NIGHTLY, Relative, cargo, checked, command_for, environment, read_lines, temporary_dir,
};
use console_core_never::Never;

const RULES: &str = "tools/explicit-rust";
const INDEX: &str = "explicit014_no_index_slice";
const INDEX_CONFIG: &str = "explicit014_no_index_slice/decoder-bounds.toml";
const SHADOW_CONFIG: &str = "explicit073_no_shadowing/av1-macros.toml";
const REVIEWED: &[&str] = &[
  "explicit007_no_bool_return/font-type1-outcomes.toml",
  "explicit008_no_bool_param/reviewed/av1-rectangular-scale.toml",
  "explicit008_no_bool_param/reviewed/av1-superblock-size.toml",
  "explicit008_no_bool_param/reviewed/av1-adst-row-order.toml",
  "explicit008_no_bool_param/reviewed/av1-dc-shortcut.toml",
];

pub(super) fn migration(name: &str, flags: &[String]) -> io::Result<()> {
  let (bin, arguments) = match name {
    "explicit-rust" => return migrate_all(flags),
    "explicit-batch" => ("batch", flags),
    "explicit-repair" => ("repair", flags),
    "explicit-apis" => ("apis", flags),
    _invalid => {
      return Err(io::Error::other(format!(
        "unknown migration recipe {name:?}"
      )));
    }
  };
  run_migration((name, bin), arguments)
}

fn migrate_all(flags: &[String]) -> io::Result<()> {
  let args = fix_arguments(flags)?;
  run_migration(("explicit-rust", "batch"), args)
}

fn fix_arguments(flags: &[String]) -> io::Result<&[String]> {
  let (action, rest) = flags
    .split_first()
    .ok_or_else(|| io::Error::other("Run just explicit-rust fix-all [OPTIONS]."))?;
  (action == "fix-all")
    .then_some(rest)
    .ok_or_else(|| io::Error::other("Run just explicit-rust fix-all [OPTIONS]."))
}

fn run_migration((name, bin): (&str, &str), arguments: &[String]) -> io::Result<()> {
  let Ok(mut run) = cargo(&[NIGHTLY, "run", "--offline", "--locked", "--manifest-path"]);
  let temporary = temporary_dir()?;
  run
    .arg(Path::new(RULES).join("migration-collector/Cargo.toml"))
    .arg("--target-dir")
    .arg(temporary.join("builds/explicit-migration-collector"))
    .args(["--bin", bin, "--"]);

  match name {
    "explicit-rust" => {
      run.arg("fix-all");
      configure(&mut run)?;
    }
    _ => {}
  }

  checked(run.args(arguments))
}

fn configure(run: &mut Command) -> io::Result<()> {
  let Ok(config) = environment("DYLINT_TOML");

  match config {
    Some(_provided) => Ok(()),
    None => match LocalFiles::run(filesystem::metadata("dylint.toml")) {
      Ok(_file) => Ok(()),
      Err(fault) => {
        super::ignore_missing(fault)?;
        use_reviewed(run)
      }
    },
  }
}

fn use_reviewed(run: &mut Command) -> io::Result<()> {
  let config = configuration(&[], REVIEWED)?;
  run.env("DYLINT_TOML", config);
  Ok(())
}

pub(super) fn fix(name: &str, flags: &[String]) -> io::Result<()> {
  match name {
    "explicit-fix" => dylint(None, None, &[], flags),
    "explicit-fix-all" => fix_all(None, flags),
    "explicit-fix-reviewed" => {
      let configs = [
        "explicit017_question_mark_alone/av1-first-slice.toml",
        SHADOW_CONFIG,
        "explicit091_closes_on_exec/local-pipes.toml",
        INDEX_CONFIG,
      ];
      let settings = [
        "explicit051_public_compatibility = true",
        "explicit024_typed_coordinates = true",
        "explicit004_test_results = true",
        "explicit004_fixed_array_bounds = true",
      ];
      let files: Vec<_> = configs
        .into_iter()
        .chain(REVIEWED.iter().copied())
        .collect();
      let config = configuration(&settings, &files)?;
      fix_all(Some(&config), flags)
    }
    _ => targeted_fix(name, flags),
  }
}

fn targeted_fix(name: &str, flags: &[String]) -> io::Result<()> {
  match name {
    "explicit-fix-branches" => dylint(Some("explicit019_no_if"), None, &[], flags),
    "explicit-wrap" => dylint(
      Some("explicit015_no_bare_arithmetic"),
      Some("explicit015_wrapping = true".as_ref()),
      &["--all-targets", "-p"],
      flags,
    ),
    _ => decoder_fix(name, flags),
  }
}

fn decoder_fix(name: &str, flags: &[String]) -> io::Result<()> {
  match name {
    "explicit-index-bulk" => with_file(
      (INDEX, INDEX_CONFIG),
      &[
        "--all-targets",
        "--all-features",
        "-p",
        "console-core-video-decoding-aomedia-video-1",
        "-p",
        "console-core-video-decoding-advanced-video-coding",
        "-p",
        "console-core-video-decoding-high-efficiency-video-coding",
        "-p",
        "console-core-video-decoding-vp9",
        "-p",
        "console-core-paths",
        "-p",
        "console-core-path-rasterizer",
        "-p",
        "console-core-portable-document-syntax",
        "-p",
        "console-core-font-reading",
        "-p",
        "console-core-scalable-vector-graphics-values",
      ],
      flags,
    ),
    "explicit-av1-transform-bounds" => with_file(
      (
        INDEX,
        "explicit014_no_index_slice/av1-transform-bounds.toml",
      ),
      &[
        "-p",
        "console-core-video-decoding-aomedia-video-1",
        "--lib",
        "--all-features",
      ],
      flags,
    ),
    "explicit-shadow-av1" => with_file(
      ("explicit073_no_shadowing", SHADOW_CONFIG),
      &[
        "-p",
        "console-core-video-decoding-aomedia-video-1",
        "--all-targets",
        "--all-features",
      ],
      flags,
    ),
    _invalid => Err(io::Error::other(format!("unknown fix recipe {name:?}"))),
  }
}

fn fix_all(config: Option<&str>, flags: &[String]) -> io::Result<()> {
  dylint(
    None,
    config.map(std::ffi::OsStr::new),
    &["--workspace", "--all-targets", "--all-features"],
    flags,
  )?;
  dylint(
    None,
    config.map(std::ffi::OsStr::new),
    &[
      "-p",
      "console-kernel",
      "-p",
      "console-operating-system-unified-extensible-firmware-interface",
      "--target",
      "x86_64-unknown-uefi",
      "--lib",
      "--bins",
      "--all-features",
    ],
    flags,
  )
}

fn with_file((rule, file): (&str, &str), arguments: &[&str], flags: &[String]) -> io::Result<()> {
  let config = read_config(file)?;
  dylint(Some(rule), Some(config.as_ref()), arguments, flags)
}

fn rustflags() -> Result<std::ffi::OsString, Never> {
  let Ok(previous) = environment("DYLINT_RUSTFLAGS");
  let mut flags = match previous.reject(|value| value.is_empty()) {
    Some(mut value) => {
      value.push(" ");
      value
    }
    None => std::ffi::OsString::new(),
  };
  flags.push("--cap-lints=warn");
  Ok(flags)
}

fn dylint(
  rule: Option<&str>,
  config: Option<&std::ffi::OsStr>,
  defaults: &[&str],
  flags: &[String],
) -> io::Result<()> {
  let Ok(mut run) = cargo(&["dylint", "--fix", "--no-deps"]);

  match rule {
    Some(library) => run.args(["--lib", library]),
    None => run.arg("--all"),
  };

  match config {
    Some(settings) => {
      run.env("DYLINT_TOML", settings);
    }
    None => {}
  }

  let Ok(rustflags) = rustflags();
  checked(
    run
      .arg("--")
      .args(defaults)
      .args(flags)
      .env("DYLINT_RUSTFLAGS", rustflags),
  )
}

fn read_config(file: &str) -> io::Result<String> {
  let path = Relative::new(Path::new(file))?;
  LocalFiles::run(filesystem::read_text(Path::new(RULES).join(path)))
}

fn configuration(settings: &[&str], files: &[&str]) -> io::Result<String> {
  let mut config = String::new();

  for setting in settings {
    config.push_str(setting);
    config.push('\n');
  }

  for file in files {
    let contents = read_config(file)?;
    config.push_str(&contents);
    config.push('\n');
  }

  Ok(config)
}

pub(super) fn summary(name: &str) -> io::Result<()> {
  let counts = match name {
    "explicit" => {
      let cmd = explicit_command()?;
      count_warnings(cmd, lint_warning)
    }
    _literals => {
      let Ok(build_command) = cargo(&[
        "clippy",
        "--quiet",
        "--workspace",
        "--all-targets",
        "--all-features",
        "--message-format=short",
        "--",
        "-W",
        "clippy::default_numeric_fallback",
      ]);
      count_warnings(build_command, literal_warning)
    }
  }?;
  let mut sorted: Vec<_> = counts
    .into_iter()
    .map(|(line, count)| (count, line))
    .collect();
  sorted.sort_unstable_by(|first, second| second.cmp(first));

  for (count, line) in sorted {
    println!("{count:>7} {line}");
  }

  Ok(())
}

fn explicit_command() -> io::Result<Command> {
  let home = cargo_home()?;
  let bin = home.join("bin");
  let Ok(rustup) = Program::Rustup.name();
  let Ok(installed) = LocalPrograms::run(console_core_external_programs::installed(rustup));

  match installed {
    Installed::Yes => {}
    Installed::No => super::require_file(&bin.join("rustup"))
      .map_err(|_| io::Error::other("rustup is required to run Explicit Rust"))?,
  }

  summary_command(bin)
}

fn cargo_home() -> io::Result<PathBuf> {
  let Ok(config) = environment("CARGO_HOME");

  match config.reject(|path| path.is_empty()) {
    Some(path) => Ok(PathBuf::from(path)),
    None => {
      let home =
        env::home_dir().ok_or_else(|| io::Error::other("cannot determine CARGO_HOME"))?;
      Ok(home.join(".cargo"))
    }
  }
}

fn summary_command(bin: PathBuf) -> io::Result<Command> {
  let Ok(previous) = environment("PATH");
  let path = match previous {
    Some(value) => value,
    None => std::ffi::OsString::new(),
  };
  let folders = std::iter::once(bin).chain(env::split_paths(&path));
  let search = env::join_paths(folders).map_err(io::Error::other)?;
  let executable = env::current_exe()?;
  let Ok(mut run) = command_for(executable);
  run
    .arg("rules")
    .env("PATH", search)
    .env("RUSTFLAGS", "--cap-lints warn");

  Ok(run)
}

fn count_warnings(
  mut command: Command,
  count: impl Fn(&str) -> Result<Option<String>, Never>,
) -> io::Result<BTreeMap<String, u32>> {
  let (reader, writer) = io::pipe()?;
  let stderr = writer.try_clone()?;
  command.stdout(writer).stderr(stderr);
  let mut child = let_go().run(&mut command)?;
  let description = format!("{command:?}");
  drop(command);
  let mut warnings = Warnings::default();
  let result = read_lines(BufReader::new(reader), &mut warnings, |summary, line| {
    summary.record(line, &count)
  });
  let exit = LocalChildren::run(child.wait())?;
  result?;
  warnings.finish(exit, description)
}

#[derive(Default)]
struct Warnings {
  counts: BTreeMap<String, u32>,
  errors: Vec<String>,
}

impl Warnings {
  fn record(
    &mut self,
    bytes: &[u8],
    count: &impl Fn(&str) -> Result<Option<String>, Never>,
  ) -> io::Result<()> {
    let raw = std::str::from_utf8(bytes).map_err(io::Error::other)?;
    let line = raw.trim_end_matches('\r');
    let Ok(warning) = count(line);

    match warning {
      Some(key) => {
        let total = self.counts.entry(key).or_insert(0_u32);
        *total = total.within_limits_add(1);
      }
      None => {}
    }

    let Ok(()) = self.keep_error(line);
    Ok(())
  }

  fn keep_error(&mut self, line: &str) -> Result<(), Never> {
    match (
      self.errors.len() < 20,
      line.starts_with("error") || line.contains(": error"),
    ) {
      (true, true) => self.errors.push(line.to_owned()),
      _ => {}
    }

    Ok(())
  }

  fn finish(
    self,
    exit: std::process::ExitStatus,
    description: String,
  ) -> io::Result<BTreeMap<String, u32>> {
    match exit.code() {
      Some(0) => Ok(self.counts),
      Some(_) | None => {
        for error in self.errors {
          eprintln!("{error}");
        }

        Err(io::Error::other(format!(
          "{description} exited with {exit}"
        )))
      }
    }
  }
}

fn lint_warning(line: &str) -> Result<Option<String>, Never> {
  match (line.starts_with("warning: "), line.contains("generated")) {
    (true, false) => normalize(line).map(Some),
    _ => Ok(None),
  }
}

fn normalize(line: &str) -> Result<String, Never> {
  let mut normalized = String::new();
  let mut parts = line.split('`');
  normalized.extend(parts.next());
  let remainder: Vec<_> = parts.collect();

  for pair in remainder.chunks(2) {
    match pair {
      [_quoted, text] => {
        normalized.push('X');
        normalized.push_str(text);
      }
      [dangling] => {
        normalized.push('`');
        normalized.push_str(dangling);
      }
      _ => {}
    }
  }

  Ok(normalized)
}

fn literal_warning(line: &str) -> Result<Option<String>, Never> {
  Ok(
    line
      .contains("default numeric fallback")
      .then(|| line.split('/').nth(1).map(str::to_owned))
      .flatten(),
  )
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn quoted_warning_identifiers_group_together_and_unmatched_quotes_survive() {
    let Ok(group) = lint_warning("warning: `left` shadows `right` in `unfinished");
    assert_eq!(
      group.as_deref(),
      Some("warning: X shadows X in `unfinished")
    );
    let Ok(generated) = lint_warning("warning: generated files");
    assert_eq!(generated, None);
  }
}
