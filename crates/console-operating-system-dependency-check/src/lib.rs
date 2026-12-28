//! Registered executables, exact deployment paths and additional build inputs.

use console_core_arithmetic::WithinLimitsAdd;
use console_core_iteration::reject::*;
use std::ffi::{OsStr, OsString};
use std::io::{self, Write};
use std::path::Path;
use std::process::{Command, ExitCode, ExitStatus, Stdio};

use console_core_never::Never;

use console_core_external_programs::{
  EVERY, Effect, Installed, LocalPrograms, Origin, Program, Programs, provide,
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Profile {
  Desktop,
  Handheld,
  Development,
  Optional,
}

impl Profile {
  fn name(self) -> Result<&'static str, Never> {
    Ok(match self {
      Self::Desktop => "desktop",
      Self::Handheld => "handheld",
      Self::Development => "development",
      Self::Optional => "optional",
    })
  }

  fn about(self) -> Result<&'static str, Never> {
    Ok(match self {
      Self::Desktop => "Arch/CachyOS desktop programs, device files, and runtime data (default)",
      Self::Handheld => "CachyOS Steam and Gamescope session switching, and boot helpers",
      Self::Development => "build and test tools, native library metadata, and QEMU firmware",
      Self::Optional => "OBS, Nix, fingerprint service registration, and WPE WebKit libraries",
    })
  }

  fn of(origin: Origin) -> Result<Self, Never> {
    Ok(match origin {
      Origin::Package(_) | Origin::Arch => Self::Desktop,
      Origin::Handheld => Self::Handheld,
      Origin::Developing => Self::Development,
      Origin::Optional => Self::Optional,
    })
  }
}

#[derive(Clone, Copy)]
enum Kind {
  Executable,
  Path,
  PkgConfig,
}

use Kind::{Executable, PkgConfig};

const DESKTOP: &[(Kind, &str)] = &[
  (Executable, "/usr/bin/chgrp"),
  (Executable, "/usr/bin/chmod"),
  (Executable, "/usr/bin/rm"),
  (Executable, "/usr/bin/setfacl"),
  (Executable, "/usr/bin/syncthing"),
  (Executable, "/usr/bin/systemctl"),
  (Executable, "/usr/lib/polkit-kde-authentication-agent-1"),
  (Executable, "inputplumber"),
  (Kind::Path, "/dev/uinput"),
  (Kind::Path, "/usr/share/X11/xkb/rules/evdev"),
  (Kind::Path, "/usr/share/i18n/SUPPORTED"),
  (Kind::Path, "/usr/share/iso-codes/json/iso_3166-1.json"),
  (Kind::Path, "/usr/share/iso-codes/json/iso_639-3.json"),
  (Kind::Path, "/usr/share/mime/globs2"),
  (Kind::Path, "/usr/share/zoneinfo/zone1970.tab"),
];

const HANDHELD: &[(Kind, &str)] = &[
  (Executable, "/usr/bin/bootctl"),
  (Executable, "/usr/bin/chown"),
  (Executable, "/usr/bin/sh"),
  (Executable, "/usr/bin/sudo"),
  (Executable, "/usr/bin/systemd-sysusers"),
  (Kind::Path, "/usr/lib/systemd/user/gamescope-session.target"),
  (
    Kind::Path,
    "/usr/share/wayland-sessions/gamescope-session.desktop",
  ),
];

const DEVELOPMENT: &[(Kind, &str)] = &[
  (Executable, "awk"),
  (Executable, "bash"),
  (Executable, "cargo-dylint"),
  (Executable, "cc"),
  (Executable, "dirname"),
  (Executable, "docker"),
  (Executable, "dylint-link"),
  (Executable, "find"),
  (Executable, "glslangValidator"),
  (Executable, "grep"),
  (Executable, "head"),
  (Executable, "install"),
  (Executable, "node"),
  (Executable, "npm"),
  (Executable, "realpath"),
  (Executable, "rustc"),
  (Executable, "rustfmt"),
  (Executable, "sed"),
  (Executable, "sort"),
  (Executable, "spirv-val"),
  (Executable, "tail"),
  (Executable, "timeout"),
  (Executable, "tr"),
  (PkgConfig, "libcrypt"),
  (PkgConfig, "pam"),
  (PkgConfig, "vulkan"),
  (PkgConfig, "wayland-client"),
  (Kind::Path, "/usr/share/edk2/x64/OVMF.4m.fd"),
];

const OPTIONAL: &[(Kind, &str)] = &[
  (Executable, "obs"),
  (PkgConfig, "wpe-webkit-2.0 >= 2.54"),
  (PkgConfig, "wpe-platform-headless-2.0"),
  (
    Kind::Path,
    "/usr/share/dbus-1/system-services/net.reactivated.Fprint.service",
  ),
];

