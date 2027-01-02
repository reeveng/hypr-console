use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply, WithinLimitsSubtract};
use console_core_never::Never;
use std::ffi::OsString;
use std::fs::File;
use std::io::{self, BufRead, BufReader, Write};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use console_operating_system_atomic_writes::{LocalFiles, filesystem};
use console_device_external_programs::Program;
use console_program_lifetime::{Effect, LocalChildren, let_go};

use super::{
  ChildExited, Relative, cargo, checked, command, install, parent, prefixed, read_lines,
  require_file, status, target_dir, temporary_dir,
};

const FIRMWARE: &str = "x86_64-unknown-uefi";
const ESP: &str = "target/kernel/esp";
const EFI: &str = "EFI/BOOT/BOOTX64.EFI";
const OVMF: &str = "/usr/share/edk2/x64/OVMF.4m.fd";

pub(super) fn run(name: &str, arguments: &[String]) -> io::Result<()> {
  match (name, arguments) {
    ("kernel-image", []) => kernel_image(),
    ("kernel", [cpu, memory]) => kernel((cpu, memory), Path::new(ESP), Check::Boot),
    ("kernel-storage", []) => kernel_storage(),
    ("kernel-storage-recovery", []) => kernel_storage_recovery(),
    _ => session(name, arguments),
  }
}

fn session(name: &str, arguments: &[String]) -> io::Result<()> {
  match (name, arguments) {
    ("kernel-hibernation", []) => kernel_hibernation(),
    ("kernel-session", []) => kernel_session(check_session),
    ("kernel-session", [mode]) if mode == "test" => kernel_session(check_session),
    ("kernel-session", [mode]) if mode == "interactive" => kernel_session(interactive_session),
    ("kernel-network", []) => {
      let Ok(target) = target_dir();
      let esp = target.join("kernel/network/esp");
      stage_kernel(&esp, &target, &["--locked", "--features", "native-network"])?;
      kernel(("qemu64", "256M"), &esp, Check::Network)
    }
    _ => task_checks(name, arguments),
  }
}

fn task_checks(name: &str, arguments: &[String]) -> io::Result<()> {
  match (name, arguments) {
    ("kernel-task-scheduling", []) => kernel_task_scheduling(),
    ("kernel-ipc-benchmark", [acceleration]) => kernel_ipc_benchmark(acceleration),
    _ => input_checks(name, arguments),
  }
}

fn input_checks(name: &str, arguments: &[String]) -> io::Result<()> {
  match (name, arguments) {
    ("kernel-input", []) => kernel_usb(Path::new(ESP), &[], Lockfile::Default),
    ("kernel-input", [mode]) => kernel_usb(Path::new(ESP), &[mode], Lockfile::Default),
    ("kernel-browser", []) => kernel_usb(Path::new(ESP), &["browser"], Lockfile::Pinned),
    _ => native(name, arguments),
  }
}

fn native(name: &str, arguments: &[String]) -> io::Result<()> {
  match (name, arguments) {
    ("native-build", [generation]) => native_build(Path::new(generation)),
    ("native-boot", [generation, previous]) => native_boot((generation, previous)),
    ("native-check", [generation, expected]) => kernel_usb(
      &Path::new(generation).join("esp"),
      &[expected],
      Lockfile::Pinned,
    ),
    _ => compute(name, arguments),
  }
}

fn compute(name: &str, arguments: &[String]) -> io::Result<()> {
  match (name, arguments) {
    ("compute-worker", []) => compute_worker(),
    ("compute-benchmark", [profile]) => compute_benchmark(profile),
    ("video-presentation-benchmark", [clip]) => video_benchmark(clip),
    _invalid => Err(io::Error::other(format!("invalid arguments for {name}"))),
  }
}

fn kernel_image() -> io::Result<()> {
  let Ok(target_root) = target_dir();
  stage_kernel(Path::new(ESP), &target_root, &[])
}

fn stage_kernel(esp: &Path, target: &Path, features: &[&str]) -> io::Result<()> {
  let Ok(mut build_command) = cargo(&[
    "build",
    "--quiet",
    "--release",
    "-p",
    "console-operating-system-unified-extensible-firmware-interface",
    "--target",
    FIRMWARE,
    "--target-dir",
  ]);
  checked(build_command.arg(target).args(features))?;
  install(
    &target.join(FIRMWARE).join("release/console-kernel.efi"),
    &esp.join(EFI),
  )
}

fn kernel_storage() -> io::Result<()> {
  let directory = Path::new("target/kernel/storage");
  let esp = directory.join("esp");
  let Ok(target_root) = target_dir();
  let target = target_root.join("kernel-storage");
  stage_kernel(
    &esp,
    &target,
    &["--locked", "--features", "virtio-block-smoke"],
  )?;
  let fixture = directory.join("read-only.raw");
  let disk = LocalFiles::run(filesystem::open_staged_copy(&fixture))?;
  initialize(&disk, &[0x5a_u8; 512])?;
  filesystem::write_all_at(512, &[0xa5_u8; 512]).run(&mut &disk)?;
  drop(disk);
  kernel(("qemu64", "256M"), &esp, Check::Storage(&fixture))
}

