//! The three things about this machine that a person chooses and root owns.
//!
//! ```text
//! console-machine language nl_NL.UTF-8 UTF-8   make it if it is not made, then use it
//! console-machine hour Europe/Amsterdam        where the hour is kept
//! console-machine name legion                  what it answers to
//! ```
//!
//! One program rather than three, because it is one class of thing: what /etc
//! says about who this machine belongs to and where it is. `/etc/locale.recipes`,
//! `/etc/locale.conf`, `/etc/localtime` and `/etc/hostname` are all root's, the
//! panel runs as the person holding the device, and something has to carry it
//! across. `/etc/sudoers.d/console` lets her run this without a password,
//! because a password box on a machine whose only keyboard is drawn by the
//! session is a setting that cannot be changed.
//!
//! What makes that safe is that every word it takes is checked against a list
//! the machine itself holds: a language has to be a line in
//! `/usr/share/i18n/SUPPORTED`, an hour has to be a zone `timedatectl` names,
//! and a name has to be a name a network could look up. A word it does not
//! know is refused here rather than passed on, so there is nothing to hand it
//! that makes it write anything else.
//!
//! Making a language is slow -- glibc compiles it -- and it is the one thing
//! here that is. It says what it is doing on the way through, because the
//! panel is drawing a row that says the same.

use std::path::Path;
use std::process::{ExitCode, Output};

use console_application_settings::languages::{self, LOCALE_CONF, LOCALE_GEN, SUPPORTED};
use console_application_settings::machine::MachineSetting;
use console_application_settings::named::{self, Allowed};
use console_core_arguments::{CommandLine, Operands, ValidationError, read_with};
use console_core_atomic_writes::LocalFiles;
use console_core_atomic_writes::Stored;
use console_core_external_programs::{Effect, LocalPrograms, Program, Programs};

use console_core_never::Never;

const COMMAND: console_core_arguments::Command = console_core_arguments::Command {
  name: "console-machine",
  about: "the three things about this machine that a person chooses and root owns",
  flags: &[],
  operands: Operands::Any("VALUE"),
};

#[derive(Debug, Clone, PartialEq, Eq)]
enum Setting {
  Language { name: String, charset: String },
  Hour(String),
  Name(String),
}

fn setting(words: &[String]) -> Result<Setting, ValidationError> {
  let read = read_with::<MachineSetting, String>(&COMMAND, words);
  let line = read?;
  let chosen = line.require_subcommand()?;

  chosen_setting(&line, chosen)
}

fn chosen_setting(
  line: &CommandLine<MachineSetting>,
  chosen: MachineSetting,
) -> Result<Setting, ValidationError> {
  match chosen {
    MachineSetting::Language => language_setting(line),
    MachineSetting::Hour => hour_setting(line),
    MachineSetting::Name => name_setting(line),
  }
}

fn language_setting(line: &CommandLine<MachineSetting>) -> Result<Setting, ValidationError> {
  let operands = line.exactly(["NAME", "CHARSET"]);
  let [name, charset] = operands?;

  Ok(Setting::Language {
    name: name.clone(),
    charset: charset.clone(),
  })
}

fn hour_setting(line: &CommandLine<MachineSetting>) -> Result<Setting, ValidationError> {
  let operands = line.exactly(["ZONE"]);
  let [zone] = operands?;

  Ok(Setting::Hour(zone.clone()))
}

fn name_setting(line: &CommandLine<MachineSetting>) -> Result<Setting, ValidationError> {
  let operands = line.exactly(["NAME"]);
  let [name] = operands?;

  Ok(Setting::Name(name.clone()))
}

fn main() -> ExitCode {
  let Ok(code) =
    console_application_settings::command::run(std::env::args(), &COMMAND, setting, |asked| apply(&asked));

  code
}

fn apply(chosen: &Setting) -> Result<(), Unset> {
  match chosen {
    Setting::Language { name, charset } => language(Locale { name, charset }),
    Setting::Hour(zone) => hour(zone),
    Setting::Name(name) => called(name),
  }
}