const PROFILES: &[(Profile, &[(Kind, &str)])] = &[
  (Profile::Desktop, DESKTOP),
  (Profile::Handheld, HANDHELD),
  (Profile::Development, DEVELOPMENT),
  (Profile::Optional, OPTIONAL),
];

#[derive(Clone, Copy)]
pub enum Invocation {
  Standalone,
  Doctor,
}

impl Invocation {
  fn usage(self, output: &mut impl Write) -> io::Result<()> {
    let command = match self {
      Self::Standalone => "console-dependencies",
      Self::Doctor => "console doctor",
    };
    writeln!(
      output,
      "\
Usage: {command} [--report-only] [PROFILE]
       {command} [--report-only] executable NAME...
       {command} [--report-only] path PATH...
       {command} [--report-only] pkg-config MODULE...

Profiles:"
    )?;

    for &(profile, _) in PROFILES {
      let Ok(name) = profile.name();
      let Ok(about) = profile.about();
      writeln!(output, "  {name:<13} {about}")?;
    }

    writeln!(
      output,
      "  all           Run every profile, including optional integrations

Individual checks:
  executable    Check a name on PATH or an exact executable path
  path          Check that a file, directory, device, or symlink target exists
  pkg-config    Check a module, optionally with a version constraint

Options:
  -h, --help    Show this help
  --report-only  Exit successfully when checks find unavailable dependencies

Examples:
  {command} development
  {command} --report-only all
  {command} pkg-config 'wpe-webkit-2.0 >= 2.54'

The checks are read-only and use the current account's environment.
Exit status 1 means a dependency is missing or could not be checked.
Exit status 2 means the arguments are invalid."
    )
  }
}

enum OnUnavailable {
  Report,
  Fail,
}

pub trait DependencyProbe: Programs {
  fn wait(&mut self, command: &mut Command) -> io::Result<ExitStatus>;
}

impl DependencyProbe for LocalPrograms {
  fn wait(&mut self, command: &mut Command) -> io::Result<ExitStatus> {
    console_core_processes::Effect::run(console_core_processes::wait_for_exit(), command)
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn run<'request, Dependency: DependencyProbe>(
  invocation: Invocation,
  arguments: &'request [OsString],
  output: &'request mut impl Write,
  errors: &'request mut impl Write,
) -> impl Effect<ExitCode, io::Error, Dependency> + 'request {
  move |programs: &mut Dependency| inspect(invocation, arguments, output, errors, programs)
}

fn inspect(
  invocation: Invocation,
  arguments: &[OsString],
  output: &mut impl Write,
  errors: &mut impl Write,
  programs: &mut impl DependencyProbe,
) -> io::Result<ExitCode> {
  let Ok((mode, requested)) = inspect_requested(arguments);

  match requested {
    [] => profiles(invocation, mode, [Profile::Desktop], output, programs),
    [argument] => match argument.to_str() {
      Some("-h" | "--help") => {
        invocation.usage(output)?;
        Ok(ExitCode::SUCCESS)
      }
      Some("all") => profiles(
        invocation,
        mode,
        PROFILES.iter().map(|&(profile, _)| profile),
        output,
        programs,
      ),
      Some(name) => {
        let selected = PROFILES
          .iter()
          .find(|&&(candidate, _)| candidate.name() == Ok(name));

        match selected {
          Some(&(profile, _)) => profiles(invocation, mode, [profile], output, programs),
          None => usage_error(invocation, errors),
        }
      }
      None => usage_error(invocation, errors),
    },
    [command, names @ ..] => {
      let kind = match command.to_str() {
        Some("executable") => Executable,
        Some("path") => Kind::Path,
        Some("pkg-config") => PkgConfig,
        Some(_) | None => return usage_error(invocation, errors),
      };

      report(
        invocation,
        mode,
        names.iter().map(|name| (kind, name.as_os_str(), None)),
        output,
        programs,
      )
    }
  }
}

fn inspect_requested(arguments: &[OsString]) -> Result<(OnUnavailable, &[OsString]), Never> {
  Ok(
    match arguments
      .split_first()
      .reject(|(flag, _)| *flag != "--report-only")
    {
      Some((_, rest)) => (OnUnavailable::Report, rest),
      None => (OnUnavailable::Fail, arguments),
    },
  )
}

fn usage_error(invocation: Invocation, errors: &mut impl Write) -> io::Result<ExitCode> {
  invocation.usage(errors)?;
  Ok(ExitCode::from(2))
}

