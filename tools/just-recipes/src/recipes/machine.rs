use std::ffi::OsString;
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use console_core_atomic_writes::{LocalFiles, filesystem};
use console_core_external_programs::Program;
use console_program_lifetime::{Effect, LocalChildren, let_go};

use super::{
  cargo, checked, child_exited, command, install, parent, prefixed, require_file, status,
  target_dir, temporary_dir,
};

const FIRMWARE: &str = "x86_64-unknown-uefi";
const ESP: &str = "target/kernel/esp";
const EFI: &str = "EFI/BOOT/BOOTX64.EFI";
const OVMF: &str = "/usr/share/edk2/x64/OVMF.4m.fd";

pub(super) fn run(name: &str, arguments: &[String]) -> io::Result<()> {
  match (name, arguments) {
    ("kernel-image", []) => kernel_image(),
    ("kernel", [cpu, memory]) => kernel(cpu, memory, Path::new(ESP), Check::Boot),
    ("kernel-storage", []) => kernel_storage(),
    ("kernel-storage-recovery", []) => kernel_storage_recovery(),
    ("kernel-hibernation", []) => kernel_hibernation(),
    ("kernel-task-scheduling", []) => kernel_task_scheduling(),
    ("kernel-ipc-benchmark", [acceleration]) => kernel_ipc_benchmark(acceleration),
    ("kernel-input", []) => kernel_usb(Path::new(ESP), &[], Lockfile::Default),
    ("kernel-input", [mode]) => kernel_usb(Path::new(ESP), &[mode], Lockfile::Default),
    ("kernel-browser", []) => kernel_usb(Path::new(ESP), &["browser"], Lockfile::Pinned),
    ("native-build", [generation]) => native_build(Path::new(generation)),
    ("native-boot", [generation, previous]) => native_boot(generation, previous),
    ("native-check", [generation, expected]) => kernel_usb(
      &Path::new(generation).join("esp"),
      &[expected],
      Lockfile::Pinned,
    ),
    ("compute-worker", []) => compute_worker(),
    ("compute-benchmark", [profile]) => compute_benchmark(profile),
    ("video-presentation-benchmark", [clip]) => video_benchmark(clip),
    _invalid => Err(io::Error::other(format!("invalid arguments for {name}"))),
  }
}

fn kernel_image() -> io::Result<()> {
  stage_kernel(Path::new(ESP), &target_dir(), &[])
}

fn stage_kernel(esp: &Path, target: &Path, features: &[&str]) -> io::Result<()> {
  checked(
    cargo(&[
      "build",
      "--quiet",
      "--release",
      "-p",
      "console-operating-system-unified-extensible-firmware-interface",
      "--target",
      FIRMWARE,
      "--target-dir",
    ])
    .arg(target)
    .args(features),
  )?;
  install(
    &target.join(FIRMWARE).join("release/console-kernel.efi"),
    &esp.join(EFI),
  )
}

fn kernel_storage() -> io::Result<()> {
  let directory = Path::new("target/kernel/storage");
  let esp = directory.join("esp");
  let target = target_dir().join("kernel-storage");
  stage_kernel(
    &esp,
    &target,
    &["--locked", "--features", "virtio-block-smoke"],
  )?;
  let fixture = directory.join("read-only.raw");
  let mut disk = File::create(&fixture)?;
  disk.write_all(&[0x5a_u8; 512])?;
  disk.write_all(&[0xa5_u8; 512])?;
  disk.set_len(1_048_576)?;
  drop(disk);

  kernel("qemu64", "256M", &esp, Check::Storage(&fixture))
}

fn kernel_storage_recovery() -> io::Result<()> {
  let directory = Path::new("target/kernel/storage-recovery");
  let esp = directory.join("esp");
  stage_kernel(
    &esp,
    &target_dir().join("kernel-storage-recovery"),
    &["--locked", "--features", "virtio-block-recovery"],
  )?;
  let fixture = temporary_dir().join(format!(
    "console-storage-recovery-{}.raw", std::process::id()
  ));
  let disk = File::create_new(&fixture)?;
  let checked = check_storage_recovery(&esp, &fixture, disk);
  let removed = LocalFiles::run(filesystem::remove_file(fixture));
  checked.and(removed)
}

fn check_storage_recovery(esp: &Path, fixture: &Path, mut disk: File) -> io::Result<()> {
  disk.write_all(b"CONS-VM1")?;
  disk.set_len(1_048_576)?;
  drop(disk);

  kernel("qemu64", "256M", esp, Check::StorageRecovery(fixture, Recovery::Publish))?;
  kernel("qemu64", "256M", esp, Check::StorageRecovery(fixture, Recovery::Reopen))?;

  let mut disk = File::options().write(true).open(fixture)?;
  let payload = 8_u64.saturating_mul(512).saturating_add(16);
  let _at = disk.seek(SeekFrom::Start(payload))?;
  disk.write_all(&[0xff])?;
  drop(disk);
  kernel("qemu64", "256M", esp, Check::StorageRecovery(fixture, Recovery::RejectCorruption))
}