fn initialize(mut disk: &File, header: &[u8]) -> io::Result<()> {
  filesystem::write_all_at(0, header).run(&mut disk)?;
  filesystem::set_file_length(1_048_576).run(&mut disk)
}

fn fixture_boot(
  esp: &Path,
  fixture: &Path,
  check: fn(&Path, &Path, File) -> io::Result<()>,
) -> io::Result<()> {
  let disk = LocalFiles::run(filesystem::open(
    fixture,
    File::options().create_new(true).read(true).write(true),
  ))?;
  let result = check(esp, fixture, disk);
  let removed = LocalFiles::run(filesystem::remove_file(fixture));
  result.and(removed)
}

fn kernel_storage_recovery() -> io::Result<()> {
  let directory = Path::new("target/kernel/storage-recovery");
  let esp = directory.join("esp");
  let Ok(target_root) = target_dir();
  stage_kernel(
    &esp,
    &target_root.join("kernel-storage-recovery"),
    &["--locked", "--features", "virtio-block-recovery"],
  )?;
  let filename = format!("console-storage-recovery-{}.raw", std::process::id());
  let name = Relative::new(Path::new(&filename))?;
  let temporary = temporary_dir()?;
  fixture_boot(&esp, &temporary.join(name), check_storage_recovery)
}

fn check_storage_recovery(esp: &Path, fixture: &Path, disk: File) -> io::Result<()> {
  initialize(&disk, b"CONS-VM2")?;
  filesystem::write_all_at(4608, &[0x55; 512]).run(&mut &disk)?;
  kernel(
    ("qemu64", "256M"),
    esp,
    Check::StorageRecovery(fixture, Recovery::Publish),
  )?;
  kernel(
    ("qemu64", "256M"),
    esp,
    Check::StorageRecovery(fixture, Recovery::Reopen),
  )?;
  reject_corrupt_document(esp, fixture, disk)
}

fn reject_corrupt_document(esp: &Path, fixture: &Path, disk: File) -> io::Result<()> {
  let payload = 8_u64.within_limits_multiply(512).within_limits_add(16);
  filesystem::write_all_at(payload, &[0xff]).run(&mut &disk)?;
  drop(disk);
  kernel(
    ("qemu64", "256M"),
    esp,
    Check::StorageRecovery(fixture, Recovery::RejectCorruption),
  )
}

fn kernel_hibernation() -> io::Result<()> {
  let Ok(target) = target_dir();
  let esp = target.join("kernel/hibernation/esp");
  stage_kernel(
    &esp,
    &target,
    &["--locked", "--features", "native-hibernation"],
  )?;
  let filename = format!("console-hibernation-{}.raw", std::process::id());
  let name = Relative::new(Path::new(&filename))?;
  let temporary = temporary_dir()?;
  fixture_boot(&esp, &temporary.join(name), check_hibernation)
}

fn check_hibernation(esp: &Path, fixture: &Path, disk: File) -> io::Result<()> {
  initialize(&disk, b"CONS-HB1")?;
  let boot = |stage| {
    kernel(
      ("qemu64", "256M"),
      esp,
      Check::StorageRecovery(fixture, stage),
    )
  };
  boot(Recovery::Hibernate)?;

  let stack_end = 19_u64.within_limits_multiply(512).within_limits_subtract(1);
  with_corruption(&disk, stack_end, || boot(Recovery::RejectImage))?;
  boot(Recovery::Resume)?;
  verify_consumed(&disk)
}

fn verify_consumed(mut disk: &File) -> io::Result<()> {
  let mut header = [0; 512];
  filesystem::read_exact_at(4096, &mut header).run(&mut disk)?;
  (header == [0; 512])
    .then_some(())
    .ok_or_else(|| io::Error::other("a resumed image could be replayed"))
}

fn with_corruption(
  mut disk: &File,
  offset: u64,
  boot: impl FnOnce() -> io::Result<()>,
) -> io::Result<()> {
  let mut byte = [0];
  filesystem::read_exact_at(offset, &mut byte).run(&mut disk)?;
  filesystem::write_all_at(offset, &byte.map(|value| value ^ 1)).run(&mut disk)?;
  let result = boot();
  let restored = filesystem::write_all_at(offset, &byte).run(&mut disk);
  result.and(restored)
}

fn kernel_session(check: fn(&Path, &Path, File) -> io::Result<()>) -> io::Result<()> {
  let Ok(target) = target_dir();
  let esp = target.join("kernel/session/esp");
  stage_kernel(&esp, &target, &["--locked", "--features", "native-session"])?;
  let filename = format!("console-session-{}.raw", std::process::id());
  let name = Relative::new(Path::new(&filename))?;
  let temporary = temporary_dir()?;
  fixture_boot(&esp, &temporary.join(name), check)
}

