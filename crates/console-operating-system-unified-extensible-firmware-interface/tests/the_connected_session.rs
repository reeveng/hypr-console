//! Set CONSOLE_CONNECTED_EFI to the prebuilt native-session + native-network
//! EFI image and TMPDIR to a scratch directory when invoking cargo test.
//! Run the ignored test on a Linux host with QEMU and OVMF.
//! Three independent guests share only the disposable disk and boot image.

#![cfg(target_os = "linux")]

use console_core_atomic_writes::{LocalFiles, filesystem};
use console_core_computer_concepts::Equality;
use console_core_external_programs::Program;
use console_program_lifetime::{Effect, LocalChildren, let_go};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::Stdio;

const WRITE: &str = "console-kernel: editor requests Documents/report.txt write [w once, W until exit, E write Documents until exit, n deny]";
const READ: &str = "console-kernel: editor requests Documents/report.txt read [r once, R until exit, D read Documents until exit, n deny]";
const QUEUED: &str = "console-kernel: editor requests queued read [c continue, x revoke]";
const SEND: &str =
  "console-kernel: send reopened document to isolated QEMU gateway [y once, n deny]";
const FLUSHED: &str = "supervised storage flushed revision 1";
const REOPENED: &str = "supervised storage reopened revision 1";
const CONFIRMED: &str = "isolated network confirmed 8 document bytes";
const DENIED: &str = "network transfer denied";
const FILESYSTEM: &str = "filesystem ProcessId";
const PROTOCOL: &str = "ring-3 network protocol";
const DRIVER: &str = "ring-3 network driver";

#[derive(Debug, Clone, Copy)]
enum Boot {
  Publish,
  Connect,
  Deny,
}

impl Boot {
  fn answer(self, line: &str) -> io::Result<Option<u8>> {
    match (self, line) {
      (_, WRITE) => Ok(Some(b'W')),
      (Self::Connect | Self::Deny, READ) => Ok(Some(b'R')),
      (Self::Connect | Self::Deny, QUEUED) => Ok(Some(b'c')),
      (Self::Connect, SEND) => Ok(Some(b'y')),
      (Self::Deny, SEND) => Ok(Some(b'n')),
      (Self::Publish, SEND) => Err(io::Error::other(
        "unexpected network request on initial save",
      )),
      _ => Ok(None),
    }
  }

  fn verify(self, transcript: &str) -> io::Result<()> {
    let (required, forbidden): (&[&str], &[&str]) = match self {
      Self::Publish => (&[WRITE, FLUSHED], &[CONFIRMED, DENIED, PROTOCOL, DRIVER]),
      Self::Connect => (
        &[
          READ, QUEUED, REOPENED, SEND, FILESYSTEM, PROTOCOL, DRIVER, CONFIRMED,
        ],
        &[DENIED],
      ),
      Self::Deny => (
        &[READ, QUEUED, REOPENED, SEND, DENIED],
        &[CONFIRMED, PROTOCOL, DRIVER],
      ),
    };

    for text in ["ring-3 block driver", "native session closed"]
      .iter()
      .chain(required)
    {
      match transcript.split_once(*text) {
        Some(_) => {}
        None => {
          return Err(io::Error::other(format!(
            "{self:?} missed {text}\n{transcript}"
          )));
        }
      }
    }

    for text in forbidden {
      match transcript.split_once(*text) {
        None => {}
        Some(_) => {
          return Err(io::Error::other(format!(
            "{self:?} unexpectedly reported {text}\n{transcript}"
          )));
        }
      }
    }

    Ok(())
  }

