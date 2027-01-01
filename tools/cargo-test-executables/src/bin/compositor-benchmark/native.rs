//! Observe a running native session without controlling its input, seat or power settings.
use super::{Result, cpu, hash, output, run};
use serde_json::json;
use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::Command;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

fn check_session(command: &[u8], profile: &str) -> Result<()> {
  let mut args = command.split(|&byte| byte == 0);
  let name = args
    .next()
    .and_then(|path| path.rsplit(|&byte| byte == b'/').next());
  if name != Some(b"console-compositor-service") || !args.any(|arg| arg == b"--native-kms") {
    return Err("Select the running console-compositor-service --native-kms PID".into());
  }
  if profile != "power-saver" {
    return Err(format!("Power Saver required, observed {profile}").into());
  }
  Ok(())
}

fn counters(process: &Path) -> Result<(u64, [u64; 4])> {
  let stat = fs::read_to_string(process.join("stat"))?;
  let started = stat
    .rsplit_once(')')
    .and_then(|(_, rest)| rest.split_whitespace().nth(19))
    .ok_or("Missing process start time")?
    .parse()?;
  let scheduler = fs::read_to_string(process.join("schedstat"))?;
  let mut fields = scheduler.split_whitespace();
  let mut next =
    || -> Result<u64> { Ok(fields.next().ok_or("Missing scheduler counter")?.parse()?) };
  Ok((started, [cpu::ticks(&stat)?, next()?, next()?, next()?]))
}

pub(super) fn observe(folder: &Path, pid: u32, workload: &str, seconds: u64) -> Result<()> {
  match (workload, seconds) {
    ("idle" | "typing" | "scrolling" | "video" | "compilation", 1..=600) => {}
    _ => return Err("Choose one native workload and 1 to 600 seconds".into()),
  }
  let process = Path::new("/proc").join(pid.to_string());
  let verify = || -> Result<()> {
    let command = fs::read(process.join("cmdline"))?;
    let profile = output(Command::new("timeout").args(["2", "powerprofilesctl", "get"]))?;
    check_session(&command, &profile)
  };
  verify()?;
  let cpus = run::available()?;
  let settings = run::profile(&cpus)?;
  let binary = process.join("exe");
  let executable = hash(&binary)?;
  let hz: u64 = output(Command::new("getconf").arg("CLK_TCK"))?.parse()?;
  let timestamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis();
  eprintln!("Sampling {workload} for {seconds} seconds");
  let (identity, base) = counters(&process)?;
  let start = Instant::now();
  let mut samples = Vec::new();
  for second in 1..=seconds {
    thread::sleep(Duration::from_secs(second).saturating_sub(start.elapsed()));
    let (observed, values) = counters(&process)?;
    let elapsed = start.elapsed();
    if identity != observed || run::profile(&cpus)? != settings || run::available()? != cpus {
      return Err(
        "Compositor, CPU availability or power settings changed, discarding run".into(),
      );
    }
    let mut totals = [0; 4];
    for ((value, initial), total) in values.into_iter().zip(base).zip(&mut totals) {
      *total = value
        .checked_sub(initial)
        .ok_or("Scheduler counters went backwards")?;
    }
    let [ticks, cpu, wait, slices] = totals;
    samples.push(json!({
      "elapsed_ns": elapsed.as_nanos(), "process_cpu_ticks": ticks,
      "main_thread_cpu_ns": cpu, "runnable_wait_ns": wait, "timeslices": slices
    }));
  }
  verify()?;
  if executable != hash(&binary)? {
    return Err("Compositor executable changed, discarding run".into());
  }
  let report = json!({
    "workload": workload, "pid": pid, "started_unix_ms": timestamp,
    "executable_sha256": executable, "profile": settings, "ticks_per_second": hz,
    "cumulative": samples
  });
  fs::create_dir_all(folder)?;
  let destination = folder.join(format!("{workload}-{timestamp}.json"));
  let mut file = fs::File::create_new(&destination)?;
  file.write_all(&serde_json::to_vec_pretty(&report)?)?;
  println!("{}", destination.display());
  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn native_sampling_rejects_other_backends_and_profiles() {
    let native = b"/bin/console-compositor-service\0--native-kms\0/dev/dri/card1\0";
    assert!(check_session(native, "power-saver").is_ok());
    assert!(check_session(native, "performance").is_err());
    assert!(check_session(b"console-compositor-service\0--nested\0", "power-saver").is_err());
    assert!(check_session(b"other\0--native-kms\0", "power-saver").is_err());
  }
}