fn interactive_session(esp: &Path, fixture: &Path, disk: File) -> io::Result<()> {
  initialize(&disk, b"CONS-IN1")?;

  for _ in 0..2 {
    kernel(
      ("qemu64", "256M"),
      esp,
      Check::StorageRecovery(fixture, Recovery::Interactive),
    )?;
  }

  Ok(())
}

fn check_session(esp: &Path, fixture: &Path, disk: File) -> io::Result<()> {
  initialize(&disk, b"CONS-IN1")?;
  let boot = |stage| {
    kernel(
      ("qemu64", "256M"),
      esp,
      Check::StorageRecovery(fixture, stage),
    )
  };
  boot(Recovery::WriteDenied)?;
  // First boot installs a vacant selector even when the owner denies the save.
  verify_document(&disk, [[0; 512], [0x55; 512]])?;
  boot(Recovery::SessionPublished)?;
  let published = document_sectors(&disk)?;
  let [body, _selector] = published;
  (body.get(16..24) == Some(b"draft-01".as_slice()))
    .then_some(()).ok_or_else(|| io::Error::other("unexpected saved document bytes"))?;
  boot(Recovery::ReadRevoked)?;
  verify_document(&disk, published)?;
  boot(Recovery::ReadDenied)?;
  verify_document(&disk, published)?;
  boot(Recovery::ReadOnlyFolder)?;
  verify_document(&disk, published)?;
  boot(Recovery::SessionReopened)?;
  verify_document(&disk, published)?;
  check_corrupt_session(&disk, boot)
}

fn document_sectors(mut disk: &File) -> io::Result<[[u8; 512]; 2]> {
  let mut sectors = [[0; 512]; 2];
  filesystem::read_exact_at(4096, sectors.as_flattened_mut()).run(&mut disk)?;
  Ok(sectors)
}

fn verify_document(disk: &File, expected: [[u8; 512]; 2]) -> io::Result<()> {
  let actual = document_sectors(disk)?;
  (actual == expected)
    .then_some(())
    .ok_or_else(|| io::Error::other("a denied request changed the document or its receipt"))
}

fn check_corrupt_session(
  image: &File,
  boot: impl Fn(Recovery) -> io::Result<()>,
) -> io::Result<()> {
  for (offset, stage) in [
    (8192, Recovery::RejectProgram),
    (4112, Recovery::RejectRecord),
    (4616, Recovery::RejectRecord),
  ] {
    with_corruption(image, offset, || boot(stage))?;
  }

  Ok(())
}

fn kernel_task_scheduling() -> io::Result<()> {
  let esp = Path::new("target/kernel/task-scheduling/esp");
  let Ok(target_root) = target_dir();
  let target = target_root.join("kernel-task-scheduling");
  stage_kernel(
    esp,
    &target,
    &["--locked", "--features", "native-task-scheduling"],
  )?;

  kernel(("qemu64", "256M"), esp, Check::TaskScheduling)
}

fn kernel_ipc_benchmark(acceleration: &str) -> io::Result<()> {
  let (cpu, accelerator) = match acceleration {
    "kvm" => ("host", "kvm"),
    "tcg" => ("Nehalem,+fsgsbase,+pdpe1gb", "tcg,thread=single"),
    _ => {
      return Err(io::Error::other(
        "expected kvm or tcg for the IPC benchmark",
      ));
    }
  };
  let esp = Path::new("target/kernel/ipc-benchmark/esp");
  let Ok(target_root) = target_dir();
  let target = target_root.join("kernel-ipc-benchmark");
  stage_kernel(
    esp,
    &target,
    &["--locked", "--features", "native-ipc-benchmark"],
  )?;

  kernel((cpu, "1024M"), esp, Check::IpcBenchmark { accelerator })
}

fn qemu_arguments<'a>((cpu, memory): (&'a str, &'a str)) -> Result<[&'a str; 8], Never> {
  Ok(["-machine", "q35", "-cpu", cpu, "-m", memory, "-bios", OVMF])
}