#[derive(Debug)]
enum CommandFailure {
  NoProgram(&'static str),
  WouldNotRun(&'static str, std::io::Error),
  SaidNo(&'static str, String),
  InvalidText(&'static str, std::string::FromUtf8Error),
}

#[derive(Debug)]
enum Unset {
  Command(CommandFailure),
  Read(String, String),
  NotSupported(String),
  NoSuchZone(String),
  NotAName(String),
  Writing(console_core_atomic_writes::Unwritten),
}

impl std::fmt::Display for Unset {
  fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      Unset::Command(fault) => fault.fmt(to),
      Unset::Read(at, fault) => write!(to, "{at} will not be read: {fault}"),
      Unset::NotSupported(line) => write!(to, "{line} is not a language {SUPPORTED} names"),
      Unset::NoSuchZone(zone) => write!(to, "{zone} is not a zone this machine has heard of"),
      Unset::NotAName(name) => write!(
        to,
        "{name} is not a name a network can look up: letters, digits and hyphens, not \
                 starting or ending with one"
      ),
      Unset::Writing(fault) => fault.fmt(to),
    }
  }
}

impl std::fmt::Display for CommandFailure {
  fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      CommandFailure::NoProgram(name) => write!(to, "there is no {name} on this machine"),
      CommandFailure::WouldNotRun(name, fault) => write!(to, "{name} would not run: {fault}"),
      CommandFailure::SaidNo(name, said) => write!(to, "{name} said no: {said}"),
      CommandFailure::InvalidText(name, fault) => {
        write!(to, "{name} returned invalid UTF-8: {fault}")
      }
    }
  }
}

impl std::error::Error for Unset {}

impl From<console_core_atomic_writes::Unwritten> for Unset {
  fn from(fault: console_core_atomic_writes::Unwritten) -> Self {
    Unset::Writing(fault)
  }
}

#[must_use = "this effect does nothing until it is run"]
fn run_output<Dependency: Programs>(
  program: Program,
  arguments: &[&str],
) -> impl Effect<String, Unset, Dependency> {
  move |programs: &mut Dependency| output_with(program, arguments, programs)
}

fn output_with(
  program: Program,
  arguments: &[&str],
  programs: &mut impl Programs,
) -> Result<String, Unset> {
  let Ok(name) = program.name();
  let mut command = match program.command() {
    Ok(command) => command,
    Err(_missing) => return Err(Unset::Command(CommandFailure::NoProgram(name))),
  };
  let out = programs
    .capture(command.args(arguments))
    .map_err(|fault| Unset::Command(CommandFailure::WouldNotRun(name, fault)))?;

  text_of(name, out).map_err(Unset::Command)
}

fn text_of(name: &'static str, out: Output) -> Result<String, CommandFailure> {
  match out.status.code() {
    Some(0) => {
      String::from_utf8(out.stdout).map_err(|fault| CommandFailure::InvalidText(name, fault))
    }
    Some(_) | None => {
      let Ok(details) = stderr_of(&out.stderr);

      Err(CommandFailure::SaidNo(name, details))
    }
  }
}

fn stderr_of(stderr: &[u8]) -> Result<String, Never> {
  Ok(match std::str::from_utf8(stderr) {
    Ok(message) => message.trim().to_string(),
    Err(fault) => format!("stderr was not UTF-8: {fault}"),
  })
}

fn read_file(at: &Path) -> Result<String, Unset> {
  let Ok(read) = LocalFiles::run(console_core_atomic_writes::read(at));

  match read {
    Stored::Text(said) => Ok(said),
    Stored::Absent => Ok(String::new()),
    Stored::Failed(fault) => Err(Unset::Read(at.display().to_string(), fault)),
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Locale<'a> {
  name: &'a str,
  charset: &'a str,
}

struct Generation<'a> {
  was: &'a str,
  written: &'a str,
}

fn language(locale: Locale<'_>) -> Result<(), Unset> {
  let Locale { name, charset } = locale;
  let line = format!("{name} {charset}");
  require_supported(&line)?;

  let recipes = Path::new(LOCALE_GEN);
  let was = read_file(recipes)?;
  let Ok(written) = languages::generating(&was, languages::Line(&line));
  write_generation(
    name,
    recipes,
    Generation {
      was: &was,
      written: &written,
    },
  )?;

  let lang = chosen_lang(locale)?;
  write_conf(&lang)?;

  println!("{lang}");

  Ok(())
}