fn kernel_hibernation() -> io::Result<()> {
  let target = target_dir();
  let esp = target.join("kernel/hibernation/esp");
  stage_kernel(&esp, &target, &["--locked", "--features", "native-hibernation"])?;
  let fixture = temporary_dir().join(format!(
    "console-hibernation-{}.raw", std::process::id()
  ));
  let disk = File::create_new(&fixture)?;
  let checked = check_hibernation(&esp, &fixture, disk);
  let removed = LocalFiles::run(filesystem::remove_file(fixture));
  checked.and(removed)
}

fn check_hibernation(esp: &Path, fixture: &Path, mut disk: File) -> io::Result<()> {
  disk.write_all(b"CONS-HB1")?;
  disk.set_len(1_048_576)?;
  drop(disk);

  let boot = |stage| kernel("qemu64", "256M", esp, Check::StorageRecovery(fixture, stage));
  boot(Recovery::Hibernate)?;
  // Damage a byte of the stack, then put it back. A rejected image must
  // never reach user mode or consume the commit record.
  let mut disk = File::options().read(true).write(true).open(fixture)?;
  let last = SeekFrom::Start(19 * 512 - 1);
  let mut byte = [0];
  disk.seek(last)?;
  disk.read_exact(&mut byte)?;
  disk.seek(last)?;
  disk.write_all(&byte.map(|value| value ^ 1))?;
  boot(Recovery::RejectImage)?;
  disk.seek(last)?;
  disk.write_all(&byte)?;
  boot(Recovery::Resume)?;

  let mut header = [0; 512];
  disk.seek(SeekFrom::Start(8 * 512))?;
  disk.read_exact(&mut header)?;
  match header == [0; 512] {
    true => Ok(()),
    false => Err(io::Error::other("a resumed image could be replayed")),
  }
}

fn kernel_task_scheduling() -> io::Result<()> {
  let esp = Path::new("target/kernel/task-scheduling/esp");
  let target = target_dir().join("kernel-task-scheduling");
  stage_kernel(esp, &target, &["--locked", "--features", "native-task-scheduling"])?;

  kernel("qemu64", "256M", esp, Check::TaskScheduling)
}

fn kernel_ipc_benchmark(acceleration: &str) -> io::Result<()> {
  let (cpu, accelerator) = match acceleration {
    "kvm" => ("host", "kvm"),
    "tcg" => ("Nehalem,+fsgsbase,+pdpe1gb", "tcg,thread=single"),
    _ => return Err(io::Error::other("expected kvm or tcg for the IPC benchmark")),
  };
  let esp = Path::new("target/kernel/ipc-benchmark/esp");
  let target = target_dir().join("kernel-ipc-benchmark");
  stage_kernel(esp, &target, &["--locked", "--features", "native-ipc-benchmark"])?;

  kernel(cpu, "1024M", esp, Check::IpcBenchmark { accelerator })
}

fn qemu_arguments<'a>(cpu: &'a str, memory: &'a str) -> [&'a str; 8] {
  ["-machine", "q35", "-cpu", cpu, "-m", memory, "-bios", OVMF]
}