#[derive(Clone, Copy)]
enum Check<'a> {
  Boot,
  Storage(&'a Path),
  StorageRecovery(&'a Path, Recovery),
  TaskScheduling,
  Network,
  IpcBenchmark { accelerator: &'a str },
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Recovery {
  Publish,
  Reopen,
  RejectCorruption,
  SessionPublished,
  SessionReopened,
  ReadOnlyFolder,
  ReadRevoked,
  ReadDenied,
  WriteDenied,
  Interactive,
  RejectProgram,
  RejectRecord,
  Hibernate,
  RejectImage,
  Resume,
}

fn kernel((cpu, memory): (&str, &str), esp: &Path, check: Check<'_>) -> io::Result<()> {
  let Ok(qemu) = Program::QemuX86_64.name();
  let boot_drive = format!(
    "if=none,id=preview,format=raw,file=fat:{},readonly=on",
    esp.display()
  );
  let deadline = match check {
    Check::IpcBenchmark { .. } => "180",
    Check::Boot
    | Check::Network
    | Check::Storage(_)
    | Check::StorageRecovery(..)
    | Check::TaskScheduling => "60",
  };
  let Ok(mut guest) = command(Program::Timeout);

  match check {
    Check::StorageRecovery(_, Recovery::Interactive) => {
      guest.arg("--foreground");
    }
    _automated => {}
  }

  let Ok(options) = qemu_arguments((cpu, memory));
  guest
    .args([deadline, qemu])
    .args(options)
    .args(["-drive", &boot_drive])
    .args([
      "-device",
      "qemu-xhci",
      "-device",
      "usb-storage,drive=preview,removable=on,bootindex=1",
      "-display",
      "none",
      "-serial",
      "stdio",
      "-device",
      "isa-debug-exit,iobase=0xf4,iosize=0x04",
      "-no-reboot",
    ]);

  let Ok(()) = devices(&mut guest, check);
  let (status, transcript) = run_guest(guest, check)?;
  transcript.verify(status, check)
}

fn devices(guest: &mut Command, check: Check<'_>) -> Result<(), Never> {
  match check {
    Check::Network => {
      guest.args([
      "-netdev", "user,id=lan,restrict=on,ipv6=off",
      "-device", "virtio-net-pci,netdev=lan,disable-modern=on,disable-legacy=off,mac=52:54:00:12:34:56,romfile=",
    ]);
    }
    Check::Boot
    | Check::TaskScheduling
    | Check::Storage(_)
    | Check::StorageRecovery(..)
    | Check::IpcBenchmark { .. } => {
      guest.args(["-nic", "none"]);
    }
  }

  attach_devices(guest, check)
}

fn attach_devices(guest: &mut Command, check: Check<'_>) -> Result<(), Never> {
  match check {
    Check::Storage(fixture) => storage_device(guest, fixture, "readonly=on,iops_rd=16"),
    Check::StorageRecovery(fixture, _) => storage_device(guest, fixture, "cache=writeback"),
    Check::IpcBenchmark { accelerator } => {
      guest.args(["-accel", accelerator, "-smp", "1"]);
      Ok(())
    }
    Check::Boot | Check::Network | Check::TaskScheduling => Ok(()),
  }
}

fn storage_device(guest: &mut Command, fixture: &Path, media: &str) -> Result<(), Never> {
  let drive = format!(
    "if=none,id=blk,format=raw,file={},{media}",
    fixture.display()
  );
  guest.args([
      "-drive",
      &drive,
      "-device",
      "virtio-blk-pci,drive=blk,disable-modern=on,disable-legacy=off,queue-size=8,num-queues=1,request-merging=off",
    ]);
  Ok(())
}

const QUEUED: &[u8] = b"console-kernel: editor requests queued read [c continue, x revoke]";
const READ: &[u8] = b"console-kernel: editor requests Documents/report.txt read [r once, R until exit, D read Documents until exit, n deny]";
const WRITE: &[u8] = b"console-kernel: editor requests Documents/report.txt write [w once, W until exit, E write Documents until exit, n deny]";

type Answers = &'static [(&'static [u8], u8)];

fn answers(check: Check<'_>) -> Result<Answers, Never> {
  Ok(match check {
    Check::StorageRecovery(_, Recovery::WriteDenied) => &[(WRITE, b'n')],
    Check::StorageRecovery(_, Recovery::ReadRevoked) => &[(READ, b'r'), (QUEUED, b'x')],
    Check::StorageRecovery(_, Recovery::ReadDenied) => &[(READ, b'n')],
    Check::StorageRecovery(_, Recovery::ReadOnlyFolder) => {
      &[(READ, b'D'), (QUEUED, b'c'), (WRITE, b'?'), (WRITE, b'n')]
    }
    Check::StorageRecovery(_, Recovery::SessionPublished) => &[(WRITE, b'w'), (WRITE, b'w'), (WRITE, b'w'), (WRITE, b'w')],
    Check::StorageRecovery(_, Recovery::SessionReopened) => &[(READ, b'r'), (QUEUED, b'c'), (WRITE, b'E')],
    _other => &[],
  })
}

fn run_guest(mut guest: Command, check: Check<'_>) -> io::Result<(Option<i32>, Milestones)> {
  let Ok(script) = answers(check);

  match script {
    [] => {}
    [_, ..] => {
      guest.stdin(Stdio::piped());
    }
  }

  guest.stdout(Stdio::piped());
  let mut running = let_go().run(&mut guest)?;
  let Ok(serial) = running.take_stdout();
  let pipe = serial.ok_or_else(|| io::Error::other("QEMU has no serial pipe"))?;
  let Ok(input) = running.take_stdin();
  let milestones = match input {
    Some(input) => scripted_serial(BufReader::new(pipe), input, script),
    None => read_serial(BufReader::new(pipe)),
  };
  let exit = LocalChildren::run(running.wait())?;
  let transcript = milestones?;

  Ok((exit.code(), transcript))
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Mark {
  Finished,
  Displayed,
  ReadStorage,
  OpenedDocument,
  ReviewedFolderRead,
  Revoked,
  Scheduled,
  Benchmark,
  Network,
  Recovery(Recovery),
}

const MESSAGES: &[(&[u8], Mark)] = &[
  (
    b"console-kernel: request 1 opened the document through the storage grant",
    Mark::OpenedDocument,
  ),
  (b"console-kernel: request 1 queued read revoked once", Mark::Revoked),
  (
    b"console-kernel: editor history Document read authorized (folder, until exit)",
    Mark::ReviewedFolderRead,
  ),
  (b"console-kernel: editor Read denied, channel settled", Mark::Recovery(Recovery::ReadDenied)),
  (b"console-kernel: editor Write denied, channel settled", Mark::Recovery(Recovery::WriteDenied)),
  (
    b"console-kernel: supervised VirtIO network closed",
    Mark::Network,
  ),
  (
    b"console-kernel: every step held",
    Mark::Finished,
  ),
  (
    b"console-kernel: the shared test frame is on the panel",
    Mark::Displayed,
  ),
  (
    b"console-kernel: both VirtIO block reads matched",
    Mark::ReadStorage,
  ),
  (
    b"console-kernel: native session closed",
    Mark::Finished,
  ),
  (
    b"console-kernel: supervised storage flushed revision 1 and refunded eight credits",
    Mark::Recovery(Recovery::SessionPublished),
  ),
  (
    b"console-kernel: supervised storage reopened revision 1 and refunded eight credits",
    Mark::Recovery(Recovery::SessionReopened),
  ),
  (
    b"console-kernel: native session failed: unapproved service image",
    Mark::Recovery(Recovery::RejectProgram),
  ),
  (
    b"console-kernel: native session failed: the durable document record is corrupt or conflicts with the retry",
    Mark::Recovery(Recovery::RejectRecord),
  ),
  (
    b"console-kernel: ring 3 task hibernated",
    Mark::Recovery(Recovery::Hibernate),
  ),
  (
    b"console-kernel: ring 3 task resumed and returned 42",
    Mark::Recovery(Recovery::Resume),
  ),
  (
    b"console-kernel: hibernation failed: invalid hibernation image (Contents)",
    Mark::Recovery(Recovery::RejectImage),
  ),
  (
    b"console-kernel: document 9001 and receipt revision 1 flushed",
    Mark::Recovery(Recovery::Publish),
  ),
  (
    b"console-kernel: reboot recovered document 9001 and receipt revision 1",
    Mark::Recovery(Recovery::Reopen),
  ),
  (
    b"console-kernel: durable document check failed: the durable document record is corrupt or conflicts with the retry",
    Mark::Recovery(Recovery::RejectCorruption),
  ),
  (
    b"console-kernel: native task scheduling and interprocess communication settled eight requests, refunded eight credits and published one document",
    Mark::Scheduled,
  ),
  (
    b"console-kernel: IPC benchmark completed all trials",
    Mark::Benchmark,
  ),
];

#[derive(Default)]
struct Milestones {
  seen: std::collections::BTreeSet<Mark>,
  recovery: Option<Recovery>,
}

impl Milestones {
  fn verify(&self, status: Option<i32>, check: Check<'_>) -> io::Result<()> {
    match check {
      Check::StorageRecovery(_, stage) => self.verify_recovery(status, stage),
      Check::Network => self.require(status, &[Mark::Network]),
      Check::Boot | Check::Storage(_) | Check::TaskScheduling | Check::IpcBenchmark { .. } => {
        self.require(status, &[Mark::Finished, Mark::Displayed])?;
        self.verify_boot(status, check)
      }
    }
  }

  fn verify_boot(&self, status: Option<i32>, check: Check<'_>) -> io::Result<()> {
    match check {
      Check::Boot => Ok(()),
      Check::Storage(_) => self.require(status, &[Mark::ReadStorage]),
      Check::TaskScheduling => self.require(status, &[Mark::Scheduled]),
      Check::IpcBenchmark { .. } => self.require(status, &[Mark::Scheduled, Mark::Benchmark]),
      Check::Network | Check::StorageRecovery(..) => {
        Err(io::Error::other("expected boot transcript"))
      }
    }
  }

  fn require(&self, status: Option<i32>, needed: &[Mark]) -> io::Result<()> {
    let complete = needed.iter().all(|mark| self.seen.contains(mark));
    (status == Some(1) && complete)
      .then_some(())
      .ok_or_else(|| {
        io::Error::other(format!(
          "kernel: QEMU exited {status:?}, and a complete transcript is required"
        ))
      })
  }

  fn verify_recovery(&self, status: Option<i32>, wanted: Recovery) -> io::Result<()> {
    let expected = match wanted {
      Recovery::ReadRevoked => {
        self.require(status, &[Mark::Revoked])?;
        return self.verify_recovery(status, Recovery::ReadDenied);
      }
      Recovery::ReadOnlyFolder => {
        self.require(status, &[Mark::Finished, Mark::OpenedDocument, Mark::ReviewedFolderRead])?;
        return (self.recovery == Some(Recovery::WriteDenied))
          .then_some(())
          .ok_or_else(|| io::Error::other("expected a separate write decision after the read"));
      }
      Recovery::Interactive => {
        self.require(status, &[Mark::Finished])?;
        return match self.recovery {
          Some(
            Recovery::SessionPublished
            | Recovery::SessionReopened
            | Recovery::ReadDenied
            | Recovery::WriteDenied,
          ) => Ok(()),
          _other => Err(io::Error::other(
            "native session did not finish its document request",
          )),
        };
      }
      Recovery::ReadDenied | Recovery::WriteDenied | Recovery::SessionPublished => {
        self.require(status, &[Mark::Finished])?;
        if self.seen.contains(&Mark::OpenedDocument) {
          return Err(io::Error::other(
            "the guest opened a document without read permission",
          ));
        }
        1
      }
      Recovery::SessionReopened => {
        self.require(status, &[Mark::Finished, Mark::OpenedDocument])?;
        1
      }
      Recovery::RejectProgram
      | Recovery::RejectRecord
      | Recovery::RejectImage
      | Recovery::RejectCorruption => 3,
      Recovery::Hibernate | Recovery::Resume | Recovery::Publish | Recovery::Reopen => 1,
    };
    ((status, self.recovery) == (Some(expected), Some(wanted)))
      .then_some(())
      .ok_or_else(|| {
        io::Error::other(format!(
          "storage recovery: QEMU exited {status:?} without the expected milestone"
        ))
      })
  }

  fn record(&mut self, line: &[u8]) -> io::Result<()> {
    let Ok(plain) = strip_controls(line);

    match plain.strip_prefix(b"console-kernel") {
      Some(_suffix) => self.observe(&plain),
      None => Ok(()),
    }
  }

  fn observe(&mut self, plain: &[u8]) -> io::Result<()> {
    let mut stdout = io::stdout().lock();
    stdout.write_all(plain)?;
    stdout.write_all(b"\n")?;
    stdout.flush()?;

    match MESSAGES.iter().find(|(text, _)| *text == plain) {
      Some((_, mark)) => {
        let Ok(()) = self.note(*mark);
      }
      None => {}
    }

    Ok(())
  }

  fn note(&mut self, mark: Mark) -> Result<(), Never> {
    match mark {
      Mark::Recovery(stage) => self.recovery = Some(stage),
      Mark::Network
      | Mark::Finished
      | Mark::Displayed
      | Mark::Benchmark
      | Mark::Scheduled
      | Mark::OpenedDocument
      | Mark::ReviewedFolderRead
      | Mark::Revoked
      | Mark::ReadStorage => {
        self.seen.insert(mark);
      }
    }

    Ok(())
  }
}

fn scripted_serial(
  serial: impl BufRead,
  input: impl Write,
  answers: Answers,
) -> io::Result<Milestones> {
  let mut state = (Milestones::default(), input, answers);
  read_lines(serial, &mut state, |(events, input, pending), line| {
    events.record(line)?;
    let Ok(plain) = strip_controls(line);

    match plain.strip_prefix(b"console-kernel: editor requests ") {
      None => Ok(()),
      Some(_request) => {
        let ((expected, response), rest) = pending
          .split_first()
          .ok_or_else(|| io::Error::other("unexpected extra permission request"))?;
        (plain == *expected)
          .then_some(())
          .ok_or_else(|| io::Error::other("unexpected document permission request"))?;
        input.write_all(&[*response])?;
        *pending = rest;
        Ok(())
      }
    }
  })?;
  state
    .2
    .is_empty()
    .then_some(state.0)
    .ok_or_else(|| io::Error::other("missing document permission request"))
}

fn read_serial(serial: impl BufRead) -> io::Result<Milestones> {
  let mut milestones = Milestones::default();
  read_lines(serial, &mut milestones, Milestones::record)?;
  Ok(milestones)
}

fn strip_controls(line: &[u8]) -> Result<Vec<u8>, Never> {
  let mut plain = Vec::with_capacity(line.len());
  let mut remaining = line;

  for _ in line {
    match remaining {
      [] => break,
      [b'\r', rest @ ..] => remaining = rest,
      [0x1b, rest @ ..] => {
        let Ok(next) = strip_escape(rest, &mut plain);
        remaining = next;
      }
      [byte, rest @ ..] => {
        plain.push(*byte);
        remaining = rest;
      }
    }
  }

  Ok(plain)
}

fn strip_escape<'a>(rest: &'a [u8], plain: &mut Vec<u8>) -> Result<&'a [u8], Never> {
  let tail = rest.strip_prefix(b"[").and_then(|sequence| {
    let mut bytes = sequence.iter();
    let letter = bytes.find(|byte| !byte.is_ascii_digit() && **byte != b';')?;
    letter.is_ascii_alphabetic().then_some(bytes.as_slice())
  });

  match tail {
    Some(next) => Ok(next),
    None => {
      plain.push(0x1b);
      Ok(rest)
    }
  }
}

