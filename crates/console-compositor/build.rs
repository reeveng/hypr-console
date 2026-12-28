//! Embed the prebuilt Nix plugin or compile it against the local Hyprland SDK.
//! Track the SDK version header so a Hyprland upgrade rebuilds the plugin.

use std::env;
use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Output;

use console_core_atomic_writes::LocalFiles;
use console_core_external_programs::{Program, command_for};
use console_core_never::Never;

const SOURCE: &str = "cursor/plugin.cpp";

enum PluginTarget {
  LocalLinux,
  Unavailable,
}

impl From<bool> for PluginTarget {
  fn from(buildable: bool) -> Self {
    match buildable {
      true => Self::LocalLinux,
      false => Self::Unavailable,
    }
  }
}

#[cfg_attr(
  dylint_lib = "explicit026_env_read_once",
  expect(
    explicit026_env_read_once,
    reason = "read each Cargo build setting once at entry"
  )
)]
fn main() -> io::Result<()> {
  println!("cargo:rerun-if-changed={SOURCE}");
  println!("cargo:rerun-if-env-changed=CXX");
  println!("cargo:rerun-if-env-changed=PKG_CONFIG_PATH");
  println!("cargo:rerun-if-env-changed=CONSOLE_CURSOR_NATIVE_PLUGIN");
  let directory = env::var_os("OUT_DIR").ok_or(io::ErrorKind::NotFound)?;
  let output = PathBuf::from(directory).join("console-cursor.so");

  match env::var_os("CONSOLE_CURSOR_NATIVE_PLUGIN") {
    Some(supplied) => copy_supplied(supplied, output),
    None => {
      let target = env::var("TARGET").map_err(io::Error::other)?;
      let host = env::var("HOST").map_err(io::Error::other)?;
      let Ok(compiler) = cxx_compiler(env::var_os("CXX"));
      let native = PluginTarget::from(host == target);

      build_cursor_plugin(&output, compiler, &target, native)
    }
  }
}

fn build_cursor_plugin(
  output: &Path,
  compiler: OsString,
  target: &str,
  native: PluginTarget,
) -> io::Result<()> {
  let supported = match native {
    PluginTarget::LocalLinux => match PluginTarget::from(target.starts_with("x86_64-")) {
      PluginTarget::LocalLinux => PluginTarget::from(target.contains("-linux-")),
      PluginTarget::Unavailable => PluginTarget::Unavailable,
    },
    PluginTarget::Unavailable => PluginTarget::Unavailable,
  };

  match supported {
    PluginTarget::LocalLinux => build_with_local_sdk(compiler, output),
    PluginTarget::Unavailable => omit_plugin(output),
  }
}

fn copy_supplied(supplied: OsString, output: PathBuf) -> io::Result<()> {
  let plugin_path = PathBuf::from(supplied);
  println!("cargo:rerun-if-changed={}", plugin_path.display());
  console_core_atomic_writes::LocalFiles::run(console_core_atomic_writes::filesystem::copy(
    plugin_path,
    output,
  ))?;

  Ok(())
}

fn cxx_compiler(compiler: Option<OsString>) -> Result<OsString, Never> {
  Ok(match compiler {
    Some(configured) => configured,
    None => {
      let Ok(default) = Program::Cxx.name();

      OsString::from(default)
    }
  })
}

fn sdk(arguments: &[&str]) -> io::Result<Output> {
  let Ok(mut command) = Program::PkgConfig.command();

  console_program_lifetime::Effect::run(
    console_program_lifetime::capture_output(),
    command.args(arguments),
  )
}

fn omit_plugin(output: &Path) -> io::Result<()> {
  LocalFiles::run(console_core_atomic_writes::publish(output, &[])).map_err(io::Error::other)
}

fn build_with_local_sdk(compiler: OsString, output: &Path) -> io::Result<()> {
  println!("cargo:rerun-if-changed=/usr/include/hyprland/src/version.h");
  let detected = sdk_cflags(output)?;
  let found = match detected {
    Some(found) => found,
    None => return Ok(()),
  };

  compile_plugin(compiler, output, found)
}

fn compile_plugin(compiler: OsString, output: &Path, found: Output) -> io::Result<()> {
  let prepared = sdk_flags(found, output)?;
  let flags = match prepared {
    Some(flags) => flags,
    None => return Ok(()),
  };
  let standard = sdk_standard()?;
  let Ok(mut command) = command_for(compiler);
  let status = console_program_lifetime::Effect::run(
    console_program_lifetime::wait_for_exit(),
    command
      .args([
        standard,
        "-O2",
        "-shared",
        "-fPIC",
        "-fno-access-control",
        "-fvisibility=hidden",
      ])
      .args(flags.split_whitespace())
      .arg(SOURCE)
      .arg("-o")
      .arg(output),
  )?;

  built(status)
}

fn built(status: std::process::ExitStatus) -> io::Result<()> {
  match status.code() {
    Some(0) => Ok(()),
    Some(_) | None => Err(io::Error::other(format!(
      "building console-cursor exited with {status}"
    ))),
  }
}

fn sdk_cflags(output: &Path) -> io::Result<Option<Output>> {
  match sdk(&["--cflags", "hyprland"]) {
    Ok(found) => Ok(Some(found)),
    Err(fault) => match fault.kind().cmp(&io::ErrorKind::NotFound) {
      ::core::cmp::Ordering::Equal => {
        omit_plugin(output)?;
        Ok(None)
      }
      ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => Err(fault),
    },
  }
}

fn sdk_flags(found: Output, output: &Path) -> io::Result<Option<String>> {
  match found.status.code() {
    Some(0) => {
      let flags = String::from_utf8(found.stdout).map_err(io::Error::other)?;
      Ok(Some(flags))
    }
    Some(_) | None => {
      omit_plugin(output)?;
      Ok(None)
    }
  }
}

fn sdk_standard() -> io::Result<&'static str> {
  let version = sdk(&["--atleast-version=0.57", "hyprland"])?;

  Ok(match version.status.code() {
    Some(0) => "-std=c++26",
    Some(_) | None => "-std=c++23",
  })
}