  fn run(self, root: &Path) -> io::Result<()> {
    let Ok(mut command) = Program::Timeout.command();
    let Ok(qemu) = Program::QemuX86_64.name();
    command.current_dir(root).args([
      "--kill-after=3s", "60s", qemu,
      "-machine", "q35", "-cpu", "qemu64", "-m", "256M",
      "-bios", "/usr/share/edk2/x64/OVMF.4m.fd",
      "-drive", "if=none,id=preview,format=raw,file=fat:./esp,readonly=on",
      "-device", "qemu-xhci",
      "-device", "usb-storage,drive=preview,removable=on,bootindex=1",
      "-display", "none", "-serial", "stdio",
      "-device", "isa-debug-exit,iobase=0xf4,iosize=0x04", "-no-reboot",
      "-drive", "if=none,id=blk,format=raw,file=document.raw,cache=writeback",
      "-device", "virtio-blk-pci,drive=blk,disable-modern=on,disable-legacy=off,queue-size=8,num-queues=1,request-merging=off",
    ]);

    match self {
      Self::Connect | Self::Deny => {
        command.args([
          "-netdev", "user,id=lan,restrict=on,ipv6=off",
          "-device", "virtio-net-pci,netdev=lan,disable-modern=on,disable-legacy=off,mac=52:54:00:12:34:56,romfile=",
        ]);
      }
      Self::Publish => {
        command.args(["-nic", "none"]);
      }
    }

    command.stdin(Stdio::piped()).stdout(Stdio::piped());
    let mut child = let_go().run(&mut command)?;
    let Ok(input) = child.take_stdin();
    let Ok(output) = child.take_stdout();
    let serial = self.drive(input, output);
    let status = LocalChildren::run(child.wait())?;
    let transcript = serial?;

    match status.code() {
      Some(1) => self.verify(&transcript),
      Some(_) | None => Err(io::Error::other(format!(
        "{self:?} QEMU exited {status}\n{transcript}"
      ))),
    }
  }

  fn drive(self, input: Option<impl Write>, output: Option<impl Read>) -> io::Result<String> {
    let mut writer = input.ok_or_else(|| io::Error::other("missing serial input"))?;
    let reader = output.ok_or_else(|| io::Error::other("missing serial output"))?;
    let mut serial = BufReader::new(reader).take(262_144);
    let mut transcript = String::new();

    for raw in serial.by_ref().split(b'\n') {
      let bytes = raw?;
      let line = match bytes.strip_prefix(b"console-kernel: ") {
        Some(_) => std::str::from_utf8(&bytes).map_err(io::Error::other)?,
        None => continue,
      };
      let text = line.trim();
      transcript.push_str(text);
      transcript.push('\n');

      let response = self.answer(text)?;

      match response {
        Some(choice) => writer.write_all(&[choice])?,
        None => {}
      }
    }

    match serial.limit() {
      0 => Err(io::Error::other(
        "guest exhausted the serial transcript budget",
      )),
      _ => Ok(transcript),
    }
  }
}

fn rejected_for<T>(outcome: io::Result<T>, reason: &str) -> io::Result<()> {
  match outcome {
    Err(refusal) if refusal.to_string().lines().next() == Some(reason) => Ok(()),
    Err(other) => Err(other),
    Ok(_) => Err(io::Error::other(format!("expected rejection for {reason}"))),
  }
}

#[test]
fn serial_answers_are_scoped_to_the_current_guest_and_exact_prompt() -> io::Result<()> {
  let transcript = format!("booting\n{READ}\r\n{QUEUED}\r\n{SEND} unexpected\n{SEND}\r\n");

  for (boot, expected) in [(Boot::Connect, b"Rcy"), (Boot::Deny, b"Rcn")] {
    let mut replies = Vec::new();
    let _trace = boot.drive(Some(&mut replies), Some(transcript.as_bytes()))?;
    assert_eq!(replies, expected);
  }

  rejected_for(
    Boot::Publish.answer(SEND),
    "unexpected network request on initial save",
  )
}