enum Lockfile {
  Default,
  Pinned,
}

fn kernel_usb(esp: &Path, extras: &[&str], lockfile: Lockfile) -> io::Result<()> {
  let Ok(mut run) = cargo(&["run"]);

  match lockfile {
    Lockfile::Default => {}
    Lockfile::Pinned => {
      run.arg("--locked");
    }
  }

  let temporary = temporary_dir()?;
  checked(
    run
      .args([
        "--quiet",
        "-p",
        "console-development-tasks",
        "--example",
        "kernel-usb",
        "--",
      ])
      .arg(esp)
      .args(extras)
      .env("TMPDIR", temporary),
  )
}

fn native_build(generation: &Path) -> io::Result<()> {
  let Ok(folder) = parent(generation);
  LocalFiles::run(filesystem::create_folders(folder))?;
  let Ok(mut tool) = command(Program::Nix);
  checked(
    tool
      .args([
        "build",
        "--impure",
        "--file",
        "nix/native-generation.nix",
        "--out-link",
      ])
      .arg(generation),
  )
}

fn native_boot((generation, previous): (&str, &str)) -> io::Result<()> {
  let Ok(mut run) = command(Program::QemuX86_64);
  let Ok(options) = qemu_arguments(("qemu64", "256M"));
  run.args(options).args([
    "-device",
    "qemu-xhci,id=xhci",
    "-device",
    "usb-kbd,bus=xhci.0",
  ]);
  add_drive(&mut run, generation, ("current", 1))?;

  match previous {
    "" => {}
    prior => add_drive(&mut run, prior, ("previous", 2))?,
  }

  run.args([
    "-boot",
    "menu=on",
    "-nic",
    "none",
    "-serial",
    "stdio",
    "-device",
    "isa-debug-exit,iobase=0xf4,iosize=0x04",
    "-no-reboot",
  ]);

  run_native(run)
}

