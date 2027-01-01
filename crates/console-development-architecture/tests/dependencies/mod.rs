//! Ownership checks against the current source and shipped configuration.
//!
//! The process audit checks direct literal arguments to process construction
//! and forwarding. Nix package declarations can name tools without running
//! them. Some test fixtures intentionally name the commands they exercise,
//! including the notification integration check's freedesktop tools. The
//! stock session helper and Console's installed binary share a basename.

use console_core_arithmetic::WithinLimitsAdd;
use console_core_iteration::reject::*;
mod responsibilities;
mod tiers;
mod wayland;

use console_core_computer_concepts::Equality;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use cargo_metadata::{Dependency, MetadataCommand, Package};
use console_operating_system_directory_listing::Descend;
use console_device_external_programs::Program;
use console_core_never::Never;
use console_repository::sources::{self, LocalSources, Spelled, Word};

use super::Failure;

const OWNERS: &[(&str, &[Program])] = &[
  (
    "console-device-default-applications",
    &[Program::XdgOpen, Program::XdgMime, Program::XdgSettings],
  ),
  (
    "console-compositor",
    &[Program::Hyprctl, Program::Hyprland, Program::StartHyprland],
  ),
  (
    "console-package-manager-pacman",
    &[Program::Pacman, Program::Yay],
  ),
  ("console-package-manager-flatpak", &[Program::Flatpak]),
  ("console-package-manager-nix", &[Program::Nix]),
  ("console-package-manager-mise", &[Program::Mise]),
  (
    "console-session-cachyos",
    &[
      Program::Steam,
      Program::SteamSetSession,
      Program::StockSessionSelect,
    ],
  ),
  ("console-operating-system-limine-boot-entries", &[Program::Bootctl]),
  ("console-operating-system-linux-gio", &[Program::Gio]),
  (
    "console-operating-system-linux-notifications",
    &[Program::NotifySend],
  ),
  (
    "console-operating-system-linux-screen-capture",
    &[Program::Grim],
  ),
  ("console-bus-freedesktop", &[Program::Busctl, Program::Gdbus]),
];

const INLINE_TEST_MODULES: &[&str] = &[
  "console-device-external-programs/src/lib.rs",
  "console-panel-user-interface/src/tasks.rs",
  "console-application-recovery/src/menu.rs",
];

const NOTIFICATION_CHECK: &str = "console-test-checks/src/notifications.rs";

struct OwnedProgram {
  owner: &'static str,
  program: Program,
  name: &'static str,
  qualified: String,
  aliased: String,
}

fn references() -> Result<Vec<OwnedProgram>, Never> {
  Ok(
    OWNERS
      .iter()
      .flat_map(|(owner, programs)| {
        programs.iter().map(move |program| {
          let Ok(name) = program.name();
          OwnedProgram {
            owner,
            program: *program,
            name,
            qualified: format!("Program::{program:?}"),
            aliased: format!("ExternalProgram::{program:?}"),
          }
        })
      })
      .collect(),
  )
}

struct CommandWords<'a> {
  exact: BTreeSet<&'a str>,
  basenames: BTreeSet<&'a str>,
}

impl<'a> CommandWords<'a> {
  fn from_words(words: impl IntoIterator<Item = &'a str>) -> Result<Self, Never> {
    let exact: BTreeSet<_> = words.into_iter().collect();
    let basenames = exact
      .iter()
      .flat_map(|word| word.rsplit('/').next())
      .collect();

    Ok(Self { exact, basenames })
  }

  fn names(&self, wanted: &OwnedProgram) -> Result<Spelled, Never> {
    let words = match Equality::from(wanted.program == Program::StockSessionSelect) {
      Equality::Equal => &self.exact,
      Equality::Unequal => &self.basenames,
    };
    let basename = wanted.name.rsplit('/').next();
    let found = match Spelled::from(self.exact.contains(wanted.name)) {
      Spelled::Yes => true,
      Spelled::No => basename.is_some_and(|word| words.contains(word)),
    };

    Ok(Spelled::from(found))
  }
}

