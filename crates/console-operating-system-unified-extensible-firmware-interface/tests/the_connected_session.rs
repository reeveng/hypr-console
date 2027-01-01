//! Set CONSOLE_CONNECTED_EFI to the prebuilt native-session + native-network
//! EFI image and TMPDIR to a scratch directory when invoking cargo test.
//! Run the ignored test on a Linux host with QEMU and OVMF.
//! Independent guests share only the disposable disk and boot image.

#![cfg(target_os = "linux")]

use console_core_computer_concepts::Equality;
use console_device_external_programs::ExternalCommand;
use console_device_external_programs::Program;
use console_operating_system_atomic_writes::{LocalFiles, filesystem};
use console_program_lifetime::{Effect, LocalChildren, let_go};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::Stdio;

const WRITE: &str = "console-kernel: editor requests Documents/report.txt write [w once, W until exit, E write Documents until exit, n deny]";
const READ: &str = "console-kernel: editor requests Documents/report.txt read [r once, R until exit, D read Documents until exit, n deny]";
const QUEUED: &str = "console-kernel: editor requests queued read [c continue, x revoke]";
const SEND: &str =
  "console-kernel: send reopened document to isolated QEMU gateway [y once, n deny]";
const COPY: &str = "console-kernel: save local copy during echo [s save, b save with stalled block driver, l save with stalled link driver, n skip]";
const SAVED: &str = "local copy flushed";
const RECOVERED: &str = "local copy reopened";
const BLOCK_TIMEOUT: &str = "local copy timed out";
const LINK_TIMEOUT: &str = "network transfer timed out without retry";
const FLUSHED: &str = "supervised storage flushed revision 1";
const REOPENED: &str = "supervised storage reopened revision 1";
const CONFIRMED: &str = "isolated network confirmed 8 document bytes";
const DENIED: &str = "network transfer denied";
const FILESYSTEM: &str = "filesystem ProcessId";
const PROTOCOL: &str = "ring-3 network protocol";
const DRIVER: &str = "ring-3 network driver";
const USAGE: &str = "console-kernel: document exchange ";
const ACTIVITY: &str = "console-kernel: Ethernet generation ";

#[derive(Debug, Clone, Copy)]
enum Boot {
  Publish,
  Connect,
  EchoOnly,
  StallBlock,
  StallLink,
  Deny,
}

impl Boot {
  fn answer(self, line: &str) -> io::Result<Option<u8>> {
    match (self, line) {
      (_, WRITE) => Ok(Some(b'W')),
      (Self::Publish, SEND) => Err(io::Error::other(
        "unexpected network request on initial save",
      )),
      (Self::Publish, _) => Ok(None),
      (_, READ) => Ok(Some(b'R')),
      (_, QUEUED) => Ok(Some(b'c')),
      _ => self.connected_answer(line),
    }
  }

  fn connected_answer(self, line: &str) -> io::Result<Option<u8>> {
    let (send, copy) = match self {
      Self::Publish => return Ok(None),
      Self::Deny => (b'n', None),
      Self::EchoOnly => (b'y', Some(b'n')),
      Self::Connect => (b'y', Some(b's')),
      Self::StallBlock => (b'y', Some(b'b')),
      Self::StallLink => (b'y', Some(b'l')),
    };

    match line {
      SEND => Ok(Some(send)),
      COPY => Ok(copy),
      _ => Ok(None),
    }
  }

  fn verify(self, transcript: &str) -> io::Result<()> {
    self.require(
      transcript,
      &["ring-3 block driver", "native session closed"],
    )?;

    match self {
      Self::Publish => {
        self.require(transcript, &[WRITE, FLUSHED])?;
        self.exclude(transcript, &[CONFIRMED, DENIED, PROTOCOL, DRIVER, COPY, ACTIVITY, USAGE])
      }
      Self::Deny => {
        self.require(transcript, &[READ, QUEUED, REOPENED, SEND, DENIED])?;
        self.exclude(transcript, &[CONFIRMED, PROTOCOL, DRIVER, COPY, ACTIVITY, USAGE])
      }
      Self::EchoOnly | Self::Connect | Self::StallBlock | Self::StallLink => {
        self.approved(transcript)
      }
    }
  }

  fn approved(self, transcript: &str) -> io::Result<()> {
    self.require(
      transcript,
      &[
        READ, QUEUED, REOPENED, SEND, FILESYSTEM, PROTOCOL, DRIVER, COPY,
      ],
    )?;
    self.exclude(transcript, &[DENIED])?;
    let (_, active) = transcript
      .split_once(COPY)
      .ok_or_else(|| io::Error::other("missing copy prompt"))?;
    self.verify_activity(active)?;

    match self {
      Self::EchoOnly => {
        self.require(active, &[CONFIRMED])?;
        self.exclude(
          active,
          &[
            FILESYSTEM,
            "block ProcessId",
            SAVED,
            RECOVERED,
            LINK_TIMEOUT,
            BLOCK_TIMEOUT,
          ],
        )
      }
      Self::Connect | Self::StallBlock | Self::StallLink => self.verify_overlap(active),
      Self::Publish | Self::Deny => Err(io::Error::other("unexpected approval")),
    }
  }