fn run_native(mut run: Command) -> io::Result<()> {
  let exit = status(&mut run)?;

  match exit.code() {
    Some(0 | 65) => Ok(()),
    Some(_) | None => Err(io::Error::other(ChildExited {
      command: "native-boot: QEMU".to_owned(),
      status: exit,
    })),
  }
}

fn add_drive(run: &mut Command, generation: &str, (id, index): (&str, u8)) -> io::Result<()> {
  let esp = LocalFiles::run(filesystem::canonicalize(Path::new(generation).join("esp")))?;
  require_file(&esp.join(EFI))?;
  let mut escaped = Vec::new();

  for byte in esp.as_os_str().as_bytes() {
    escaped.push(*byte);

    match byte {
      b',' => escaped.push(b','),
      _other => {}
    }
  }

  let Ok(mut drive) = prefixed(
    &format!("if=none,id={id},format=raw,file=fat:"),
    OsString::from_vec(escaped),
  );
  drive.push(",readonly=on");
  run.arg("-drive").arg(drive).arg("-device").arg(format!(
    "usb-storage,bus=xhci.0,drive={id},serial=console-{id},removable=on,bootindex={index}"
  ));

  Ok(())
}

fn compute_dir() -> Result<PathBuf, Never> {
  let Ok(target_root) = target_dir();
  Ok(target_root.join("kernel-compute"))
}