#[test]
fn only_the_backends_use_their_external_program_variants() -> Result<(), Failure> {
  let root = console_repository::LocalFiles::run(console_repository::root())?;
  let packages = root.join("crates");
  let Ok(references) = references();
  let without_tests: BTreeSet<_> = INLINE_TEST_MODULES.iter().map(Path::new).collect();
  let mut violations = BTreeSet::new();
  let crates = console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::read_directory(&packages),
  )?;

  for entry in crates {
    let mut walk = BackendWalk {
      packages: &packages,
      references: &references,
      without_tests: &without_tests,
      violations: &mut violations,
    };
    let item = entry?;
    note_crate(&mut walk, item)?;
  }

  assert!(violations.is_empty(), "{violations:#?}");

  Ok(())
}

struct BackendWalk<'a> {
  packages: &'a Path,
  references: &'a [OwnedProgram],
  without_tests: &'a BTreeSet<&'a Path>,
  violations: &'a mut BTreeSet<String>,
}

fn note_crate(
  walk: &mut BackendWalk<'_>,
  directory: console_operating_system_atomic_writes::filesystem::DirectoryEntry,
) -> Result<(), Failure> {
  let at = directory.path();
  let package = directory.file_name();
  let Ok(files) = LocalSources::run(sources::under(&at.join("src")));

  for source in files {
    note_source(walk, &package, &source)?;
  }

  Ok(())
}

fn note_source(
  walk: &mut BackendWalk<'_>,
  package: &std::ffi::OsString,
  source: &Path,
) -> Result<(), Failure> {
  let relative = source.strip_prefix(walk.packages)?;
  let text = console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::read_text(source),
  )?;
  let Ok(live) = live_text(walk.without_tests, relative, &text);
  let checked = walk.references.iter().reject(|owned| {
    matches!(
      (
        package == owned.owner,
        relative == Path::new(NOTIFICATION_CHECK),
        &owned.program
      ),
      (true, _, _) | (_, true, Program::NotifySend | Program::Gdbus)
    )
  });
  let Ok(found) = program_violations(relative, live, checked);
  walk.violations.extend(found);

  Ok(())
}

fn live_text<'a>(
  without_tests: &BTreeSet<&Path>,
  relative: &Path,
  text: &'a str,
) -> Result<&'a str, Never> {
  Ok(
    without_tests
      .get(relative)
      .and_then(|_| text.split_once("\nmod tests {"))
      .map_or(text, |(code, _)| code),
  )
}

fn program_violations<'a>(
  file: &Path,
  contents: &str,
  references: impl Iterator<Item = &'a OwnedProgram> + Clone,
) -> Result<BTreeSet<String>, Never> {
  let mut violations = BTreeSet::new();

  for (line, code) in (1_u64..).zip(contents.lines().map(str::trim_start)) {
    let Ok(()) = note_line(file, line, code, references.clone(), &mut violations);
  }

  Ok(violations)
}

fn note_line<'a>(
  file: &Path,
  line: u64,
  code: &str,
  references: impl Iterator<Item = &'a OwnedProgram> + Clone,
  violations: &mut BTreeSet<String>,
) -> Result<(), Never> {
  match code.as_bytes() {
    [b'/', b'/', ..] => return Ok(()),
    _ => {}
  }

  let Ok(literals) = literal_program_arguments(code);
  let typed = Spelled::from(code.contains("Program::"));

  match (typed, literals.exact.len()) {
    (Spelled::No, 0) => Ok(()),
    _ => {
      let mut walk = LineWalk {
        file,
        line,
        code,
        typed,
        literals: &literals,
        violations,
      };
      note_references(&mut walk, references)
    }
  }
}

struct LineWalk<'a> {
  file: &'a Path,
  line: u64,
  code: &'a str,
  typed: Spelled,
  literals: &'a CommandWords<'a>,
  violations: &'a mut BTreeSet<String>,
}

fn note_references<'a>(
  walk: &mut LineWalk<'_>,
  references: impl Iterator<Item = &'a OwnedProgram>,
) -> Result<(), Never> {
  for owned in references {
    let Ok(()) = note_owned(walk, owned);
  }

  Ok(())
}

fn note_owned(walk: &mut LineWalk<'_>, owned: &OwnedProgram) -> Result<(), Never> {
  let Ok(qualified) = match walk.typed {
    Spelled::No => Ok(Spelled::No),
    Spelled::Yes => spelled_program(walk.code, owned),
  };
  let Ok(named) = walk.literals.names(owned);

  match (qualified, named) {
    (Spelled::No, Spelled::No) => {}
    (Spelled::Yes, _) | (Spelled::No, Spelled::Yes) => {
      let _ = walk.violations.insert(format!(
        "{}:{} uses {:?}. Use {}.",
        walk.file.display(),
        walk.line,
        owned.program,
        owned.owner,
      ));
    }
  }

  Ok(())
}

