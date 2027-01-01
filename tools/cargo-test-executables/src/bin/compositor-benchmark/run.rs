use console_core_iteration::reject::*;
use super::{BATCHES, Result, USAGE, build, create, hash, metrics, toolchain, verify};
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const CPU: &str = "/sys/devices/system/cpu";
type Profile = BTreeMap<PathBuf, String>;

pub(super) fn available() -> Result<BTreeSet<u32>> {
  let status = fs::read_to_string("/proc/self/status")?;
  let list = status
    .lines()
    .find_map(|s| s.strip_prefix("Cpus_allowed_list:"))
    .ok_or("Missing CPU affinity")?;
  let mut cpus = BTreeSet::new();
  for part in list.trim().split(',') {
    let (a, b) = part.split_once('-').unwrap_or((part, part));
    cpus.extend(a.parse::<u32>()?..=b.parse::<u32>()?);
  }
  Ok(cpus)
}

fn select(cpus: Option<&str>) -> Result<BTreeSet<u32>> {
  let allowed = available()?;
  let selected = match cpus {
    Some(list) => list
      .split(',')
      .map(str::parse)
      .collect::<std::result::Result<_, _>>()?,
    None => {
      let mut seen = BTreeSet::new();
      let mut cores = BTreeSet::new();
      for cpu in &allowed {
        let path = format!("{CPU}/cpu{cpu}/topology/thread_siblings_list");
        if seen.insert(fs::read_to_string(path)?) {
          cores.insert(*cpu);
          if cores.len() == 2 {
            break;
          }
        }
      }
      cores
    }
  };
  if selected.len() < 2 || !selected.is_subset(&allowed) {
    return Err("Select at least two available logical CPUs with --cpus".into());
  }
  Ok(selected)
}

pub(super) fn profile(cpus: &BTreeSet<u32>) -> Result<Profile> {
  let mut paths = vec![
    PathBuf::from("/sys/firmware/acpi/platform_profile"),
    Path::new(CPU).join("cpufreq/boost"),
  ];
  for supply in fs::read_dir("/sys/class/power_supply")? {
    paths.push(supply?.path().join("online"));
  }
  let mut result = Profile::new();
  for cpu in cpus {
    let dir = PathBuf::from(format!("{CPU}/cpu{cpu}/cpufreq"));
    let governor = dir.join("scaling_governor");
    result.insert(
      governor.clone(),
      fs::read_to_string(governor)?.trim().to_owned(),
    );
    paths.push(dir.join("energy_performance_preference"));
    paths.push(dir.join("scaling_max_freq"));
  }
  for path in paths {
    if path.try_exists()? {
      let value = fs::read_to_string(&path)?;
      result.insert(path, value.trim().to_owned());
    }
  }
  Ok(result)
}

struct Session {
  cpus: BTreeSet<u32>,
  initial: Profile,
  client: PathBuf,
  report: PathBuf,
}

impl Session {
  fn check(&self) -> Result<()> {
    if profile(&self.cpus)? != self.initial || !self.cpus.is_subset(&available()?) {
      return Err("Power settings or CPU availability changed, discarding comparison".into());
    }
    Ok(())
  }

  fn measure(&self, folder: &Path, log: &Path, render: bool) -> Result<metrics::Metrics> {
    let mut command = Command::new("timeout");
    let affinity = self
      .cpus
      .iter()
      .map(u32::to_string)
      .collect::<Vec<_>>()
      .join(",");
    command.args(["-k", "5", "180", "taskset", "--cpu-list", &affinity]);
    for (key, _) in env::vars().reject(|(k, _)| !k.starts_with("BENCH_")) {
      command.env_remove(key);
    }
    if render {
      command.arg(folder.join("render")).args([
        "benchmark_handheld_scanout_rotation",
        "benchmark_stationary_focus",
      ]);
    } else {
      command
        .arg(&self.client)
        .args([
          "compare_wayland_compositors",
          "benchmark_stateful_ui_feedback",
        ])
        .env("BENCH_COMPOSITOR_BINARY", folder.join("server"))
        .env("BENCH_WAYLAND_MODE", "throughput")
        .env("BENCH_BATCH_SAMPLES", BATCHES);
    }
    let stream = File::create(log)?;
    command
      .args(["--ignored", "--nocapture", "--test-threads=1"])
      .stdout(stream.try_clone()?)
      .stderr(stream);
    self.check()?;
    let mut child = command.spawn()?;
    let mut settings = Ok(());
    let exit = loop {
      if let Some(status) = child.try_wait()? {
        break status;
      }
      thread::sleep(Duration::from_millis(100));
      if settings.is_ok() {
        settings = self.check();
      }
    };
    settings?;
    self.check()?;
    if !exit.success() {
      return Err(format!("Workload failed, inspect {}", log.display()).into());
    }
    metrics::parse(&fs::read_to_string(log)?, render)
  }
}