fn compute_worker() -> io::Result<()> {
  let Ok(build) = compute_dir();
  LocalFiles::run(filesystem::create_folders(&build))?;
  let Ok(mut tool) = command(Program::Cc);
  checked(
    tool
      .args([
        "-std=c17",
        "-O2",
        "-Wall",
        "-Wextra",
        "-Werror",
        "crates/console-operating-system-linux/compute/vulkan.c",
        "-o",
      ])
      .arg(build.join("vulkan"))
      .arg("-lvulkan"),
  )
}

const COMPUTE_EXAMPLE: &[&str] = &[
  "-p",
  "console-operating-system-kernel-compute",
  "--features",
  "hosted-compute",
  "--example",
  "compute-benchmark",
];
const VIDEO_EXAMPLE: &[&str] = &[
  "-p",
  "console-application-media-viewer",
  "--example",
  "video-presentation",
];

fn compute_benchmark(profile: &str) -> io::Result<()> {
  let Ok(build) = compute_dir();

  for shader in ["checksum-bench", "wrapping-sum", "mandelbrot"] {
    let Ok(mut emit) = cargo(&["run", "--locked", "--quiet", "--release"]);
    emit
      .args(COMPUTE_EXAMPLE)
      .args(["--", "--emit-shader", shader]);
    compile_shader(&build, shader, &mut emit)?;
  }

  let Ok(mut build_command) = cargo(&["run", "--locked", "--release"]);
  checked(
    build_command
      .args(COMPUTE_EXAMPLE)
      .arg("--")
      .arg(build.join("vulkan"))
      .arg(build.join("checksum-bench.spv"))
      .arg(build.join("mandelbrot.spv"))
      .arg(profile),
  )
}