  fn verify_activity(self, active: &str) -> io::Result<()> {
    let (process, _) = identity(active, PROTOCOL)?;
    let receipt = format!("{USAGE}{process} sent 8 received 8 payload bytes");
    let mut records = active.lines().filter(|line| line.starts_with(USAGE));
    match (self, records.next(), records.next()) {
      (Self::StallLink, None, None) => {}
      (Self::Connect | Self::EchoOnly | Self::StallBlock, Some(line), None) if line == receipt => {}
      _ => return Err(io::Error::other(format!("incorrect network accounting\n{active}"))),
    }
    let mut links = active.lines().flat_map(|line| line.strip_prefix(ACTIVITY));
    let expected = match self {
      Self::StallLink => "submitted 0/0 completed 0/0 delivered 0/0 ",
      Self::EchoOnly | Self::Connect | Self::StallBlock => {
        "submitted 2/120 completed 2/120 delivered 2/"
      }
      Self::Publish | Self::Deny => return Err(io::Error::other("unexpected network activity")),
    };
    match (links.next(), links.next()) {
      (Some(line), None) if line.contains(expected) => Ok(()),
      _ => Err(io::Error::other(format!("{self:?} expected one link with {expected}\n{active}"))),
    }
  }

  fn require(self, transcript: &str, required: &[&str]) -> io::Result<()> {
    for text in required {
      transcript
        .split_once(*text)
        .ok_or_else(|| io::Error::other(format!("{self:?} missed {text}\n{transcript}")))?;
    }

    Ok(())
  }

  fn exclude(self, transcript: &str, forbidden: &[&str]) -> io::Result<()> {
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

  fn verify_overlap(self, active: &str) -> io::Result<()> {
    let mut processes = std::collections::BTreeSet::new();
    let mut roots = std::collections::BTreeSet::new();

    for role in [PROTOCOL, DRIVER, "block", "filesystem"] {
      let (process, root) = identity(active, role)?;
      let _process = processes.insert(process);
      let _root = roots.insert(root);
      self.progress(active, role, process)?;
    }

    match (processes.len(), roots.len()) {
      (4, 4) => self.outcomes(active),
      _ => Err(io::Error::other(format!(
        "shared process or page root\n{active}"
      ))),
    }
  }

  fn outcomes(self, active: &str) -> io::Result<()> {
    let (required, forbidden): (&[&str], &[&str]) = match self {
      Self::Connect => (
        &[CONFIRMED, RECOVERED],
        &[LINK_TIMEOUT, BLOCK_TIMEOUT, SAVED],
      ),
      Self::StallBlock => (&[BLOCK_TIMEOUT], &[LINK_TIMEOUT, SAVED, RECOVERED]),
      Self::StallLink => (&[LINK_TIMEOUT], &[BLOCK_TIMEOUT, CONFIRMED, RECOVERED]),
      Self::Publish | Self::Deny | Self::EchoOnly => {
        return Err(io::Error::other("unexpected copy"));
      }
    };
    self.require(active, required)?;
    self.exclude(active, forbidden)
  }

  fn progress(self, active: &str, role: &str, process: &str) -> io::Result<()> {
    let progress = match (self, role) {
      (Self::StallBlock, "block") => CONFIRMED,
      (Self::StallLink, DRIVER) => SAVED,
      _ => return Ok(()),
    };
    let invalid = || io::Error::other(format!("{self:?} missed independent progress\n{active}"));
    let preempted = format!("timer preempted {process} twice");
    let expired = format!("trap limit reached for {process}");
    let (_, running) = active.split_once(&preempted).ok_or_else(invalid)?;
    let (before_timeout, _) = running.split_once(&expired).ok_or_else(invalid)?;
    self.require(before_timeout, &[progress])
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
      Self::Connect | Self::EchoOnly | Self::StallLink | Self::StallBlock | Self::Deny => {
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

fn identity<'a>(active: &'a str, role: &str) -> io::Result<(&'a str, &'a str)> {
  let invalid = || io::Error::other(format!("missing identity for {role}\n{active}"));
  let prefix = format!("console-kernel: {role} ");
  let fields = active
    .lines()
    .find_map(|line| line.strip_prefix(&prefix))
    .ok_or_else(invalid)?;
  let (process, rest) = fields.split_once(" root 0x").ok_or_else(invalid)?;
  let (root, endpoint) = rest.split_once(" endpoint ").ok_or_else(invalid)?;
  process.strip_prefix("ProcessId(").ok_or_else(invalid)?;
  endpoint.split_once(" entry 0x").ok_or_else(invalid)?;
  Ok((process, root))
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
  let transcript =
    format!("booting\n{READ}\r\n{QUEUED}\r\n{SEND} unexpected\n{SEND}\r\n{COPY}\r\n");

  for (boot, expected) in [(Boot::Connect, b"Rcys".as_slice()), (Boot::Deny, b"Rcn")] {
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

  for boot in [
    Boot::Publish,
    Boot::EchoOnly,
    Boot::StallBlock,
    Boot::StallLink,
    Boot::Connect,
    Boot::Deny,
  ] {
    boot.run(root)?;
  }

  Ok(())
}

#[test]
#[ignore = "requires CONSOLE_CONNECTED_EFI, QEMU, OVMF and a private writable TMPDIR"]
fn an_approved_echo_and_a_local_save_survive_each_others_driver_stalls() -> io::Result<()> {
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