pub fn compare(root: &Path, folders: [PathBuf; 2], flags: &[String]) -> Result<ExitCode> {
  let mut pairs: usize = 24;
  let mut margin: f64 = 3.0;
  let mut suite = "all";
  let mut selected = None;
  for flag in flags.chunks(2) {
    let [key, value] = flag else {
      return Err(USAGE.into());
    };
    match key.as_str() {
      "--pairs" => pairs = value.parse()?,
      "--margin" => margin = value.parse()?,
      "--suite" => suite = value,
      "--cpus" => selected = Some(value.as_str()),
      _ => return Err(USAGE.into()),
    }
  }
  if !(6..=1000).contains(&pairs) || !pairs.is_multiple_of(2) || !(0.0..100.0).contains(&margin) {
    return Err("Use an even pair count from 6 to 1000 and a margin in [0, 100)".into());
  }
  let workloads: &[&str] = match suite {
    "wayland" => &["wayland"],
    "render" => &["render"],
    "all" => &["wayland", "render"],
    _ => return Err(USAGE.into()),
  };
  let lock = File::create(root.join("compare.lock"))?;
  lock
    .try_lock()
    .map_err(|_| "Cannot lock benchmark directory for exclusive use")?;
  let compiler = toolchain()?;
  let builds = [
    verify(&folders[0], &compiler)?,
    verify(&folders[1], &compiler)?,
  ];
  let client = build()?
    .remove("client")
    .ok_or("Missing integration client")?;
  let cpus = select(selected)?;
  let started = SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis();
  let dir = root.join(format!("run-{started}"));
  create(&dir)?;
  println!("Saving logs in {}", dir.display());
  let session = Session {
    initial: profile(&cpus)?,
    cpus,
    client,
    report: dir,
  };
  let meta = json!({"builds": builds, "client": hash(&session.client)?, "cpus": session.cpus,
    "profile": session.initial, "suite": suite, "pairs": pairs, "batches": BATCHES, "ui_updates": 1024,
    "margin_percent": margin, "started_unix_ms": started});
  fs::write(
    session.report.join("run.json"),
    serde_json::to_vec_pretty(&meta)?,
  )?;
  let mut samples = BTreeMap::<String, Vec<(f64, f64)>>::new();
  for pair in 0..=pairs {
    let order = if pair % 2 == 1 { [0, 1] } else { [1, 0] };
    for &kind in workloads {
      let mut sides = [metrics::Metrics::new(), metrics::Metrics::new()];
      for side in order {
        let log = session.report.join(format!("{pair:03}-{kind}-{side}.log"));
        sides[side] = session.measure(&folders[side], &log, kind == "render")?;
      }
      if pair > 0 {
        for (key, value) in &sides[0] {
          samples
            .entry(key.clone())
            .or_default()
            .push((*value, sides[1][key]));
        }
      }
    }
    if pair == 0 {
      println!("Warmup complete");
    } else {
      println!("Finished pair {pair}/{pairs}");
    }
  }
  let mut raw = File::create(session.report.join("samples.csv"))?;
  let mut summary = File::create(session.report.join("summary.csv"))?;
  writeln!(raw, "metric,pair,before,after")?;
  writeln!(
    summary,
    "metric,before,after,paired_percent,low95,high95,result"
  )?;
  let mut status = ExitCode::SUCCESS;
  for (key, values) in samples {
    for (i, (a, b)) in values.iter().enumerate() {
      writeln!(raw, "{key},{},{a},{b}", i + 1)?;
    }
    let metrics::Summary {
      before,
      after,
      delta,
      low,
      high,
      verdict,
    } = metrics::summarize(&key, &values, margin);
    writeln!(
      summary,
      "{key},{before:.6},{after:.6},{delta:.3},{low:.3},{high:.3},{verdict}"
    )?;
    println!(
      "{key:30} {before:10.4} -> {after:10.4} {delta:+6.2}% [{low:+.2}, {high:+.2}] {verdict}"
    );
    if verdict == "slower" {
      status = ExitCode::FAILURE;
    }
    if verdict == "uncertain" && status == ExitCode::SUCCESS {
      status = ExitCode::from(2);
    }
  }
  Ok(status)
}
