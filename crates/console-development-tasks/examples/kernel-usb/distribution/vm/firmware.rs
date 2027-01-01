//! Save firmware setup once, before the kernel can mount a session. The
//! capture machine receives only the EFI executable on a synthetic disk.
use super::*;
use console_device_external_programs::command_for;
use console_operating_system_processes::pipe::TimedReader;
use std::os::fd::OwnedFd;

const BARRIER: &str = "ConsoleOS waiting for session disk";

fn waiting(
  log: &mut io::BufReader<File>,
  guest: &mut BoundToParent,
  deadline: Instant,
) -> Result<()> {
  expect(log, guest, BARRIER, deadline)
}

fn processor() -> Result<Vec<String>> {
  let info = LocalFiles::run(filesystem::read_text("/proc/cpuinfo"))?;
  Ok(
    info
      .lines()
      .take_while(|line| !line.is_empty())
      .flat_map(|line| {
        ["model name", "flags", "microcode"]
          .iter()
          .any(|key| line.starts_with(key))
          .then_some(line)
      })
      .map(String::from)
      .collect(),
  )
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Adapter {
  None,
  Ethernet,
}

fn adapter() -> Result<Adapter> {
  let display = native_display()?;
  Ok(match display {
    Some(_native_backend) => Adapter::None,
    None => Adapter::Ethernet,
  })
}

fn directory(network: Adapter, accel: &str) -> Result<PathBuf> {
  let boot = Path::new(OUT).join("boot");
  let location = match network {
    Adapter::None => boot.join("local"),
    Adapter::Ethernet => boot.join("lan"),
  };

  match accel {
    "kvm" => Ok(location.join("kvm")),
    "tcg" => Ok(location.join("tcg")),
    _ => Err(Failure::from("unknown firmware accelerator")),
  }
}

pub(super) fn prepare(work: &Path, data: &[u8], accel: &str, network: Adapter) -> Result<()> {
  let kernel = image::kernel_bytes(data)?;
  let mut cmd = installed(Path::new(DISK), Serial::Log, accel)?;
  cmd.current_dir(work);

  match network {
    Adapter::Ethernet => {
      let Ok(()) = workspace::attach_adapter(&mut cmd);
      let _surface = window::surface(&mut cmd)?;
    }
    Adapter::None => {}
  }

  let cache = directory(network, accel)?;
  LocalFiles::run(filesystem::create_private_folders(&cache))?;
  let _lock = lock(&cache.join("boot.lock"))?;
  let state = cache.join("firmware.vm");
  let manifest = cache.join("firmware.json");
  let Ok(kernel_id) = digest(kernel);
  let machine = identity(&cmd)?;
  let host = processor()?;
  let key = json!({"machine":machine, "processor":host,
                   "kernel":kernel_id, "barrier":BARRIER});
  let valid = match SavedMachine::read(&manifest, Machine::Installed) {
    Ok(saved) => match saved.matches(&key, &state) {
      Ok(answer) => answer,
      Err(_unreadable_state) => Equality::Unequal,
    },
    Err(_missing_or_stale) => Equality::Unequal,
  };

  match valid {
    Equality::Equal => {}
    Equality::Unequal => {
      kernel
        .array_windows::<{ BARRIER.len() }>()
        .any(|bytes| bytes == BARRIER.as_bytes())
        .then_some(())
        .ok_or("this kernel predates prepared sessions")?;
      let mut blank = image::firmware_disk(kernel)?;
      temporary(&cache, |stage| {
        let staged = stage.join("firmware.vm");
        save_machine(work, cmd, &mut blank, &staged, waiting)?;
        let hash = checksum(&staged)?;
        let info = json!({"key":key, "sha256":hash});
        let encoded = serde_json::to_vec(&info)?;
        LocalFiles::run(whole(&stage.join("firmware.json"), &encoded))?;
        LocalFiles::run(filesystem::rename(staged, &state))?;
        LocalFiles::run(filesystem::rename(stage.join("firmware.json"), &manifest))?;
        Ok(())
      })?;
    }
  }

  pin(&state, &work.join("firmware.vm"))
}

#[doc = "Pin the verified inode for this launch before releasing the cache lock. Scratch storage may be on another filesystem."]
fn pin(state: &Path, pinned: &Path) -> Result<()> {
  match LocalFiles::run(filesystem::hard_link(state, pinned)) {
    Ok(()) => Ok(()),
    Err(error) => match Equality::from(error.kind() == io::ErrorKind::CrossesDevices) {
      Equality::Equal => {
        LocalFiles::run(filesystem::copy(state, pinned))?;
        Ok(())
      }
      Equality::Unequal => Err(Failure::from(error)),
    },
  }
}

pub(in super::super) fn prebuild(path: &Path) -> Result<()> {
  ensure_image(path)?;

  let accel = configured_accelerator()?;
  let network = adapter()?;
  let Ok(display) = LocalPlaces::run(console_device_locations::wayland_display());

  match (network, display) {
    (Adapter::Ethernet, Some(_socket)) => {
      window::viewer(window::Viewer::Installed)?;
    }
    (Adapter::None, _) | (Adapter::Ethernet, None) => {}
  }

  let image = disk::template(path)?;
  scratch(|work| prepare(work, &image, accel, network))?;
  let connected = network == Adapter::Ethernet;
  println!("Firmware ready for QEMU {accel} with isolated Ethernet {connected}");
  Ok(())
}

#[doc = "Measure from before exec through the first guest response, excluding creation of the disposable installation."]
fn timed_launch(dir: &Path) -> Result<()> {
  let executable = std::env::current_exe()?;
  let Ok(mut command) = command_for(executable);
  command
    .args(["--distribution", "startup", "--sample"])
    .arg(dir)
    .stdout(Stdio::piped());
  let Ok(start) = SystemMonotonicClock::observe();
  let mut child = console_operating_system::Effect::run(crate::alongside(), &mut command)?;
  let response = read_response(&mut child, start)?;
  let status = crate::wait_for_exit(&mut child)?;
  status
    .success()
    .then_some(())
    .ok_or("prepared launch failed")?;
  let elapsed = response.ok_or("launcher never reported a response")?;
  println!("Launcher to first response {:.3}s", elapsed.as_secs_f64());
  Ok(())
}

fn read_response(child: &mut BoundToParent, start: Instant) -> Result<Option<Duration>> {
  let Ok(output) = child.take_stdout();
  let pipe = output.ok_or("no launcher output")?;
  let reader = TimedReader::new(
    OwnedFd::from(pipe),
    console_operating_system_processes::commands::COMMAND_TIMEOUT,
  )?;
  collect_response(&mut io::BufReader::new(reader), start)
}

fn collect_response(output: &mut impl BufRead, start: Instant) -> Result<Option<Duration>> {
  let Ok(lines) = console_core_bounded_reads::text_lines(output, 65_536);
  let mut response = None;

  for line in lines {
    let message = line?;

    match Equality::from(message.starts_with("Prepared session first response ")) {
      Equality::Equal => {
        let Ok(elapsed) = SystemMonotonicClock::elapsed_since(start);
        response = Some(elapsed);
      }
      Equality::Unequal => println!("{message}"),
    }
  }

  Ok(response)
}

pub(in super::super) fn benchmark(path: &Path, count: u32) -> Result<()> {
  prebuild(path)?;
  scratch(|dir| {
    benchmark_draft(dir, path, count)?;
    benchmark_sign_in(dir, path)?;
    println!("Reopened the draft and verified a second disk still requires sign-in.");
    Ok(())
  })
}

fn benchmark_draft(dir: &Path, path: &Path, count: u32) -> Result<()> {
  const DRAFT_OFFSET: u32 = 11 * 512;
  let mut data = disk::template(path)?;
  disk::register(dir, &data)?;
  disk::seed_volumes(&mut data)?;
  let draft = checks::draft(1, b"boot-check")?;
  disk::put(&mut data, DRAFT_OFFSET, &draft)?;
  let session = dir.join(disk::SESSION);
  disk::publish(&session, &data, &|_| {})?;
  repeat_launch(dir, data, count)
}

fn repeat_launch(dir: &Path, mut expected: Vec<u8>, count: u32) -> Result<()> {
  let session = dir.join(disk::SESSION);

  for run in 0..count {
    timed_launch(dir)?;
    let actual = LocalFiles::run(filesystem::read(&session))?;
    let unchanged = match run {
      0 => disk::matches_transition(&expected, &actual, disk::Transition::FirstBoot)?,
      _ => Equality::from(actual == expected),
    };
    (unchanged == Equality::Equal)
      .then_some(())
      .ok_or("prepared launch changed the session")?;
    expected = actual;
  }

  Ok(())
}

fn benchmark_sign_in(dir: &Path, path: &Path) -> Result<()> {
  let private = dir.join("accounts");
  LocalFiles::run(filesystem::create_private_directory(&private))?;
  disk::accounts(&private, path, None, &|_| {})?;
  let installed = private.join(disk::SESSION);
  let before = disk::read(&installed)?;
  timed_launch(&private)?;
  let after = LocalFiles::run(filesystem::read(installed))?;
  let boot = disk::matches_transition(&before, &after, disk::Transition::FirstBoot)?;
  (boot == Equality::Equal)
    .then_some(())
    .ok_or_else(|| Failure::from("rejected sign-in changed the session"))
}

pub(in super::super) fn sample(dir: &Path) -> Result<()> {
  let Ok(start) = SystemMonotonicClock::observe();
  let guard = transactions::open_user_lock_file(&dir.join("session.lock"))?;
  guard.try_lock().map_err(|_| "session is already in use")?;
  let session = dir.join(disk::SESSION);
  let data = disk::read(&session)?;
  let access = disk::access(&data)?;
  let accel = configured_accelerator()?;
  let network = adapter()?;
  let steps = match access {
    disk::Access::Accounts => vec![(String::from("ret"), String::from("Key refused"))],
    disk::Access::Anonymous => vec![
      (String::from("c"), String::from("Number format: decimal")),
      (String::from("esc"), String::from("Console launcher")),
      (String::from("f1"), String::from("Editor length 0")),
      (String::from("f3"), String::from("Opened revision 1")),
      (String::from("esc"), String::from("Console launcher")),
    ],
  };
  scratch(|work| {
    prepare(work, &data, accel, network)?;
    let source = LocalFiles::run(filesystem::canonicalize(&session))?;
    let mut cmd = installed(&source, Serial::Log, accel)?;
    cmd
      .current_dir(work)
      .args(["-incoming", "file:firmware.vm"]);

    match network {
      Adapter::Ethernet => {
        workspace::network(work, &mut cmd)?;
        let _surface = window::surface(&mut cmd)?;
      }
      Adapter::None => {}
    }

    LocalFiles::run(publish(&work.join(SERIAL), &[]))?;
    let Ok(elapsed) = SystemMonotonicClock::elapsed_since(start);
    println!("Starting QEMU at {:.3}s", elapsed.as_secs_f64());
    let result = exercise(work, cmd, Boot::Firmware { start, access }, &steps);

    match &result {
      Err(_exercise_failed) => {
        let Ok(()) = crate::report(&work.join(SERIAL));
      }
      Ok(_) => {}
    }

    result
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn launcher_only_times_response_lines_and_bounds_its_input() -> Result<()> {
    let Ok(start) = SystemMonotonicClock::observe();
    let mut response = b"starting\r\nPrepared session first response 1s\nfinished".as_slice();
    assert!(collect_response(&mut response, start)?.is_some());
    let mut other = b"Not Prepared session first response 1s\n".as_slice();
    assert_eq!(collect_response(&mut other, start)?, None);
    let oversize = vec![b'x'; 65_536];
    assert!(collect_response(&mut oversize.as_slice(), start).is_err());
    Ok(())
  }
}
