//! Embed the prebuilt Nix plugin or compile it against the local Hyprland SDK.
//! Track the SDK version header so a Hyprland upgrade rebuilds the plugin.

use std::env;
use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const SOURCE: &str = "cursor/plugin.cpp";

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
        None => OsString::from("c++"),
      };

      match (host == target && target.starts_with("x86_64-") && target.contains("-linux-"))
        .then_some(())
      {
        Some(()) => build_with_local_sdk(compiler, &output),
        None => omit_plugin(&output),
      }
    }
  }
}

#[cfg_attr(
  dylint_lib = "explicit036_no_program_by_name",
  expect(
    explicit036_no_program_by_name,
    reason = "Cargo uses the optional host SDK's pkg-config"
  )
)]
fn sdk(arguments: &[&str]) -> io::Result<Output> {
  console_program_lifetime::Effect::run(
    console_program_lifetime::capture_output(),
    &mut Command::new("pkg-config").args(arguments),
  )
}

#[cfg_attr(
  dylint_lib = "explicit040_no_torn_write",
  expect(
    explicit040_no_torn_write,
    reason = "the complete output is an empty file in Cargo's private build directory"
  )
)]
fn omit_plugin(output: &Path) -> io::Result<()> {
  fs::File::create(output).map(drop)
}

fn build_with_local_sdk(compiler: OsString, output: &Path) -> io::Result<()> {
  println!("cargo:rerun-if-changed=/usr/include/hyprland/src/version.h");
  let found = match sdk(&["--cflags", "hyprland"]) {
    Ok(found) => found,
    Err(fault) => match (fault.kind() == io::ErrorKind::NotFound).then_some(()) {
      Some(()) => return omit_plugin(output),
      None => return Err(fault),
    },
  };
  let flags = match found.status.success().then_some(()) {
    Some(()) => {
      let flags = String::from_utf8(found.stdout).map_err(io::Error::other)?;
      flags
    }
    None => return omit_plugin(output),
  };
  let version = sdk(&["--atleast-version=0.57", "hyprland"])?;
  let standard = match version.status.success().then_some(()) {
    Some(()) => "-std=c++26",
    None => "-std=c++23",
  };
  let status = console_program_lifetime::Effect::run(
    console_program_lifetime::wait_for_exit(),
    Command::new(compiler)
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

  match status.success().then_some(()) {
    Some(()) => Ok(()),
    None => Err(io::Error::other(format!(
      "building console-cursor exited with {status}"
    ))),
  }
}
