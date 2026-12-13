//! Embed the prebuilt Nix plugin or compile it against the local Hyprland SDK.
//! Track the SDK version header so a Hyprland upgrade rebuilds the plugin.

use std::env;
use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Output;

use console_core_atomic_writes::LocalFiles;
use console_core_external_programs::{Program, command_for};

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
    Some(supplied) => {
      let plugin_path = PathBuf::from(supplied);
      println!("cargo:rerun-if-changed={}", plugin_path.display());
      console_core_atomic_writes::LocalFiles::run(console_core_atomic_writes::filesystem::copy(
        plugin_path,
        output,
      ))?;

      Ok(())
    }
    None => {
      let target = env::var("TARGET").map_err(io::Error::other)?;
      let host = env::var("HOST").map_err(io::Error::other)?;
      let compiler = match env::var_os("CXX") {
        Some(configured) => configured,
        None => {
          let Ok(default) = Program::Cxx.name();

          OsString::from(default)
        }
      };

      match PluginTarget::from(
        host == target && target.starts_with("x86_64-") && target.contains("-linux-"),
      ) {
        PluginTarget::LocalLinux => build_with_local_sdk(compiler, &output),
        PluginTarget::Unavailable => omit_plugin(&output),
      }
    }
  }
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
  let found = match sdk(&["--cflags", "hyprland"]) {
    Ok(found) => found,
    Err(fault) => match fault.kind().cmp(&io::ErrorKind::NotFound) {
      ::core::cmp::Ordering::Equal => return omit_plugin(output),
      ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Greater => return Err(fault),
    },
  };
  let flags = match found.status.code() {
    Some(0) => {
      let flags = String::from_utf8(found.stdout).map_err(io::Error::other)?;
      flags
    }
    Some(_) | None => return omit_plugin(output),
  };
  let version = sdk(&["--atleast-version=0.57", "hyprland"])?;
  let standard = match version.status.code() {
    Some(0) => "-std=c++26",
    Some(_) | None => "-std=c++23",
  };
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

  match status.code() {
    Some(0) => Ok(()),
    Some(_) | None => Err(io::Error::other(format!(
      "building console-cursor exited with {status}"
    ))),
  }
}
