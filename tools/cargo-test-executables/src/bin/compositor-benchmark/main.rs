//! Matched comparisons of compositor release builds using a common integration client.

use console_core_iteration::reject::*;

mod cpu;
mod metrics;
mod native;
mod run;

use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::env;
use std::error::Error;
use std::fs;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

type Result<T> = std::result::Result<T, Box<dyn Error>>;
const BATCHES: &str = "4096";
const USAGE: &str = "just bench-compositor save NAME
just bench-compositor compare BASE CANDIDATE [--cpus 4,6] [--pairs 24] [--margin 3] [--suite all|wayland|render]
just bench-compositor cpu
just bench-compositor native NAME PID idle|typing|scrolling|video|compilation SECONDS";

fn output(command: &mut Command) -> Result<String> {
  let result = command.output()?;
  if !result.status.success() {
    return Err(
      format!(
        "{command:?} failed: {}",
        String::from_utf8_lossy(&result.stderr)
      )
      .into(),
    );
  }
  Ok(String::from_utf8(result.stdout)?.trim().to_owned())
}

fn hash(path: &Path) -> Result<String> {
  let text = output(Command::new("sha256sum").arg(path))?;
  Ok(
    text
      .split_whitespace()
      .next()
      .ok_or("Missing SHA-256")?
      .to_owned(),
  )
}

fn build() -> Result<BTreeMap<String, PathBuf>> {
  let build = Command::new("cargo")
    .args([
      "test",
      "--locked",
      "--release",
      "-p",
      "console-compositor-wayland-service",
      "-p",
      "console-compositor-wayland-desktop",
      "--lib",
      "--bin",
      "console-compositor-service",
      "--test",
      "the_compositor",
      "--no-run",
      "--message-format=json-render-diagnostics",
    ])
    .stderr(std::process::Stdio::inherit())
    .output()?;
  if !build.status.success() {
    return Err("Could not build benchmark executables".into());
  }
  let mut binaries = BTreeMap::new();
  for line in String::from_utf8(build.stdout)?.lines() {
    let item: Value = serde_json::from_str(line)?;
    let Some(path) = item["executable"].as_str() else {
      continue;
    };
    let name = match item["target"]["name"].as_str() {
      Some("the_compositor") => "client",
      Some("console_compositor_wayland_desktop") if item["profile"]["test"] == true => "render",
      Some("console-compositor-service") if item["profile"]["test"] == false => "server",
      _ => continue,
    };
    binaries.insert(name.to_string(), PathBuf::from(path));
  }
  if binaries.len() != 3 {
    return Err(format!("Missing Cargo artifacts, found {binaries:?}").into());
  }
  Ok(binaries)
}

fn toolchain() -> Result<Value> {
  let flags: BTreeMap<_, _> = env::vars()
    .reject(|(k, _)| !k.ends_with("RUSTFLAGS") && !k.starts_with("CARGO_PROFILE_RELEASE_"))
    .collect();
  Ok(json!({"rustc": output(Command::new("rustc").arg("-Vv"))?, "flags": flags}))
}

fn create(folder: &Path) -> Result<()> {
  fs::DirBuilder::new().mode(0o700).create(folder)?;
  Ok(())
}

fn save(folder: &Path) -> Result<()> {
  let files = build()?;
  let source = output(Command::new("git").args(["describe", "--always", "--dirty"]))?;
  create(folder)?;
  let mut hashes = BTreeMap::new();
  for name in ["server", "render"] {
    let destination = folder.join(name);
    fs::copy(&files[name], &destination)?;
    hashes.insert(name, hash(&destination)?);
  }
  let info = json!({"source": source, "build": toolchain()?, "hashes": hashes});
  fs::write(folder.join("build.json"), serde_json::to_vec_pretty(&info)?)?;
  println!("Saved {source} in {}", folder.display());
  Ok(())
}

fn verify(folder: &Path, compiler: &Value) -> Result<Value> {
  let info: Value = serde_json::from_slice(&fs::read(folder.join("build.json"))?)?;
  if info["build"] != *compiler {
    return Err(format!("Compiler or build flags differ for {}", folder.display()).into());
  }
  for name in ["server", "render"] {
    if info["hashes"][name] != hash(&folder.join(name))? {
      return Err(format!("Changed {name} in {}", folder.display()).into());
    }
  }
  Ok(info)
}

fn execute() -> Result<ExitCode> {
  let root = env::var_os("BENCH_DIRECTORY")
    .map(PathBuf::from)
    .unwrap_or_else(|| PathBuf::from("target/compositor-benchmarks"));
  fs::create_dir_all(&root)?;
  let root = fs::canonicalize(root)?;
  let snapshot = |s: &str| -> Result<PathBuf> {
    if !s.starts_with(|c: char| c.is_ascii_alphanumeric())
      || !s
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
    {
      return Err("Use a snapshot name without path separators".into());
    }
    Ok(root.join(s))
  };
  let args: Vec<_> = env::args().skip(1).collect();
  match args.as_slice() {
    [mode, name, pid, workload, seconds] if mode == "native" => {
      native::observe(&snapshot(name)?, pid.parse()?, workload, seconds.parse()?)?;
    }
    [mode, name] if mode == "save" => save(&snapshot(name)?)?,
    [mode, base, candidate, flags @ ..] if mode == "compare" => {
      return run::compare(&root, [snapshot(base)?, snapshot(candidate)?], flags);
    }
    [mode] if mode == "cpu" => cpu::observe(&build()?["client"])?,
    [] => println!("{USAGE}"),
    [flag] if flag == "--help" => println!("{USAGE}"),
    _ => return Err(USAGE.into()),
  }
  Ok(ExitCode::SUCCESS)
}

fn main() -> ExitCode {
  match execute() {
    Ok(status) => status,
    Err(error) => {
      eprintln!("benchmark failed: {error}");
      ExitCode::FAILURE
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn snapshots_are_write_once_and_tampering_is_rejected() -> Result<()> {
    let dir = env::temp_dir().join(format!("compositor-snapshot-test-{}", std::process::id()));
    create(&dir)?;
    let result = check_snapshot(&dir);
    fs::remove_dir_all(&dir)?;
    result
  }

  fn check_snapshot(dir: &Path) -> Result<()> {
    assert!(create(dir).is_err());
    let compiler = json!({"rustc":"test"});
    for name in ["server", "render"] {
      fs::write(dir.join(name), "original")?;
    }
    let digest = hash(&dir.join("server"))?;
    let manifest = json!({"build": compiler, "hashes":{"server":digest, "render":digest}});
    fs::write(dir.join("build.json"), serde_json::to_vec(&manifest)?)?;
    verify(dir, &compiler)?;
    assert!(verify(dir, &Value::Null).is_err());
    fs::write(dir.join("server"), "changed")?;
    assert!(verify(dir, &compiler).is_err());
    Ok(())
  }
}