enum Check<'a> {
  Boot,
  Storage(&'a Path),
  StorageRecovery(&'a Path, Recovery),
  TaskScheduling,
  IpcBenchmark { accelerator: &'a str },
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Recovery {
  Publish,
  Reopen,
  RejectCorruption,
  Hibernate,
  RejectImage,
  Resume,
}

fn kernel(cpu: &str, memory: &str, esp: &Path, check: Check<'_>) -> io::Result<()> {
  let Ok(qemu) = Program::QemuX86_64.name();
  let boot_drive = format!(
    "if=none,id=preview,format=raw,file=fat:{},readonly=on",
    esp.display()
  );
  let deadline = match check {
    Check::IpcBenchmark { .. } => "180",
    Check::Boot | Check::Storage(_) | Check::StorageRecovery(..) | Check::TaskScheduling => "60",
  };
  let mut guest = command(Program::Timeout);
  guest
    .args([deadline, qemu])
    .args(qemu_arguments(cpu, memory))
    .args(["-drive", &boot_drive])
    .args([
      "-device",
      "qemu-xhci",
      "-device",
      "usb-storage,drive=preview,removable=on,bootindex=1",
      "-nic",
      "none",
      "-display",
      "none",
      "-serial",
      "stdio",
      "-device",
      "isa-debug-exit,iobase=0xf4,iosize=0x04",
      "-no-reboot",
    ]);

  let storage = match check {
    Check::Storage(fixture) => Some((fixture, "readonly=on,iops_rd=16")),
    Check::StorageRecovery(fixture, _) => Some((fixture, "cache=writeback")),
    Check::Boot | Check::TaskScheduling | Check::IpcBenchmark { .. } => None,
  };
  if let Some((fixture, media)) = storage {
    let drive = format!(
      "if=none,id=blk,format=raw,file={},{media}", fixture.display()
    );
    guest.args([
      "-drive",
      &drive,
      "-device",
      "virtio-blk-pci,drive=blk,disable-modern=on,disable-legacy=off,queue-size=8,num-queues=1,request-merging=off",
    ]);
  }

  if let Check::IpcBenchmark { accelerator } = check {
    guest.args(["-accel", accelerator, "-smp", "1"]);
  }

  guest.stdout(Stdio::piped());
  let mut running = let_go().run(&mut guest)?;
  let Ok(serial) = running.take_stdout();
  let serial = serial
    .ok_or_else(|| io::Error::other("QEMU has no serial pipe"))?;
  let milestones = read_serial(BufReader::new(serial));
  let exit = LocalChildren::run(running.wait())?;
  let milestones = milestones?;

  if let Check::StorageRecovery(_, wanted) = check {
    return match (exit.code(), wanted, milestones.recovery) {
      (Some(1), Recovery::Hibernate, Some(Recovery::Hibernate))
      | (Some(1), Recovery::Resume, Some(Recovery::Resume))
      | (Some(3), Recovery::RejectImage, Some(Recovery::RejectImage))
      | (Some(1), Recovery::Publish, Some(Recovery::Publish))
      | (Some(1), Recovery::Reopen, Some(Recovery::Reopen))
      | (Some(3), Recovery::RejectCorruption, Some(Recovery::RejectCorruption)) => Ok(()),
      (status, _, _) => Err(io::Error::other(format!(
        "storage recovery: QEMU exited {status:?} without the expected milestone"
      ))),
    };
  }

  match (exit.code(), milestones) {
    (
      Some(1),
      Milestones {
        finished: true,
        displayed: true,
        read_storage,
        completed_task_scheduling,
        completed_ipc_benchmark,
        recovery: _,
      },
    ) if match check {
      Check::Boot => true,
      Check::Storage(_) => read_storage,
      Check::StorageRecovery(..) => false,
      Check::TaskScheduling => completed_task_scheduling,
      Check::IpcBenchmark { .. } => completed_task_scheduling && completed_ipc_benchmark,
    } => Ok(()),
    (status, _) => Err(io::Error::other(format!(
      "kernel: QEMU exited {status:?}, and a complete transcript is required"
    ))),
  }
}

#[derive(Default)]
struct Milestones {
  finished: bool,
  displayed: bool,
  read_storage: bool,
  completed_task_scheduling: bool,
  completed_ipc_benchmark: bool,
  recovery: Option<Recovery>,
}

fn read_serial(serial: impl BufRead) -> io::Result<Milestones> {
  let mut milestones = Milestones::default();

  for line in serial.split(b'\n') {
    let line = line?;
    let plain = strip_controls(&line);
    match plain.starts_with(b"console-kernel").then_some(()) {
      Some(()) => {}
      None => continue,
    }

    let mut stdout = io::stdout().lock();
    stdout.write_all(&plain)?;
    stdout.write_all(b"\n")?;
    stdout.flush()?;

    match plain.as_slice() {
      b"console-kernel: every step held" => milestones.finished = true,
      b"console-kernel: the browser page is on the panel" => milestones.displayed = true,
      b"console-kernel: both VirtIO block reads matched" => milestones.read_storage = true,
      b"console-kernel: ring 3 task hibernated" => {
        milestones.recovery = Some(Recovery::Hibernate);
      }
      b"console-kernel: ring 3 task resumed and returned 42" => {
        milestones.recovery = Some(Recovery::Resume);
      }
      b"console-kernel: hibernation failed: invalid hibernation image (Contents)" => {
        milestones.recovery = Some(Recovery::RejectImage);
      }
      b"console-kernel: document 9001 and receipt revision 1 flushed" => {
        milestones.recovery = Some(Recovery::Publish);
      }
      b"console-kernel: reboot recovered document 9001 and receipt revision 1" => {
        milestones.recovery = Some(Recovery::Reopen);
      }
      b"console-kernel: durable document check failed: the durable document record is corrupt or conflicts with the retry" => {
        milestones.recovery = Some(Recovery::RejectCorruption);
      }
      b"console-kernel: native task scheduling and interprocess communication settled six requests, refunded six credits and published one document" => {
        milestones.completed_task_scheduling = true;
      }
      b"console-kernel: IPC benchmark completed all trials" => {
        milestones.completed_ipc_benchmark = true;
      }
      _other => {}
    }
  }

  Ok(milestones)
}

fn strip_controls(line: &[u8]) -> Vec<u8> {
  let mut plain = Vec::with_capacity(line.len());
  let mut skip_until = 0;
  for (index, byte) in line.iter().copied().enumerate() {
    match (index < skip_until, byte) {
      (true, _) | (_, b'\r') => continue,
      (false, 0x1b) => match line.get(index..).and_then(control_end) {
        Some(length) => skip_until = index.saturating_add(length),
        None => plain.push(byte),
      },
      (false, text) => plain.push(text),
    }
  }

  plain
}

fn control_end(text: &[u8]) -> Option<usize> {
  let after_escape = text.strip_prefix(b"\x1b[")?;
  let (end, letter) = after_escape
    .iter()
    .enumerate()
    .find(|(_, byte)| !byte.is_ascii_digit() && **byte != b';')?;

  letter
    .is_ascii_alphabetic()
    .then_some(end.saturating_add(3))
}

enum Lockfile {
  Default,
  Pinned,
}

fn kernel_usb(esp: &Path, extras: &[&str], lockfile: Lockfile) -> io::Result<()> {
  let mut run = cargo(&["run"]);
  match lockfile {
    Lockfile::Default => {}
    Lockfile::Pinned => {
      run.arg("--locked");
    }
  }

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
      .env("TMPDIR", temporary_dir()),
  )
}

fn native_build(generation: &Path) -> io::Result<()> {
  LocalFiles::run(filesystem::create_folders(parent(generation)))?;
  checked(
    command(Program::Nix)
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

fn native_boot(generation: &str, previous: &str) -> io::Result<()> {
  let mut run = command(Program::QemuX86_64);
  run.args(qemu_arguments("qemu64", "256M")).args([
    "-device",
    "qemu-xhci,id=xhci",
    "-device",
    "usb-kbd,bus=xhci.0",
  ]);
  add_drive(&mut run, generation, "current", 1)?;
  match previous {
    "" => {}
    previous => add_drive(&mut run, previous, "previous", 2)?,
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

  let exit = status(&mut run)?;
  match exit.code() {
    Some(0 | 65) => Ok(()),
    _failed => Err(child_exited("native-boot: QEMU".to_owned(), exit)),
  }
}

fn add_drive(run: &mut Command, generation: &str, id: &str, index: u8) -> io::Result<()> {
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

  let mut drive = prefixed(
    &format!("if=none,id={id},format=raw,file=fat:"),
    OsString::from_vec(escaped),
  );
  drive.push(",readonly=on");
  run.arg("-drive").arg(drive).arg("-device").arg(format!(
    "usb-storage,bus=xhci.0,drive={id},serial=console-{id},removable=on,bootindex={index}"
  ));

  Ok(())
}

fn compute_dir() -> PathBuf {
  target_dir().join("kernel-compute")
}

fn compute_worker() -> io::Result<()> {
  let build = compute_dir();
  LocalFiles::run(filesystem::create_folders(&build))?;
  checked(
    command(Program::Cc)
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
  let build = compute_dir();
  for shader in ["checksum-bench", "wrapping-sum", "mandelbrot"] {
    let mut emit = cargo(&["run", "--locked", "--quiet", "--release"]);
    emit
      .args(COMPUTE_EXAMPLE)
      .args(["--", "--emit-shader", shader]);
    compile_shader(&build, shader, &mut emit)?;
  }

  checked(
    cargo(&["run", "--locked", "--release"])
      .args(COMPUTE_EXAMPLE)
      .arg("--")
      .arg(build.join("vulkan"))
      .arg(build.join("checksum-bench.spv"))
      .arg(build.join("mandelbrot.spv"))
      .arg(profile),
  )
}

fn video_benchmark(clip: &str) -> io::Result<()> {
  let build = compute_dir();
  let mut emit = cargo(&["run", "--locked", "--quiet", "--release"]);
  emit.args(VIDEO_EXAMPLE).args(["--", "--emit-shader"]);
  compile_shader(&build, "video-colour", &mut emit)?;
  checked(
    cargo(&["run", "--locked", "--release"])
      .args(VIDEO_EXAMPLE)
      .arg("--")
      .arg(clip)
      .arg(build.join("vulkan"))
      .arg(build.join("video-colour.spv")),
  )
}

fn compile_shader(build: &Path, name: &str, emit: &mut Command) -> io::Result<()> {
  let source = build.join(format!("{name}.comp"));
  let compiled = build.join(format!("{name}.spv"));
  let shader = File::create(&source)?;
  checked(emit.stdout(shader))?;
  checked(
    command(Program::GlslangValidator)
      .args(["--target-env", "vulkan1.0", "-V"])
      .arg(source)
      .arg("-o")
      .arg(&compiled),
  )?;
  checked(
    command(Program::SpirvVal)
      .args(["--target-env", "vulkan1.0"])
      .arg(compiled),
  )
}