fn spelled_program(code: &str, owned: &OwnedProgram) -> Result<Spelled, Never> {
  match sources::spells(code, Word(&owned.qualified)) {
    Ok(Spelled::Yes) => Ok(Spelled::Yes),
    Ok(Spelled::No) => sources::spells(code, Word(&owned.aliased)),
  }
}

fn literal_program_arguments(code: &str) -> Result<CommandWords<'_>, Never> {
  let literals = [
    concat!("Command::", "new("),
    "OsString::from(",
    ".arg(",
    ".args([",
  ]
  .into_iter()
  .flat_map(|call| code.match_indices(call))
  .flat_map(|(at, called)| {
    code
      .get(at.within_limits_add(called.len())..)
      .and_then(|arguments| arguments.trim_start().strip_prefix('"'))
      .and_then(|value| value.split_once('"'))
      .map(|(word, _)| word)
  });

  CommandWords::from_words(literals)
}

#[test]
fn first_party_applications_use_the_panel_user_interface() -> Result<(), Failure> {
  let root = console_repository::LocalFiles::run(console_repository::root())?;
  let mut metadata = MetadataCommand::new();
  let workspace = metadata.current_dir(root).no_deps().exec()?;
  let mut violations = BTreeSet::new();

  for package in workspace
    .workspace_packages()
    .into_iter()
    .reject(|package| !package.name.as_str().starts_with("console-application-"))
  {
    let Ok(()) = note_application(package, &mut violations);
  }

  assert!(violations.is_empty(), "{violations:#?}");
  Ok(())
}

fn note_application(package: &Package, violations: &mut BTreeSet<String>) -> Result<(), Never> {
  for dependency in &package.dependencies {
    let Ok(()) = note_panel_dependency(package, dependency, violations);
  }

  Ok(())
}

fn note_panel_dependency(
  package: &Package,
  dependency: &Dependency,
  violations: &mut BTreeSet<String>,
) -> Result<(), Never> {
  match dependency.name.as_str() {
    "console-core-shapes" | "console-draw-painting" | "console-draw-surface" => {
      violations.insert(format!(
        "{} depends on {}. Use console-panel-user-interface.",
        package.name, dependency.name
      ));
    }
    _ => {}
  }

  Ok(())
}

const BOOT_MENU_TIMEOUT: &[(&str, &str)] = &[
  (
    "files/etc/systemd/system/console-boot-complete.service",
    "/usr/bin/bootctl set-timeout-oneshot menu-disabled",
  ),
  (
    "files/etc/systemd/system/console-recovery.service",
    "-/usr/bin/bootctl set-timeout-oneshot \"\"",
  ),
];

const VM_COMMANDS: &[(&str, Program, &str)] = &[
  (
    r#"ExecStart = "${pkgs.hyprland}/bin/Hyprland --config ${config}";"#,
    Program::Hyprland,
    "the desktop VM starts a headless compositor with its fixture configuration",
  ),
  (
    r#"${pkgs.nix}/bin/nix-instantiate --store "local?root=$fixture" \"#,
    Program::Nix,
    "the integration VM evaluates nix/tests.nix against an isolated test store",
  ),
];

#[test]
fn shipped_commands_use_the_same_backends() -> Result<(), Failure> {
  let root = console_repository::LocalFiles::run(console_repository::root())?;
  let files = shipped_configuration_files(&root)?;
  let hooks: BTreeMap<_, _> = BOOT_MENU_TIMEOUT
    .iter()
    .map(|(file, text)| (Path::new(file), *text))
    .collect();
  let Ok(references) = references();
  let mut violations = BTreeSet::new();
  let mut timeout_hooks = BTreeSet::new();
  let mut seen_fixtures = BTreeSet::new();

  for file in files {
    let mut walk = ShipWalk {
      root: &root,
      hooks: &hooks,
      references: &references,
      violations: &mut violations,
      timeout_hooks: &mut timeout_hooks,
      seen_fixtures: &mut seen_fixtures,
    };
    note_shipped(&mut walk, &file)?;
  }

  assert!(violations.is_empty(), "{violations:#?}");
  assert_eq!(
    timeout_hooks,
    hooks.into_keys().map(Path::to_path_buf).collect()
  );

  assert_eq!(
    seen_fixtures,
    VM_COMMANDS.iter().map(|(text, _, _)| *text).collect()
  );

  Ok(())
}