fn require_supported(line: &str) -> Result<(), Unset> {
  let listed = console_core_atomic_writes::LocalFiles::run(
    console_core_atomic_writes::filesystem::read_text(SUPPORTED),
  )
  .map_err(|fault| Unset::Read(SUPPORTED.to_string(), fault.to_string()))?;
  let Ok(supported) = languages::supported(&listed);
  let known = supported.iter().any(|locale_2| {
    let Ok(said) = locale_2.line();

    said == line
  });
  let () = known
    .then_some(())
    .ok_or_else(|| Unset::NotSupported(line.to_string()))?;

  Ok(())
}

fn write_generation(name: &str, recipes: &Path, generation: Generation<'_>) -> Result<(), Unset> {
  match generation.written.cmp(generation.was) {
    std::cmp::Ordering::Equal => Ok(()),
    std::cmp::Ordering::Less | std::cmp::Ordering::Greater => generate(name, recipes, generation),
  }
}

fn generate(name: &str, recipes: &Path, generation: Generation<'_>) -> Result<(), Unset> {
  LocalFiles::run(console_core_atomic_writes::whole(
    recipes,
    generation.written.as_bytes(),
  ))?;

  println!("making {name}");

  LocalPrograms::run(run_output(Program::LocaleGen, &[]))?;

  Ok(())
}

fn chosen_lang(locale: Locale<'_>) -> Result<String, Unset> {
  let read = languages::read(languages::Named {
    name: locale.name,
    charset: locale.charset,
  });

  Ok(match read {
    Ok(Some(locale_3)) => {
      let Ok(lang) = locale_3.lang();

      lang
    }
    Ok(None) | Err(_) => locale.name.to_string(),
  })
}

fn write_conf(lang: &str) -> Result<(), Unset> {
  LocalFiles::run(console_core_atomic_writes::whole(
    Path::new(LOCALE_CONF),
    format!("LANG={lang}\n").as_bytes(),
  ))?;

  Ok(())
}

fn hour(zone: &str) -> Result<(), Unset> {
  let listed = LocalPrograms::run(run_output(Program::Timedatectl, &["list-timezones"]))?;

  let Ok(zones) = console_application_settings::hours::zones(&listed);

  let _known = zones
    .iter()
    .find(|known| known.as_str() == zone)
    .ok_or_else(|| Unset::NoSuchZone(zone.to_string()))?;

  LocalPrograms::run(run_output(Program::Timedatectl, &["set-timezone", zone]))?;

  println!("{zone}");

  Ok(())
}

fn called(name: &str) -> Result<(), Unset> {
  let Ok(allowed) = named::allowed(name);

  match allowed {
    Allowed::Yes => {}
    Allowed::No => {
      return Err(Unset::NotAName(name.to_string()));
    }
  }

  LocalPrograms::run(run_output(Program::Hostnamectl, &["set-hostname", name]))?;

  println!("{name}");

  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_arguments::Reason;
  use console_core_never::Never;

  fn words(said: &[&str]) -> Result<Vec<String>, Never> {
    Ok(said.iter().map(|word| (*word).to_string()).collect())
  }

  #[test]
  fn each_setting_takes_exactly_the_words_it_names() {
    let Ok(language) = words(&["language", "nl_NL.UTF-8", "UTF-8"]);
    let Ok(hour) = words(&["hour", "Europe/Amsterdam"]);
    let Ok(half) = words(&["language", "nl_NL.UTF-8"]);
    let Ok(spare) = words(&["name", "legion", "go"]);

    assert_eq!(
      setting(&language),
      Ok(Setting::Language {
        name: "nl_NL.UTF-8".to_string(),
        charset: "UTF-8".to_string()
      })
    );
    assert_eq!(
      setting(&hour),
      Ok(Setting::Hour("Europe/Amsterdam".to_string()))
    );
    assert_eq!(
      setting(&half).map_err(|refusal| refusal.reason),
      Err(Reason::MissingOperands(vec!["CHARSET"]))
    );
    assert_eq!(
      setting(&spare).map_err(|refusal| refusal.reason),
      Err(Reason::ExtraArgument("go".to_string()))
    );
  }

  #[test]
  fn it_refuses_a_setting_it_does_not_own_before_it_writes_anything() {
    let Ok(owner) = words(&["owner", "root"]);

    assert_eq!(
      setting(&owner).map_err(|refusal| refusal.reason),
      Err(Reason::NoSuchSubcommand("owner".to_string()))
    );
  }
}