#[test]
fn denial_excludes_both_network_processes_and_approval_requires_both() -> io::Result<()> {
  let reopened = [
    READ,
    QUEUED,
    "ring-3 block driver",
    REOPENED,
    SEND,
    "native session closed",
  ]
  .join("\n");
  let denied = format!("{reopened}\n{DENIED}");
  Boot::Deny.verify(&denied)?;
  let approved = format!("{reopened}\n{CONFIRMED}\n{FILESYSTEM}");
  Boot::Connect.verify(&format!("{approved}\n{PROTOCOL}\n{DRIVER}"))?;
  let missing_filesystem = format!("{reopened}\n{CONFIRMED}\n{PROTOCOL}\n{DRIVER}");
  rejected_for(
    Boot::Connect.verify(&missing_filesystem),
    &format!("Connect missed {FILESYSTEM}"),
  )?;

  for (present, missing) in [(PROTOCOL, DRIVER), (DRIVER, PROTOCOL)] {
    rejected_for(
      Boot::Deny.verify(&format!("{denied}\n{present}")),
      &format!("Deny unexpectedly reported {present}"),
    )?;
    rejected_for(
      Boot::Connect.verify(&format!("{approved}\n{present}")),
      &format!("Connect missed {missing}"),
    )?;
  }

  Ok(())
}

struct ScratchName(String);

impl ScratchName {
  fn new(attempt: u32) -> io::Result<Self> {
    let process = std::process::id();
    let name = format!("connected-session-{process}-{attempt}");
    console_core_effect::path::validate(&name)
      .map_err(|_| io::Error::other("invalid session directory name"))?;
    Ok(Self(name))
  }
}

impl AsRef<Path> for ScratchName {
  fn as_ref(&self) -> &Path {
    Path::new(&self.0)
  }
}

fn workspace() -> io::Result<PathBuf> {
  let base =
    option_env!("TMPDIR").ok_or_else(|| io::Error::other("set TMPDIR to a scratch directory"))?;

  for index in 0..32 {
    let name = ScratchName::new(index)?;
    let root = Path::new(&base).join(name);

    match LocalFiles::run(filesystem::create_private_directory(&root)) {
      Ok(()) => return Ok(root),
      Err(error) => match Equality::from(error.kind() == io::ErrorKind::AlreadyExists) {
        Equality::Equal => continue,
        Equality::Unequal => return Err(error),
      },
    }
  }

  Err(io::Error::other(
    "could not reserve a private session directory",
  ))
}

fn run(root: &Path, image: &Path) -> io::Result<()> {
  let partition = root.join("esp/EFI/BOOT");
  LocalFiles::run(filesystem::create_folders(&partition))?;
  let _installed = LocalFiles::run(filesystem::copy(image, partition.join("BOOTX64.EFI")))?;
  let disk = LocalFiles::run(filesystem::create_stage(&root.join("document.raw")))?;
  filesystem::write_all_at(0, b"CONS-IN1").run(&mut &disk)?;
  filesystem::set_file_length(1_048_576).run(&mut &disk)?;
  filesystem::sync_file().run(&mut &disk)?;
  drop(disk);

  for boot in [Boot::Publish, Boot::Connect, Boot::Deny] {
    boot.run(root)?;
  }

  Ok(())
}

#[test]
#[ignore = "requires CONSOLE_CONNECTED_EFI, QEMU, OVMF and a private writable TMPDIR"]
fn the_reopened_document_requires_permission_before_transmission() -> io::Result<()> {
  let image = option_env!("CONSOLE_CONNECTED_EFI")
    .ok_or_else(|| io::Error::other("set CONSOLE_CONNECTED_EFI to the prebuilt EFI image"))?;
  let root = workspace()?;
  let result = run(&root, Path::new(image));
  LocalFiles::run(filesystem::remove_folder_tree(&root))?;

  match LocalFiles::run(filesystem::link_metadata(&root)) {
    Err(error) => match Equality::from(error.kind() == io::ErrorKind::NotFound) {
      Equality::Equal => result,
      Equality::Unequal => Err(error),
    },
    Ok(_) => Err(io::Error::other(format!(
      "session directory remains at {root:?}"
    ))),
  }
}