struct ShipWalk<'a> {
  root: &'a Path,
  hooks: &'a BTreeMap<&'a Path, &'a str>,
  references: &'a [OwnedProgram],
  violations: &'a mut BTreeSet<String>,
  timeout_hooks: &'a mut BTreeSet<PathBuf>,
  seen_fixtures: &'a mut BTreeSet<&'static str>,
}

fn note_shipped(walk: &mut ShipWalk<'_>, file: &Path) -> Result<(), Failure> {
  let relative = file.strip_prefix(walk.root)?;
  let Ok(language) = ConfigurationLanguage::from_path(file);
  let contents = console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::read_text(file),
  )?;

  for (line, text) in (1_u64..).zip(contents.lines()) {
    note_command(walk, relative, language, line, text)?;
  }

  Ok(())
}

fn note_command(
  walk: &mut ShipWalk<'_>,
  relative: &Path,
  language: ConfigurationLanguage,
  line: u64,
  text: &str,
) -> Result<(), Failure> {
  let Ok(candidate) = command_text(language, text, walk.references);

  match candidate {
    Some(command) => note_named_command(walk, relative, line, command),
    None => Ok(()),
  }
}

fn note_named_command(
  walk: &mut ShipWalk<'_>,
  relative: &Path,
  line: u64,
  command: &str,
) -> Result<(), Failure> {
  match Equality::from(walk.hooks.get(relative).copied() == Some(command.trim())) {
    Equality::Equal => {
      let _ = walk.timeout_hooks.insert(relative.to_path_buf());

      Ok(())
    }
    Equality::Unequal => note_programs(walk, relative, line, command),
  }
}

fn note_programs(
  walk: &mut ShipWalk<'_>,
  relative: &Path,
  line: u64,
  command: &str,
) -> Result<(), Failure> {
  let Ok(words) = CommandWords::from_words(
    command
      .split(|ch: char| !matches!(ch, 'a'..='z' | 'A'..='Z' | '0'..='9' | '/' | '_' | '-'))
      .map(|word| word.trim_start_matches('-')),
  );

  for owned in walk.references {
    let named = NamedCommand {
      relative,
      line,
      command,
      words: &words,
      owned,
    };
    note_program(walk, named)?;
  }

  Ok(())
}

struct NamedCommand<'a> {
  relative: &'a Path,
  line: u64,
  command: &'a str,
  words: &'a CommandWords<'a>,
  owned: &'a OwnedProgram,
}

fn note_program(walk: &mut ShipWalk<'_>, named: NamedCommand<'_>) -> Result<(), Failure> {
  let relative = named.relative;
  let line = named.line;
  let command = named.command;
  let words = named.words;
  let owned = named.owned;
  let Ok(named_2) = words.names(owned);

  match named_2 {
    Spelled::No => Ok(()),
    Spelled::Yes => note_named_program(walk, relative, line, command, owned),
  }
}

fn note_named_program(
  walk: &mut ShipWalk<'_>,
  relative: &Path,
  line: u64,
  command: &str,
  owned: &OwnedProgram,
) -> Result<(), Failure> {
  let Ok(vm_command) = vm_fixture_command(relative, command.trim(), owned.program);

  match vm_command {
    Some(spelling) => walk
      .seen_fixtures
      .insert(spelling)
      .then_some(())
      .ok_or_else(|| Failure::from(format!("duplicate VM fixture command {spelling}"))),
    None => {
      let _ = walk.violations.insert(format!(
        "{}:{line} uses {}. Use {}.",
        relative.display(),
        owned.name,
        owned.owner,
      ));

      Ok(())
    }
  }
}

fn vm_fixture_command(
  at: &Path,
  command: &str,
  program: Program,
) -> Result<Option<&'static str>, Never> {
  match Equality::from(at == Path::new("nix/test-checks.nix")) {
    Equality::Equal => Ok(VM_COMMANDS.iter().find_map(|&(expected, backend, _)| {
      ((&command, &program) == (&expected, &backend)).then_some(expected)
    })),
    Equality::Unequal => Ok(None),
  }
}

