//! Observe Linux server CPU only during Criterion collection.
use super::{Result, output};
use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

pub(super) fn ticks(stat: &str) -> Result<u64> {
  let (_, fields) = stat.rsplit_once(')').ok_or("Malformed /proc stat")?;
  let mut fields = fields.split_whitespace().skip(11);
  let user: u64 = fields.next().ok_or("Missing user CPU")?.parse()?;
  let kernel: u64 = fields.next().ok_or("Missing system CPU")?.parse()?;
  Ok(user + kernel)
}

fn counters(pid: u32) -> Result<(Instant, u64, u64)> {
  let process = PathBuf::from(format!("/proc/{pid}"));
  let cpu = ticks(&fs::read_to_string(process.join("stat"))?)?;
  let sched = fs::read_to_string(process.join("schedstat"))?;
  let ns = sched
    .split_whitespace()
    .next()
    .ok_or("Missing task CPU")?
    .parse()?;
  Ok((Instant::now(), cpu, ns))
}

fn collect(reader: impl BufRead, home: &Path) -> Result<()> {
  let mut pid = None;
  let mut starts = BTreeMap::new();
  let mut samples = BTreeMap::new();
  for line in reader.lines() {
    let line = line?;
    eprintln!("{line}");
    if line.contains("mode=criterion")
      && let Some((_, id)) = line.split_once("compositor_pid=")
    {
      pid = Some(
        id.split_whitespace()
          .next()
          .ok_or("Missing compositor PID")?
          .parse()?,
      );
    }
    let Some((case, phase)) = line
      .strip_prefix("Benchmarking wayland/")
      .and_then(|s| s.split_once(": "))
    else {
      continue;
    };
    if !case.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
      return Err("Unexpected Criterion case name".into());
    }
    let server = pid.ok_or("Missing compositor PID")?;
    if phase.starts_with("Collecting") {
      starts.insert(case.to_string(), counters(server)?);
    } else if phase.starts_with("Analyzing") {
      let (now, cpu, ns) = counters(server)?;
      let (start, base_cpu, base_ns) = starts.remove(case).ok_or("Missing collection start")?;
      samples.insert(
        case.to_string(),
        (
          (now - start).as_secs_f64() * 1000.0,
          cpu - base_cpu,
          ns - base_ns,
        ),
      );
    }
  }
  if !starts.is_empty() || samples.is_empty() {
    return Err("Incomplete Criterion run".into());
  }
  let hz: f64 = output(Command::new("getconf").arg("CLK_TCK"))?.parse()?;
  println!("case,iterations,collection_ms,process_cpu_us_per_op,main_thread_cpu_us_per_op");
  for (case, (ms, cpu, ns)) in samples {
    let path = home.join("wayland").join(&case).join("new/sample.json");
    #[derive(serde::Deserialize)]
    struct Sample {
      iters: Vec<f64>,
    }
    let sample: Sample = serde_json::from_slice(&fs::read(path)?)?;
    let count = sample.iters.iter().sum::<f64>();
    if count <= 0.0 {
      return Err("No Criterion iterations".into());
    }
    println!(
      "{case},{count:.0},{ms:.6},{:.6},{:.6}",
      cpu as f64 * 1e6 / hz / count,
      ns as f64 / 1e3 / count
    );
  }
  Ok(())
}

pub fn observe(client: &Path) -> Result<()> {
  let home = PathBuf::from(env::var("CRITERION_HOME")?);
  let (reader, writer) = std::io::pipe()?;
  let mut child = Command::new(client)
    .args(["compare_wayland_compositors", "--ignored", "--nocapture"])
    .stdout(writer.try_clone()?)
    .stderr(writer)
    .spawn()?;
  let result = collect(BufReader::new(reader), &home);
  if result.is_err() {
    let _ = child.kill();
  }
  let status = child.wait()?;
  result?;
  if !status.success() {
    return Err("Criterion workload failed".into());
  }
  Ok(())
}

#[cfg(test)]
mod tests {
  #[test]
  fn stat_name_can_contain_spaces_and_parentheses() {
    let stat = "12 (name with ) spaces) R 1 2 3 4 5 6 7 8 9 10 101 42 17";
    assert_eq!(super::ticks(stat).unwrap(), 143);
  }
}
