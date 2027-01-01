//! Two disposable QEMU guests. The Linux initramfs has no host network,
//! disks or login service. Only PID 1 (and its isolated test peer) can
//! configure the simulated radios. Run with just kernel-network-driver.

use std::path::Path;
use std::process::Command;

#[path = "driver-vm/guest.rs"]
mod guest;
#[path = "driver-vm/image.rs"]
mod image;

#[path = "driver-vm/peer.rs"]
mod peer;

use console_network_service::driver_fixture::SESSION;
use std::io::{BufRead, BufReader, Read, Take, Write};
use std::process::{Child, ChildStdout, Stdio};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn run(command: &mut Command) -> Result<()> {
  let status = command.status()?;

  match status.success() {
    true => Ok(()),
    false => Err(format!("{command:?} exited {status}").into()),
  }
}

fn main() -> Result<()> {
  let argument = std::env::args_os().nth(1);

  match (std::process::id(), std::fs::read("/console-driver-test")) {
    (1, Ok(_)) => guest::start(),
    (_, Ok(_)) if argument.as_deref() == Some("peer".as_ref()) => peer::serve(),
    (_, Ok(_)) | (1, Err(_)) => Err("invalid guest role".into()),
    (_, Err(_)) => {
      let kernel = argument.ok_or("missing Linux kernel directory")?;
      launch(Path::new(&kernel))
    }
  }
}

fn launch(kernel: &Path) -> Result<()> {
  image::prepare(kernel)?;
  let mut command = Command::new("qemu-system-x86_64");
  command.args([
    "-machine",
    "microvm,acpi=on,rtc=on",
    "-cpu",
    "max",
    "-m",
    "512M",
    "-nodefaults",
  ]);
  command.arg("-kernel").arg(kernel.join("vmlinuz"));
  command.args([
    "-initrd",
    "driver/linux.cpio",
    "-append",
    concat!(
      "console=ttyS0,115200 quiet panic=1 earlycon=uart,io,0x3f8 random.trust_cpu=on ",
      "tsc=unstable console_driver_fixture",
    ),
  ]);
  let mut linux = Guest::launch(&mut command)?;
  linux.wait_for("DRIVER ready")?;
  println!("Linux radio service ready");
  let mut console = Guest::launch(Command::new("qemu-system-x86_64").args([
    "-machine",
    "q35",
    "-cpu",
    "qemu64",
    "-m",
    "256M",
    "-bios",
    "/usr/share/edk2/x64/OVMF.4m.fd",
    "-drive",
    "if=none,id=preview,format=raw,file=fat:./esp,readonly=on",
    "-device",
    "qemu-xhci",
    "-device",
    "usb-storage,drive=preview,removable=on,bootindex=1",
    "-device",
    "isa-debug-exit,iobase=0xf4,iosize=0x04",
  ]))?;

  for step in SESSION {
    let Ok(byte) = step.request();
    console.wait_for(&format!("console-kernel: driver {}", char::from(byte)))?;
    println!("ConsoleOS requested {step:?}");
    linux.send(byte)?;
    let reply = linux.line()?;

    match reply.strip_prefix(b"DRIVER ") {
      Some([answer]) => {
        console.send(*answer)?;
        let Ok(accepted) = step.accept(Some(*answer));
        accepted.ok_or("unexpected Linux reply")?;
        println!("ConsoleOS {step:?} received {}", char::from(*answer));
      }
      _ => return Err(format!("Linux failed {step:?}: {}", reply.escape_ascii()).into()),
    }
  }

  console.wait_for("console-kernel: driver session complete")?;
  console.finish(1)?;
  linux.finish(0)
}

// Direct children only. The recipe bounds the lifetime of the whole process
// group. Close both guests on the first failure, including malformed output.
struct Guest {
  child: Child,
  output: BufReader<Take<ChildStdout>>,
}

impl Drop for Guest {
  fn drop(&mut self) {
    let _kill = self.child.kill();
    let _exit = self.child.wait();
  }
}

impl Guest {
  fn launch(command: &mut Command) -> Result<Self> {
    let mut child = command
      .args([
        "-nic",
        "none",
        "-display",
        "none",
        "-no-reboot",
        "-serial",
        "stdio",
      ])
      .stdin(Stdio::piped())
      .stdout(Stdio::piped())
      .spawn()?;
    let output = BufReader::new(child.stdout.take().ok_or("no serial port")?.take(65536));
    Ok(Self { child, output })
  }

  fn send(&mut self, byte: u8) -> Result<()> {
    let port = self.child.stdin.as_mut().ok_or("serial closed")?;
    port.write_all(&[byte])?;
    Ok(())
  }

  fn line(&mut self) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    self.output.read_until(b'\n', &mut bytes)?;

    match bytes.pop() {
      Some(b'\n') => {}
      Some(_) | None => return Err("serial closed or exceeded budget".into()),
    }

    match bytes.last() {
      Some(b'\r') => {
        let _cr = bytes.pop();
      }
      Some(_) | None => {}
    }

    Ok(bytes)
  }

  fn wait_for(&mut self, expected: &str) -> Result<()> {
    for _ in 0..256 {
      let bytes = self.line()?;

      if bytes == expected.as_bytes() {
        return Ok(());
      }

      if bytes.starts_with(b"DRIVER ") || bytes.starts_with(b"console-kernel: driver ") {
        return Err(format!("expected {expected}, received {}", bytes.escape_ascii()).into());
      }
    }

    Err("serial line budget exceeded".into())
  }

  fn finish(&mut self, code: i32) -> Result<()> {
    let status = self.child.wait()?;

    match status.code() {
      Some(value) if value == code => Ok(()),
      Some(_) | None => Err(format!("unexpected QEMU exit {status}").into()),
    }
  }
}