fn video_benchmark(clip: &str) -> io::Result<()> {
  let Ok(build) = compute_dir();
  let Ok(mut emit) = cargo(&["run", "--locked", "--quiet", "--release"]);
  emit.args(VIDEO_EXAMPLE).args(["--", "--emit-shader"]);
  compile_shader(&build, "video-colour", &mut emit)?;
  let Ok(mut build_command) = cargo(&["run", "--locked", "--release"]);
  checked(
    build_command
      .args(VIDEO_EXAMPLE)
      .arg("--")
      .arg(clip)
      .arg(build.join("vulkan"))
      .arg(build.join("video-colour.spv")),
  )
}

fn compile_shader(build: &Path, name: &str, emit: &mut Command) -> io::Result<()> {
  let relative = Relative::new(Path::new(name))?;
  let base = build.join(relative);
  let source = base.with_extension("comp");
  let compiled = base.with_extension("spv");
  let shader = LocalFiles::run(filesystem::open_staged_copy(&source))?;
  checked(emit.stdout(shader))?;
  let Ok(mut tool) = command(Program::GlslangValidator);
  checked(
    tool
      .args(["--target-env", "vulkan1.0", "-V"])
      .arg(source)
      .arg("-o")
      .arg(&compiled),
  )?;
  let Ok(mut validator) = command(Program::SpirvVal);
  checked(validator.args(["--target-env", "vulkan1.0"]).arg(compiled))
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn scripted_owner_only_answers_the_expected_request() -> io::Result<()> {
    let mut replies = Vec::new();
    let transcript = [READ, b"\r\n", WRITE, b"\r\n"].concat();
    let script: Answers = &[(READ, b'r'), (WRITE, b'n')];
    let _events = scripted_serial(transcript.as_slice(), &mut replies, script)?;
    assert_eq!(replies, b"rn");
    replies.clear();
    let altered = scripted_serial(WRITE, &mut replies, script);
    assert!(matches!(altered, Err(fault) if fault.kind() == io::ErrorKind::Other));
    assert!(replies.is_empty());
    let missing = scripted_serial(READ, &mut replies, script);
    assert!(matches!(missing, Err(fault) if fault.kind() == io::ErrorKind::Other));
    assert_eq!(replies, b"r");
    Ok(())
  }

  #[test]
  fn read_only_access_requires_both_the_read_and_the_refused_save() -> io::Result<()> {
    let mut guest = Milestones::default();
    let Ok(()) = guest.note(Mark::Finished);
    let Ok(()) = guest.note(Mark::Recovery(Recovery::WriteDenied));
    guest.verify_recovery(Some(1), Recovery::WriteDenied)?;
    assert!(
      guest
        .verify_recovery(Some(1), Recovery::ReadOnlyFolder)
        .is_err()
    );
    let Ok(()) = guest.note(Mark::OpenedDocument);
    assert!(guest.verify_recovery(Some(1), Recovery::ReadOnlyFolder).is_err());
    let Ok(()) = guest.note(Mark::ReviewedFolderRead);
    guest.verify_recovery(Some(1), Recovery::ReadOnlyFolder)?;
    let Ok(()) = guest.note(Mark::Recovery(Recovery::ReadDenied));
    assert!(
      guest
        .verify_recovery(Some(1), Recovery::ReadOnlyFolder)
        .is_err()
    );
    assert!(
      guest
        .verify_recovery(Some(1), Recovery::ReadDenied)
        .is_err()
    );
    Ok(())
  }

  #[test]
  fn a_closed_session_also_needs_the_expected_storage_receipt_and_exit() -> io::Result<()> {
    let log =
      b"\x1b[2Jconsole-kernel: request 1 opened the document through the storage grant\r\n\
      console-kernel: supervised storage reopened revision 1 and refunded eight credits\r\n\
      console-kernel: native session closed";
    let transcript = read_serial(log.as_slice())?;
    transcript.verify_recovery(Some(1), Recovery::SessionReopened)?;
    assert_eq!(
      transcript
        .verify_recovery(Some(1), Recovery::SessionPublished)
        .map_err(|fault| fault.kind()),
      Err(io::ErrorKind::Other)
    );
    assert_eq!(
      transcript
        .verify_recovery(Some(124), Recovery::SessionReopened)
        .map_err(|fault| fault.kind()),
      Err(io::ErrorKind::Other)
    );
    Ok(())
  }

  #[test]
  fn the_benchmark_needs_all_four_milestones() -> io::Result<()> {
    let mut guest = Milestones::default();
    let check = Check::IpcBenchmark { accelerator: "tcg" };

    for mark in [
      Mark::Finished,
      Mark::Displayed,
      Mark::Benchmark,
      Mark::Scheduled,
    ] {
      assert_eq!(
        guest.verify(Some(1), check).map_err(|fault| fault.kind()),
        Err(io::ErrorKind::Other)
      );
      let Ok(()) = guest.note(mark);
    }

    guest.verify(Some(1), check)
  }

  #[test]
  fn a_truncated_escape_does_not_hide_text() {
    let Ok(plain) = strip_controls(b"one\x1b[31mtwo\x1b[0m\r\x1b[2;");
    assert_eq!(plain, b"onetwo\x1b[2;");
  }
}