fn profiles(
  invocation: Invocation,
  mode: OnUnavailable,
  selection: impl IntoIterator<Item = Profile>,
  output: &mut impl Write,
  probe: &mut impl DependencyProbe,
) -> io::Result<ExitCode> {
  let selected: Vec<_> = selection.into_iter().collect();
  let programs = EVERY.iter().flat_map(|program| {
    let Ok(origin) = program.origin();
    let Ok(profile) = Profile::of(origin);
    let Ok(name) = program.name();
    let source = match origin {
      Origin::Package(package) => Source::ArchPackage(package),
      Origin::Arch | Origin::Handheld | Origin::Developing | Origin::Optional => {
        Source::Profile(profile)
      }
    };

    selected
      .contains(&profile)
      .then_some((Executable, OsStr::new(name), Some(source)))
  });
  let extra = PROFILES
    .iter()
    .reject(|(profile, _)| !selected.contains(profile))
    .flat_map(|(profile, checks)| {
      checks
        .iter()
        .map(move |&(kind, name)| (kind, OsStr::new(name), Some(Source::Profile(*profile))))
    });

  report(invocation, mode, programs.chain(extra), output, probe)
}

enum Source {
  ArchPackage(&'static str),
  Profile(Profile),
}

fn report<'a>(
  invocation: Invocation,
  mode: OnUnavailable,
  checks: impl IntoIterator<Item = (Kind, &'a OsStr, Option<Source>)>,
  output: &mut impl Write,
  programs: &mut impl DependencyProbe,
) -> io::Result<ExitCode> {
  let mut missing = 0_u64;
  let mut unchecked = 0_u64;

  for (kind, name, origin) in checks {
    let source = match (invocation, origin) {
      (Invocation::Doctor, Some(Source::ArchPackage(package))) => {
        format!(" (Arch package {package})")
      }
      (Invocation::Standalone, Some(Source::ArchPackage(package))) => format!(" ({package})"),
      (_, Some(Source::Profile(profile))) => {
        let Ok(label) = profile.name();
        format!(" ({label})")
      }
      (_, None) => String::new(),
    };
    let Ok((label, name_for_display)) = report_for_origin(kind, name);

    match check(kind, name, programs) {
      Ok(Installed::Yes) => writeln!(output, "present  {label} {name_for_display}{source}")?,
      Ok(Installed::No) => {
        writeln!(output, "missing  {label} {name_for_display}{source}")?;
        missing = missing.within_limits_add(1);
      }
      Err(error) => {
        writeln!(
          output,
          "could not check {label} {name_for_display}{source} — {error}"
        )?;
        unchecked = unchecked.within_limits_add(1);
      }
    }
  }

  let summary = match (missing, unchecked) {
    (0, 0) => writeln!(output, "\nAll selected dependencies are available."),
    (1, 0) => writeln!(output, "\nOne selected dependency is missing."),
    (count, 0) => writeln!(output, "\n{count} selected dependencies are missing."),
    (0, 1) => writeln!(output, "\nOne selected dependency could not be checked."),
    (0, count) => writeln!(
      output,
      "\n{count} selected dependencies could not be checked."
    ),
    (absent, unconfirmed) => {
      writeln!(
        output,
        "\nSome dependencies are unavailable ({absent} missing, {unconfirmed} unchecked)."
      )
    }
  };
  summary?;

  Ok(match (missing, unchecked, mode) {
    (0, 0, OnUnavailable::Fail) | (_, _, OnUnavailable::Report) => ExitCode::SUCCESS,
    (_, _, OnUnavailable::Fail) => ExitCode::FAILURE,
  })
}

fn report_for_origin(
  kind: Kind,
  name: &OsStr,
) -> Result<(&str, std::borrow::Cow<'_, str>), Never> {
  let label = match kind {
    Executable => "executable",
    Kind::Path => "path",
    PkgConfig => "pkg-config",
  };
  let name_for_display = match name.to_str() {
    Some(text) => std::borrow::Cow::Borrowed(text),
    None => std::borrow::Cow::Owned(format!("{name:?}")),
  };
  Ok((label, name_for_display))
}

fn check(kind: Kind, name: &OsStr, programs: &mut impl DependencyProbe) -> io::Result<Installed> {
  match kind {
    Executable => presence(provide(name).run(programs)),
    Kind::Path => presence(programs.metadata(Path::new(name))),
    PkgConfig => {
      let mut command = Program::PkgConfig.provide().run(programs)?;
      command
        .args(["--exists", "--"])
        .arg(name)
        .stdin(Stdio::null());
      let status = programs.wait(&mut command).map_err(|error| {
        io::Error::new(error.kind(), format!("cannot run pkg-config: {error}"))
      })?;

      check_pkg_config(status)
    }
  }
}

fn check_pkg_config(status: ExitStatus) -> io::Result<Installed> {
  match status.code() {
    Some(0) => Ok(Installed::Yes),
    Some(1) => Ok(Installed::No),
    Some(_) | None => Err(io::Error::other(format!("pkg-config exited with {status}"))),
  }
}

fn presence<T>(observed: io::Result<T>) -> io::Result<Installed> {
  match observed {
    Ok(_) => Ok(Installed::Yes),
    Err(error) => match error.kind().cmp(&io::ErrorKind::NotFound) {
      std::cmp::Ordering::Equal => Ok(Installed::No),
      std::cmp::Ordering::Less | std::cmp::Ordering::Greater => Err(error),
    },
  }
}