fn shipped_configuration_files(root: &Path) -> Result<Vec<PathBuf>, Failure> {
  let mut files = Vec::new();
  configuration_files(&root.join("files"), &mut files)?;
  configuration_files(&root.join("nix"), &mut files)?;
  configuration_files(
    &root.join("crates/console-operating-system-linux/distribution"),
    &mut files,
  )?;
  configuration_files(
    &root
      .join("crates/console-operating-system-unified-extensible-firmware-interface/distribution"),
    &mut files,
  )?;
  files.extend([root.join("configuration.nix"), root.join("flake.nix")]);

  Ok(files)
}

fn configuration_files(directory: &Path, files: &mut Vec<PathBuf>) -> Result<(), Failure> {
  let Ok(entries) = console_operating_system_directory_listing::LocalDirectories::run(
    console_operating_system_directory_listing::recursive(directory, |_| Descend::Into),
  );

  for entry in entries {
    let item = entry?;
    keep_configuration(files, item)?;
  }

  Ok(())
}

fn keep_configuration(files: &mut Vec<PathBuf>, path: PathBuf) -> Result<(), Failure> {
  let extension = path.extension().and_then(|ending| ending.to_str());

  match extension {
    Some("service" | "conf" | "desktop" | "lua" | "nix" | "sh") => keep_regular(files, path),
    Some(_) | None => Ok(()),
  }
}

fn keep_regular(files: &mut Vec<PathBuf>, path: PathBuf) -> Result<(), Failure> {
  let kind = console_operating_system_atomic_writes::LocalFiles::run(
    console_operating_system_atomic_writes::filesystem::link_metadata(&path),
  )?;

  match RegularFile::from(kind.file_type().is_file()) {
    RegularFile::Regular => files.push(path),
    RegularFile::Other => {}
  }

  Ok(())
}

#[derive(Clone, Copy)]
enum ConfigurationLanguage {
  Script,
  Nix,
  Directives,
}

impl ConfigurationLanguage {
  fn from_path(file: &Path) -> Result<Self, Never> {
    Ok(match file.extension().and_then(|ending| ending.to_str()) {
      Some("lua" | "sh") => Self::Script,
      Some("nix") => Self::Nix,
      Some(_) | None => Self::Directives,
    })
  }
}

fn command_text<'a>(
  language: ConfigurationLanguage,
  line: &'a str,
  references: &[OwnedProgram],
) -> Result<Option<&'a str>, Never> {
  let text = line.trim();

  match text.as_bytes() {
    [b'#' | b';', ..] | [b'-', b'-', ..] => Ok(None),
    _ => language_command(language, text, references),
  }
}

fn language_command<'a>(
  language: ConfigurationLanguage,
  text: &'a str,
  references: &[OwnedProgram],
) -> Result<Option<&'a str>, Never> {
  match language {
    ConfigurationLanguage::Script => Ok(Some(text)),
    ConfigurationLanguage::Nix => nix_command(text, references),
    ConfigurationLanguage::Directives => directive_command(text),
  }
}

fn nix_command<'a>(text: &'a str, references: &[OwnedProgram]) -> Result<Option<&'a str>, Never> {
  let Ok(shell) = starts_shell_command(text, references);

  match (text.contains("/bin/").then_some(()), shell) {
    (Some(()), _) | (None, Spelled::Yes) => Ok(Some(text)),
    (None, Spelled::No) => directive_command(text),
  }
}

fn directive_command(text: &str) -> Result<Option<&str>, Never> {
  Ok(text.split_once('=').and_then(|(key, value)| {
    let named = key.trim();
    (match named {
      "TryExec" => true,
      _ => match named.strip_suffix("_cmd") {
        Some(_prefix) => true,
        None => ["Exec", "exec", "on-"]
          .into_iter()
          .any(|prefix| named.starts_with(prefix)),
      },
    })
    .then_some(value)
  }))
}

fn starts_shell_command(line: &str, references: &[OwnedProgram]) -> Result<Spelled, Never> {
  let first = line.split_whitespace().next();

  match first {
    Some("exec" | "command" | "env" | "trap" | "if") => Ok(Spelled::Yes),
    Some(command) => {
      let Ok(words) = CommandWords::from_words([command]);
      let recognized = references
        .iter()
        .any(|owned| words.names(owned) == Ok(Spelled::Yes));

      Ok(Spelled::from(recognized))
    }
    None => Ok(Spelled::No),
  }
}

enum RegularFile {
  Regular,
  Other,
}

impl ::core::convert::From<bool> for RegularFile {
  fn from(regular: bool) -> Self {
    match regular {
      true => Self::Regular,
      false => Self::Other,
    }
  }
}
