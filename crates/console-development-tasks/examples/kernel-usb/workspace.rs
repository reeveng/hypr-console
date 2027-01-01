//! Exercise the actual installed image after Calculator exits, without a
//! fixture-only guest command or access to the private fields over serial.
use super::{
  CalculatorBoot, Failure, Monitor, Path, SHUTDOWN_TIMEOUT, expect_line, expect_visible,
  wait_for_escape_release,
};
use super::{Equality, Seat};
use console_operating_system_atomic_writes::{LocalFiles, whole_with_folders};
use console_core_iteration::Reject;
use console_core_number_conversion::index;

#[doc = "A standard single-member Unix ar archive split between two TFTP objects."]
const ARCHIVE: &str = include_str!("example.ar");

#[doc = "Share only the fixture directory inside QEMU's private working directory."]
pub(super) fn network(work: &Path, command: &mut std::process::Command) -> Result<(), Failure> {
  LocalFiles::run(whole_with_folders(&work.join("lan/fresh.bin"), b"ABCD"))?;
  let (first, last) = ARCHIVE
    .as_bytes()
    .split_first_chunk::<40>()
    .ok_or("short archive")?;
  LocalFiles::run(whole_with_folders(&work.join("lan/demo.001"), first))?;
  LocalFiles::run(whole_with_folders(&work.join("lan/demo.002"), last))?;
  command.current_dir(work);
  let Ok(()) = attach_adapter(command);
  Ok(())
}

#[doc = "Keep the same device layout for firmware preparation and launches with fixture files."]
pub(super) fn attach_adapter(
  command: &mut std::process::Command,
) -> Result<(), console_core_never::Never> {
  command.args([
    "-netdev",
    "user,id=lan,restrict=on,ipv6=off",
    "-netdev","hubport,id=private,hubid=0,netdev=lan",
    "-netdev","hubport,id=card,hubid=0",
    "-device",
    "virtio-net-pci,id=adapter,netdev=card,disable-modern=on,disable-legacy=off,mac=52:54:00:12:34:56,romfile=",
  ]);
  Ok(())
}

enum Shift {
  Press,
  Release,
}

#[derive(Clone, Copy)]
enum FixtureKey {
  First,
  Second,
}

struct TabNotices {
  closed: u32,
  shown: u32,
}

#[doc = "One ordered trace. A press waits for its own serial milestone. Visible always checks the framebuffer independently."]
enum Action<'a> {
  Press(&'a [&'a str], &'a str, u32),
  Next(&'a [&'a str], &'a str),
  Visible(&'a str),
  Count(&'a str, u32),
  Key(FixtureKey, &'a str, u32),
}

use Action::{Count, Key, Next, Press, Visible};

pub(super) fn exercise(seat: &mut Seat<'_>, check: super::Check) -> Result<(), Failure> {
  use super::Check;

  match check {
    Check::Appearance | Check::Panels | Check::Checkpoint(_) | Check::Accounts(_) => {
      seat.session_check(check)
    }
    Check::Awake(interval, exercise) => awake(seat, interval, exercise),
    Check::Replacement(stage) => replace(seat, stage),
    Check::Keyboard(_) | Check::Browser | Check::Calculator { .. } | Check::Launcher => {
      Err(Failure::from("expected a workspace check"))
    }
  }
}

impl Seat<'_> {
  fn shutdown(&mut self) -> Result<(), Failure> {
    let Ok(()) = wait_for_escape_release();
    self.monitor.send_keys(&["esc"])?;
    let status = super::wait_for_exit(self.guest)?;
    (status.code() == Some(65))
      .then_some(())
      .ok_or_else(|| Failure::from(format!("unexpected session exit {status}")))
  }

  pub(super) fn ready(&mut self) -> Result<(), Failure> {
    expect_line(
      self.guest,
      self.serial,
      "Console keyboard ready",
      1,
      super::MONITOR_TIMEOUT,
    )
  }

  fn session_check(&mut self, check: super::Check) -> Result<(), Failure> {
    use super::Check;

    match check {
      Check::Appearance => appearance(self),
      Check::Panels => panels(self),
      Check::Checkpoint(stage) => checkpoint(self, stage),
      Check::Accounts(mode) => accounts(self, mode),
      Check::Awake(..)
      | Check::Replacement(_)
      | Check::Keyboard(_)
      | Check::Browser
      | Check::Calculator { .. }
      | Check::Launcher => Err(Failure::from("expected a session check")),
    }
  }

  fn switch_during_save(&mut self) -> Result<(), Failure> {
    self.start_save()?;
    self.while_pending()?;
    self.retry()
  }

  fn trace(&mut self, actions: &[Action<'_>]) -> Result<(), Failure> {
    for action in actions {
      self.perform(action)?;
    }

    Ok(())
  }

  fn perform(&mut self, action: &Action<'_>) -> Result<(), Failure> {
    match *action {
      Press(keys, message, count) => self.press(keys, message, count),
      Next(keys, message) => self.press_next(keys, message),
      Visible(text) => self.visible(text),
      Count(message, count) => self.expect_count(message, count),
      Key(key, message, count) => self.token(key, message, count),
    }
  }

  fn press(&mut self, keys: &[&str], expected: &str, count: u32) -> Result<(), Failure> {
    let Ok(()) = wait_for_escape_release();
    self.monitor.send_keys(keys)?;
    expect_line(self.guest, self.serial, expected, count, SHUTDOWN_TIMEOUT)
  }

  fn visible(&mut self, text: &str) -> Result<(), Failure> {
    expect_visible(self.monitor, self.serial, text, 1)
  }

  fn start_save(&mut self) -> Result<(), Failure> {
    self.trace(&[
      Press(&["f2"], "Reader length 0", 1),
      Press(&["z"], "Reader length 1", 1),
      Press(&["f1"], "Editor length 0", 1),
    ])?;

    for (length, key) in (1..).zip(["d", "r", "a", "f", "t", "minus", "0", "1"]) {
      self.press(&[key], &format!("Editor length {length}"), 1)?;
    }

    self.trace(&[Visible("Editor [draft-01]"), Press(&["f4"], PROMPT, 1)])?;
    self.press(&["y"], WAITING, 1)
  }

  fn while_pending(&mut self) -> Result<(), Failure> {
    expect_line(
      self.guest,
      self.serial,
      "Worker preempted and resumed while Editor waited",
      1,
      SHUTDOWN_TIMEOUT,
    )?;
    self.trace(&[
      Visible("Reader [z]"),
      Press(&["shift", "b"], "Reader length 2", 1),
    ])?;

    for (length, key) in (3..).zip(["minus", "o", "n", "l", "y"]) {
      self.press(&[key], &format!("Reader length {length}"), 1)?;
    }

    self.trace(&[
      Press(&["down"], "Page 2 - Each field keeps its own input", 1),
      Visible("Reader [zB-only]"),
      Visible("Page 2 - Each field keeps its own input"),
      Press(&["f3"], "Reader access denied", 1),
      Visible("Reader access denied"),
    ])?;
    self.press(
      &["f8"],
      "Reopened storage. Late reply ignored. F1 to review retry",
      1,
    )
  }

  fn browser(&mut self) -> Result<(), Failure> {
    let opened = self.recover_renderer()?;
    self.reopen_tab(&opened)?;

    self.trace(&[
      Press(&["y"], "Editor length 10", 1),
      Visible("Editor [draft-01xy]"),
    ])?;
    println!("P0-04 renderer recovered at quota, reopened, and returned focus to unsaved work");
    Ok(())
  }

  fn recover_renderer(&mut self) -> Result<Vec<u8>, Failure> {
    self.press(&["x"], "Editor length 9", 1)?;
    let screen = self.serial.with_file_name(super::SCREENSHOT);
    let frames = self.open_and_scroll(&screen, "f5")?;
    self.verify_renderer_restart(&screen, &frames)?;
    self.close_tab(TabNotices {
      closed: 1,
      shown: 2,
    })?;
    Ok(frames.opened)
  }

  fn reopen_tab(&mut self, opened: &[u8]) -> Result<(), Failure> {
    let screen = self.serial.with_file_name(super::SCREENSHOT);
    self.press(&["f5"], "Native browser opened the local HTML page", 2)?;
    let reopened = self.monitor.capture(&screen)?;
    (reopened.as_slice() == opened)
      .then_some(())
      .ok_or("reopened tab differs")?;
    self.close_tab(TabNotices {
      closed: 2,
      shown: 3,
    })
  }

  fn network(&mut self) -> Result<(), Failure> {
    self.trace(&[
      Press(&["f6"], "Network token 41424344", 1),
      Visible("Network token 41424344"),
    ])?;
    self
      .monitor
      .execute("set_link", serde_json::json!({"name":"adapter","up":false}))?;
    self.reconnect()
  }

  fn reconnect(&mut self) -> Result<(), Failure> {
    self.offline_edit()?;
    let path = self.serial.with_file_name("lan").join("fresh.bin");
    LocalFiles::run(whole_with_folders(&path, b"EFGH"))?;
    self
      .monitor
      .execute("set_link", serde_json::json!({"name":"adapter","up":true}))?;
    self.trace(&[
      Press(&["f6"], "Network token 45464748", 1),
      Visible("Network token 45464748"),
      Visible("Editor [draft-01xyz]"),
      Count("Resolved console.test", 2),
    ])?;
    println!(
      "A2 Ethernet resolved console.test twice and fetched changed bytes after a link outage with unsaved edits"
    );
    Ok(())
  }

  fn offline_edit(&mut self) -> Result<(), Failure> {
    self.trace(&[
      Press(&["f6"], "Network offline Timeout", 1),
      Visible("Network offline Timeout"),
      Next(&["f5"], "Native browser opened the local HTML page"),
      Next(&["down"], "Native browser scrolled"),
    ])?;
    let closed = self.next_notice("Browser grants and charges released")?;
    self.trace(&[
      Next(&["esc"], "Editor length 10"),
      Count("Browser grants and charges released", closed),
      Visible("Editor [draft-01xy]"),
      Press(&["z"], "Editor length 11", 1),
      Visible("Editor [draft-01xyz]"),
    ])?;
    Ok(())
  }

  fn unplug(&mut self) -> Result<(), Failure> {
    let Ok(()) = wait_for_escape_release();
    self.type_with_shift()?;
    self.replace_keyboard()?;
    self.trace(&[
      Press(&["a"], "Editor length 13", 1),
      Visible("Editor [draft-01xyzAa]"),
    ])?;
    println!("P1-04 unplugged USB keyboard with Shift held and resumed on a replacement");
    Ok(())
  }

  fn type_with_shift(&mut self) -> Result<(), Failure> {
    self.modifier(Shift::Press)?;
    self.trace(&[
      Press(&["a"], "Editor length 12", 1),
      Visible("Editor [draft-01xyzA]"),
    ])?;
    Ok(())
  }

  fn replace_keyboard(&mut self) -> Result<(), Failure> {
    let attached = self.next_notice("USB keyboard reconnected")?;
    self.remove_keyboard()?;
    self.modifier(Shift::Release)?;
    self.attach_keyboard(attached)?;
    Ok(())
  }

  fn remove_keyboard(&mut self) -> Result<(), Failure> {
    let retired = self.next_notice("USB keyboard retired")?;

    self
      .monitor
      .execute("device_del", serde_json::json!({"id":"keyboard"}))?;
    expect_line(
      self.guest,
      self.serial,
      "USB keyboard retired",
      retired,
      SHUTDOWN_TIMEOUT,
    )?;
    Ok(())
  }

  fn attach_keyboard(&mut self, attached: u32) -> Result<(), Failure> {
    self.monitor.execute(
      "device_add",
      serde_json::json!({
        "driver":"usb-kbd","bus":"xhci.0","id":"replacement"
      }),
    )?;
    expect_line(
      self.guest,
      self.serial,
      "USB keyboard reconnected",
      attached,
      SHUTDOWN_TIMEOUT,
    )
  }

  fn permissions(&mut self) -> Result<(), Failure> {
    const REVIEW: &str = "Allow Reader to read draft once? Y or N";
    const QUEUED: &str = "Read queued. Enter delivers, X revokes";
    self.trace(&[
      Next(&["f2"], "Reader length 7"),
      Press(&["f3"], REVIEW, 1),
      Press(&["n"], "Reader access denied", 2),
    ])?;
    super::expect_visible(self.monitor, self.serial, "Document [draft-01]", 0)?;
    self.trace(&[
      Press(&["f3"], REVIEW, 2),
      Press(&["y"], QUEUED, 1),
      Press(&["ret"], "Reader opened revision 1", 1),
      Visible("Document [draft-01]"),
      Press(&["ret"], "Reader stale request denied", 1),
      Press(&["f4"], "Reader write denied", 1),
      Press(&["f3"], REVIEW, 3),
      Press(&["y"], QUEUED, 2),
      Press(&["x"], "Reader grant revoked", 1),
      Press(&["f8"], "Reopened storage. Reader grants cleared", 1),
      Press(&["ret"], "Reader stale request denied", 2),
      Visible("Document [draft-01]"),
      Count("Reader opened revision 1", 1),
      Press(&["f1"], "Editor length 13", 2),
      Visible("Editor [draft-01xyzAa]"),
    ])?;
    println!(
      "P0-05 denied, granted once, blocked write, revoked queued read and rejected replay"
    );
    Ok(())
  }

  fn press_next(&mut self, keys: &[&str], message: &str) -> Result<(), Failure> {
    let next = self.next_notice(message)?;
    self.press(keys, message, next)
  }

  fn expect_count(&self, message: &str, count: u32) -> Result<(), Failure> {
    let line = format!("console-kernel: {message}");
    let observed = super::serial_occurrences(self.serial, line.as_bytes())?;
    (observed == count).then_some(()).ok_or_else(|| {
      Failure::from(format!(
        "expected {count} occurrences of {message}, saw {observed}"
      ))
    })
  }

  fn next_notice(&self, message: &str) -> Result<u32, Failure> {
    let line = format!("console-kernel: {message}");
    let occurrences = super::serial_occurrences(self.serial, line.as_bytes())?;
    occurrences
      .checked_add(1)
      .ok_or_else(|| Failure::from("serial count overflow"))
  }

  fn modifier(&mut self, edge: Shift) -> Result<(), Failure> {
    let down = matches!(edge, Shift::Press);
    self.monitor.execute(
      "input-send-event",
      serde_json::json!({
        "events":[{"type":"key","data":{"key":{"type":"qcode","data":"shift"},"down":down}}]
      }),
    )
  }

  fn close_tab(&mut self, TabNotices { closed, shown }: TabNotices) -> Result<(), Failure> {
    self.press(&["esc"], "Browser grants and charges released", closed)?;
    expect_line(
      self.guest,
      self.serial,
      "Editor length 9",
      shown,
      SHUTDOWN_TIMEOUT,
    )?;
    self.visible("Editor [draft-01x]")
  }

  fn retry(&mut self) -> Result<(), Failure> {
    self.trace(&[
      Press(&["f1"], PROMPT, 2),
      Visible("Editor [draft-01]"),
      Press(&["y"], WAITING, 2),
      Visible("Reader [zB-only]"),
      Visible("Page 2 - Each field keeps its own input"),
      Press(&["f1"], "Saved revision 1 (Recovered)", 1),
      Visible("Saved revision 1 (Recovered)"),
    ])?;
    self.visible("Editor [draft-01]")
  }

  fn verify_workspace(&mut self, boot: CalculatorBoot) -> Result<(), Failure> {
    match boot {
      CalculatorBoot::Save => {
        self.save_workspace()?;
        self.place_workspace()
      }
      CalculatorBoot::Reopen => self.restore_workspace(),
    }
  }

  fn save_workspace(&mut self) -> Result<(), Failure> {
    self.switch_during_save()?;
    self.browser()?;
    self.network()?;
    self.unplug()?;
    self.permissions()?;
    Ok(())
  }

  fn place_workspace(&mut self) -> Result<(), Failure> {
    self.trace(&[
      Next(&["pgup"], "Editor length 13"),
      Visible("Workspace Second"),
      Count("Storage fault reaped. Replacement has fresh authority", 2),
    ])?;
    println!(
      "A1 installed views switched with reply pending, scrolled, denied read and retried once"
    );
    Ok(())
  }

  fn restore_workspace(&mut self) -> Result<(), Failure> {
    self.trace(&[
      Press(&["q"], "Reopened workspace layout", 1),
      Visible("Workspace Second"),
      Visible("Editor []"),
      Count("Editor length 0", 1),
      Press(&["f3"], "Opened revision 1", 1),
      Visible("Editor [draft-01]"),
      Press(&["pgdn"], "Reader length 0", 1),
      Visible("Workspace First"),
      Visible("Page 2 - Each field keeps its own input"),
      Press(&["f3"], "Allow Reader to read draft once? Y or N", 1),
      Press(&["y"], "Read queued. Enter delivers, X revokes", 1),
      Press(&["ret"], "Reader opened revision 1", 1),
      Visible("Document [draft-01]"),
    ])?;
    println!("A1 fresh reader reopened the exact draft at revision 1");
    Ok(())
  }

  fn checkpoint_layout(&mut self, boot: CalculatorBoot) -> Result<(), Failure> {
    self.press(&["esc"], "Console launcher", 3)?;
    let child = "Child 3 started. Press F7 to continue";
    let finished = "Child joined Completed. Pipe closed";
    self.trace(&[Count(child, 0), Press(&["f7"], child, 1)])?;

    self.retry_layout(boot)?;

    self.trace(&[
      Press(&["f7"], finished, 1),
      Count(child, 1),
      Count(finished, 1),
    ])
  }

  fn retry_layout(&mut self, boot: CalculatorBoot) -> Result<(), Failure> {
    match boot {
      CalculatorBoot::Save => self.press(&["w"], "Workspace layout saved", 1)?,
      CalculatorBoot::Reopen => {
        self.trace(&[
          Press(&["q"], "Workspace already live", 1),
          Count("Reopened workspace layout", 1),
          Count("Editor length 0", 1),
          Count("Reader length 0", 1),
        ])?;
        println!(
          "A2 cold layout restored both positions and scroll without command replay or duplicate views"
        );
      }
    }

    Ok(())
  }
}

const PROMPT: &str = "Allow Editor to write draft once? Y or N";
const WAITING: &str = "Editor awaiting reply. F1: Deliver | F8: Reopen storage";

pub(super) fn verify(seat: &mut Seat<'_>, boot: CalculatorBoot) -> Result<(), Failure> {
  seat.verify_workspace(boot)?;

  seat.checkpoint_layout(boot)?;
  seat.files(boot)
}

#[doc = "Inject ENOSPC only for the next document and application sectors. Leave the boot partition and previous revision untouched."]
pub(super) const FULL_DISK: &str = concat!(
  "if=none,id=preview,format=raw,file.driver=blkdebug,file.image.driver=file,",
  "file.image.filename=session.img,file.inject-error.0.event=write_aio,",
  "file.inject-error.0.iotype=write,file.inject-error.0.errno=28,file.inject-error.0.sector=10,",
  "file.inject-error.0.once=on,file.inject-error.1.event=write_aio,",
  "file.inject-error.1.iotype=write,file.inject-error.1.errno=28,file.inject-error.1.sector=24,",
  "file.inject-error.1.once=on,werror=report"
);

#[derive(Clone, Copy, Debug)]
pub(super) enum Stage {
  Full,
  Published,
  Reopened,
}

fn replace(seat: &mut Seat<'_>, stage: Stage) -> Result<(), Failure> {
  seat.ready()?;

  seat.packages(stage)?;
  seat.press(&["f1"], "Editor length 0", 1)?;

  seat.replace_document(stage)?;

  println!("P0-03 replacement checkpoint {stage:?}");
  Ok(())
}

const PROBE_V2: &str = "P: Probe v2 | X: Close | R: Remove";
const INSTALL: &str = "I: Install Probe";

impl Seat<'_> {
  fn packages(&mut self, stage: Stage) -> Result<(), Failure> {
    match stage {
      Stage::Full => self.failed_upgrade(),
      Stage::Published => {
        self.upgrade_probe(&["l"], PROBE_V2)?;
        self.remove_updated_probe()
      }
      Stage::Reopened => self.trace(&[
        Press(&["l"], INSTALL, 1),
        Press(&["p"], "Probe not installed", 1),
        Visible(INSTALL),
      ]),
    }
  }

  fn failed_upgrade(&mut self) -> Result<(), Failure> {
    self.upgrade_probe(&["i"], "Package change unconfirmed. Reopen the list")?;
    self.trace(&[
      Press(&["p"], "Probe running v1", 3),
      Press(&["x"], "Probe closed", 2),
    ])?;
    println!("P1-08 full disk left the old package runnable");
    Ok(())
  }

  fn upgrade_probe(&mut self, keys: &[&str], expected: &str) -> Result<(), Failure> {
    const V1: &str = "P: Probe v1 | U: Update | X: Close | R: Remove";
    self.trace(&[
      Press(keys, V1, 1),
      Visible(V1),
      Press(&["p"], "Probe running v1", 1),
      Press(&["u"], expected, 1),
      Press(&["p"], "Probe running v1", 2),
      Press(&["x"], "Probe closed", 1),
    ])
  }

  fn remove_updated_probe(&mut self) -> Result<(), Failure> {
    self.trace(&[
      Press(&["p"], "Probe running v2", 1),
      Visible("Probe running v2"),
      Press(&["x"], "Probe closed", 2),
      Press(&["r"], INSTALL, 1),
    ])?;
    super::expect_visible(self.monitor, self.serial, PROBE_V2, 0)?;
    println!("P1-08 live app kept v1, relaunched v2 and removed the entry");
    Ok(())
  }

  fn interrupt(&mut self, stage: Stage) -> Result<(), Failure> {
    match stage {
      Stage::Full => {
        self.trace(&[
          Press(
            &["f1"],
            "Workspace: the configuration replacement could not be confirmed. Input retained.",
            1,
          ),
          Visible("Editor [draft-02]"),
          Press(&["f4"], PROMPT, 2),
        ])?;
      }
      Stage::Published => self.visible(WAITING)?,
      Stage::Reopened => return Err(Failure::from("unexpected guest termination")),
    }

    self.kill_test_guest()
  }

  fn replace_document(&mut self, stage: Stage) -> Result<(), Failure> {
    match stage {
      Stage::Full | Stage::Published => {
        self.start_replacement()?;
        self.interrupt(stage)
      }
      Stage::Reopened => {
        self.trace(&[
          Press(&["f3"], "Opened revision 2", 1),
          Visible("Editor [draft-02]"),
          Press(&["esc"], "Console launcher", 2),
        ])?;
        self.shutdown()
      }
    }
  }

  fn start_replacement(&mut self) -> Result<(), Failure> {
    self.trace(&[
      Press(&["f3"], "Opened revision 1", 1),
      Visible("Editor [draft-01]"),
      Press(&["backspace"], "Editor length 7", 1),
      Press(&["2"], "Editor length 8", 2),
      Visible("Editor [draft-02]"),
      Press(&["f4"], PROMPT, 1),
      Press(&["y"], WAITING, 1),
    ])
  }

  fn kill_test_guest(&mut self) -> Result<(), Failure> {
    let status = super::LiveClock::run(self.guest.kill_and_wait(SHUTDOWN_TIMEOUT))?;
    status
      .code()
      .is_none()
      .then_some(())
      .ok_or_else(|| Failure::from("expected interrupted QEMU"))
  }
}

#[derive(Clone, Copy)]
pub(super) enum Interval {
  Active,
  Reboot,
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Exercise {
  Awake,
  Cycles,
  LongRun,
}

fn awake(seat: &mut Seat<'_>, interval: Interval, exercise: Exercise) -> Result<(), Failure> {
  seat.ready()?;

  seat.trace(&[
    Key(FixtureKey::First, "Console launcher", 1),
    Press(&["f1"], "Editor length 0", 1),
  ])?;

  seat.finish_interval(interval, exercise)?;

  seat.press_next(&["f12"], SIGN_IN)?;
  seat.shutdown()
}

struct Revision<'a> {
  number: u32,
  key: &'a str,
  text: &'a str,
}

impl Seat<'_> {
  fn exercise_interval(&mut self, exercise: Exercise, revision: u32) -> Result<(), Failure> {
    use super::{Clock, Duration, LiveClock};

    match exercise {
      Exercise::Awake | Exercise::LongRun => {
        let Ok(()) =
          LiveClock::run(|clock: &mut LiveClock| clock.pause(Duration::from_secs(187)));
      }
      Exercise::Cycles => {}
    }

    match exercise {
      Exercise::Cycles | Exercise::LongRun => self.sleep_cycle(revision),
      Exercise::Awake => Ok(()),
    }
  }

  #[doc = "Leave both buffers live through every idle interval without pausing or resetting the VM."]
  fn ten_saves(&mut self, exercise: Exercise) -> Result<(), Failure> {
    let mut text = String::new();

    for (revision, key) in (1_u32..).zip(["a", "b", "c", "d", "e", "f", "g", "h", "i", "j"]) {
      self.press(&[key], &format!("Editor length {revision}"), 1)?;
      text.push_str(key);
      self.exercise_interval(exercise, revision)?;
      self.visible(&format!("Editor [{text}]"))?;
      self.retry_revision(Revision {
        number: revision,
        key,
        text: &text,
      })?;
      println!("{exercise:?} session confirmed revision {revision}");
    }

    self.confirm_tenth_save(exercise)
  }

  fn retry_revision(
    &mut self,
    Revision {
      number: revision,
      key,
      text,
    }: Revision<'_>,
  ) -> Result<(), Failure> {
    let retry = revision.checked_mul(2).ok_or("retry count overflow")?;
    let prompt = retry.checked_sub(1).ok_or("missing first prompt")?;
    self.trace(&[
      Press(&["f4"], PROMPT, prompt),
      Press(&["y"], WAITING, prompt),
      Press(&[key], &format!("Reader length {revision}"), 1),
      Visible(&format!("Reader [{text}]")),
      Press(
        &["f8"],
        "Reopened storage. Late reply ignored. F1 to review retry",
        revision,
      ),
    ])?;

    self.trace(&[
      Press(&["f1"], PROMPT, retry),
      Press(&["y"], WAITING, retry),
      Press(
        &["f1"],
        &format!("Saved revision {revision} (Recovered)"),
        1,
      ),
      Visible(&format!("Editor [{text}]")),
    ])?;
    Ok(())
  }

  fn confirm_tenth_save(&mut self, exercise: Exercise) -> Result<(), Failure> {
    self.trace(&[
      Press(&["k"], "Editor length 11", 1),
      Visible("Editor [abcdefghijk]"),
    ])?;

    match exercise {
      Exercise::Awake | Exercise::LongRun => {
        println!("P0-02 {exercise:?} accepted fresh input past minute 31")
      }
      Exercise::Cycles => println!("A1/A2 ten suspend and interrupted-save cycles completed"),
    }

    Ok(())
  }

  fn finish_interval(&mut self, interval: Interval, exercise: Exercise) -> Result<(), Failure> {
    match interval {
      Interval::Active => {
        self.ten_saves(exercise)?;
        self.isolate_second_user()?;
      }
      Interval::Reboot => {
        self.trace(&[
          Press(&["f3"], "Opened revision 10", 1),
          Visible("Editor [abcdefghij]"),
        ])?;
        println!("Cold boot reopened revision 10 without replaying unsaved input");
      }
    }

    Ok(())
  }

  fn isolate_second_user(&mut self) -> Result<(), Failure> {
    self.trace(&[
      Next(&["home"], "Copied text. Tab dismisses"),
      Next(&["f12"], SIGN_IN),
    ])?;
    let next = self.next_notice("Console launcher")?;
    self.trace(&[
      Key(FixtureKey::Second, "Console launcher", next),
      Next(&["f1"], "Editor length 0"),
      Next(&["end"], "Clipboard empty"),
      Next(&["f3"], "No saved draft"),
      Visible("Editor []"),
      Next(&["f2"], "Reader length 0"),
      Visible("Reader []"),
    ])?;
    println!(
      "Deliberate sign-out left no fields, clipboard or saved draft for the second account"
    );
    Ok(())
  }
}

const SIGN_IN: &str = "Sign in with your key and press Enter. Esc exits.";
const SUSPENDED: &str = "Suspended to idle. Power button to wake";
const LOCKED: &str = "Locked. Enter your key and press Enter.";

#[derive(Clone, Copy)]
pub(super) enum Accounts {
  Trace,
  Recovery,
}

fn accounts(seat: &mut Seat<'_>, mode: Accounts) -> Result<(), Failure> {
  seat.ready()?;

  seat.visible(SIGN_IN)?;

  match mode {
    Accounts::Recovery => return seat.reopen_homes(),
    Accounts::Trace => {}
  }

  seat.account_session()?;
  println!("P0-02 second account started with empty fields and no access to the first draft");
  Ok(())
}

impl Seat<'_> {
  fn reopen_homes(&mut self) -> Result<(), Failure> {
    for (key, text) in [
      (FixtureKey::First, "Editor [alpha]"),
      (FixtureKey::Second, "Editor [bravo]"),
    ] {
      let next = self.next_notice("Console launcher")?;
      self.trace(&[
        Key(key, "Console launcher", next),
        Next(&["f1"], "Editor length 0"),
        Visible("Editor []"),
        Next(&["f3"], "Opened revision 1"),
        Visible(text),
        Next(&["f12"], SIGN_IN),
        Visible(SIGN_IN),
      ])?;
    }

    self.shutdown()?;
    println!("P0-07 each account reopened its own draft and signed out");
    Ok(())
  }

  fn account_session(&mut self) -> Result<(), Failure> {
    self.start_children()?;
    self.resume_children()?;
    self.switch_accounts()?;
    self.shutdown()
  }

  fn start_children(&mut self) -> Result<(), Failure> {
    self.trace(&[
      Key(FixtureKey::First, "Console launcher", 1),
      Press(&["f10"], "Child blocked on full pipe. F10 cancels", 1),
      Press(&["f10"], "Child joined Cancelled. Pipe closed", 1),
      Press(&["f11"], "Child joined Failed. Pipe closed", 1),
      Press(&["f7"], "Child 3 started. Press F7 to continue", 1),
      Visible("Child 3 started. Press F7 to continue"),
      Press(&["f6"], "Network token 41424344", 1),
    ])?;
    self.switch_during_save()?;
    self.press(&["x"], "Editor length 9", 1)?;
    self.lock_browser()?;
    Ok(())
  }

  fn resume_children(&mut self) -> Result<(), Failure> {
    self.trace(&[
      Press(&["f7"], "Child joined Completed. Pipe closed", 1),
      Visible("Child joined Completed. Pipe closed"),
    ])?;
    self.verify_child_counts()?;
    self.press(&["y"], "Editor length 10", 1)?;
    self.reconnect()?;
    self.desktop()?;
    Ok(())
  }

  fn switch_accounts(&mut self) -> Result<(), Failure> {
    self.trace(&[
      Press(&["f12"], SIGN_IN, 2),
      Visible(SIGN_IN),
      Key(FixtureKey::Second, "Console launcher", 2),
      Press(&["f1"], "Editor length 0", 2),
      Next(&["end"], "Clipboard empty"),
      Next(&["delete"], "No screenshot available"),
      Press(&["f3"], "No saved draft", 1),
      Visible("Editor []"),
      Press(&["f2"], "Reader length 0", 2),
      Visible("Reader []"),
      Press(&["f12"], SIGN_IN, 3),
      Key(FixtureKey::First, "Console launcher", 3),
    ])?;
    self.calendar()?;
    self.lock_calculator()?;
    self.trace(&[
      Press(&["f1"], "Editor length 0", 3),
      Press(&["f3"], "Opened revision 1", 1),
      Visible("Editor [draft-01]"),
      Press(&["f12"], SIGN_IN, 4),
    ])?;
    Ok(())
  }

  fn lock_calculator(&mut self) -> Result<(), Failure> {
    self.trace(&[
      Next(&["c"], "Number format: decimal"),
      Next(&["7"], "Calculator input updated"),
      Next(&["8"], "Calculator input updated"),
      Visible("78"),
      Next(&["f9"], LOCKED),
      Visible(LOCKED),
    ])?;
    expect_visible(self.monitor, self.serial, "78", 0)?;
    let restored = self.next_notice("Calculator input updated")?;
    self.trace(&[
      Key(FixtureKey::First, "Calculator input updated", restored),
      Visible("78"),
      Count("78", 0),
      Next(&["esc"], "Console launcher"),
    ])
  }

  #[doc = "Type only the two disposable test keys."]
  fn token(&mut self, key: FixtureKey, expected: &str, count: u32) -> Result<(), Failure> {
    use super::{Clock, Duration, LiveClock};
    let digit = match key {
      FixtureKey::First => "a",
      FixtureKey::Second => "b",
    };

    for _ in 0..32 {
      let Ok(()) = LiveClock::run(|clock: &mut LiveClock| clock.pause(Duration::from_millis(95)));
      self.monitor.send_keys(&[digit])?;
    }

    self.press(&["ret"], expected, count)
  }

  fn calendar(&mut self) -> Result<(), Failure> {
    self.trace(&[
      Press(&["k"], "Test calendar UTC 2024-02-28", 1),
      Press(&["t"], "Timer in six seconds. Alarm one day later", 1),
      Press(&["d"], "Test calendar UTC 2024-02-29", 1),
    ])?;
    self.wait_for_alarm()?;
    self.check_reminders()?;

    println!(
      "P1-07 civil date advanced independently, timer and alarm delivered once after suspend-to-idle"
    );
    Ok(())
  }

  fn wait_for_alarm(&mut self) -> Result<(), Failure> {
    use super::{Clock, Duration, LiveClock};
    self.power(SUSPENDED)?;

    for line in ["Relative timer expired", "Calendar reminder due"] {
      self.expect_count(line, 0)?;
    }

    let Ok(()) = LiveClock::run(|clock: &mut LiveClock| clock.pause(Duration::from_secs(7)));
    self.power(LOCKED)?;
    Ok(())
  }

  fn check_reminders(&mut self) -> Result<(), Failure> {
    self.trace(&[
      Key(FixtureKey::First, "Console launcher", 4),
      Press(&["k"], "Calendar reminder due", 1),
      Visible("Relative timer expired"),
      Visible("Calendar reminder due"),
      Press(&["k"], "Test calendar UTC 2024-02-29", 3),
    ])?;
    super::expect_visible(self.monitor, self.serial, "Test calendar UTC 2024-02-29", 2)?;

    for line in ["Relative timer expired", "Calendar reminder due"] {
      self.expect_count(line, 1)?;
    }

    Ok(())
  }

  fn desktop(&mut self) -> Result<(), Failure> {
    self.trace(&[
      Press(&["ret"], "Editor length 12", 1),
      Press(&["pgup"], "Editor length 12", 2),
      Visible("Workspace Second"),
      Press(&["q"], "Editor length 13", 1),
      Next(&["home"], "Copied text. Tab dismisses"),
      Visible("Copied text. Tab dismisses"),
      Press(&["tab"], "Notification dismissed", 1),
    ])?;
    super::expect_visible(self.monitor, self.serial, "Copied text. Tab dismisses", 0)?;
    self.trace(&[
      Press(&["tab"], "Notification dismissed", 1),
      Next(&["pgdn"], "Reader length 7"),
      Visible("Workspace First"),
      Visible("Reader [zB-only]"),
      Press(&["end"], "Reader length 20", 1),
      Visible("Reader [zB-onlydraft-01xyz\nq]"),
      Count("Notification dismissed", 1),
    ])?;
    self.verify_screenshot()?;
    println!(
      "P1-02 moved focus, pasted two lines, dismissed once and verified every screenshot pixel"
    );
    Ok(())
  }

  fn verify_screenshot(&mut self) -> Result<(), Failure> {
    let screen = self.serial.with_file_name(super::SCREENSHOT);
    let expected = self.monitor.capture(&screen)?;
    self.trace(&[
      Next(&["insert"], "Screenshot saved. Delete previews"),
      Next(&["pgdn"], "Editor length 13"),
      Visible("Workspace Second"),
      Visible("Editor [draft-01xyz"),
      Press(&["delete"], "Screenshot displayed", 1),
    ])?;
    let actual = self.monitor.capture(&screen)?;
    (actual == expected)
      .then_some(())
      .ok_or("screenshot differs from visible workspace")?;
    Ok(())
  }

  fn verify_child_counts(&self) -> Result<(), Failure> {
    for expected in [
      "Child 3 started. Press F7 to continue",
      "Child joined Cancelled. Pipe closed",
      "Child joined Failed. Pipe closed",
      "Child joined Completed. Pipe closed",
    ] {
      self.expect_count(expected, 1)?;
    }

    println!("P0-08 joined cancellation, fault and completion once across lock and unlock");
    Ok(())
  }

  fn power(&mut self, expected: &str) -> Result<(), Failure> {
    let next = self.next_notice(expected)?;
    self
      .monitor
      .execute("system_powerdown", serde_json::json!({}))?;
    expect_line(self.guest, self.serial, expected, next, SHUTDOWN_TIMEOUT)?;
    self.visible(expected)
  }

  fn lock_browser(&mut self) -> Result<(), Failure> {
    self.resume_edited_form()?;
    self.verify_transfers_cleared()?;
    self.copy_and_capture()?;
    self.lock_editor()?;
    self.verify_transfers_cleared()
  }

  fn resume_edited_form(&mut self) -> Result<(), Failure> {
    self.copy_and_capture()?;
    let edited = self.edited_form()?;
    self.suspend_offline()?;
    self.verify_form_focus(&edited)?;
    self.replace_form()
  }

  fn copy_and_capture(&mut self) -> Result<(), Failure> {
    self.trace(&[
      Next(&["home"], "Copied text. Tab dismisses"),
      Next(&["insert"], "Screenshot saved. Delete previews"),
    ])
  }

  fn verify_transfers_cleared(&mut self) -> Result<(), Failure> {
    self.trace(&[
      Next(&["end"], "Clipboard empty"),
      Next(&["delete"], "No screenshot available"),
      Visible("Editor [draft-01x]"),
    ])
  }

  fn edited_form(&mut self) -> Result<Vec<u8>, Failure> {
    let screen = self.serial.with_file_name(super::SCREENSHOT);
    let frames = self.open_and_scroll(&screen, "f5")?;

    self.type_form()?;

    let edited = self.monitor.capture(&screen)?;
    (edited != frames.scrolled)
      .then_some(())
      .ok_or("form did not update")?;
    check_form(&edited, b"Tab [fox_]")?;
    Ok(edited)
  }

  fn type_form(&mut self) -> Result<(), Failure> {
    for key in ["tab", "f", "o", "x"] {
      self.press_next(&[key], "Browser field repainted")?;
    }

    Ok(())
  }

  fn suspend_offline(&mut self) -> Result<(), Failure> {
    self.power(SUSPENDED)?;
    self
      .monitor
      .execute("set_link", serde_json::json!({"name":"adapter","up":false}))?;
    self.press(&["x"], SUSPENDED, 1)?;
    self.power(LOCKED)?;
    self.trace(&[
      Press(&["x"], LOCKED, 1),
      Key(FixtureKey::Second, "Key refused", 1),
      Visible("Key refused"),
      Key(FixtureKey::First, "Native browser scrolled", 2),
    ])?;
    Ok(())
  }

  fn verify_form_focus(&mut self, edited: &[u8]) -> Result<(), Failure> {
    let screen = self.serial.with_file_name(super::SCREENSHOT);
    let unlocked = self.monitor.capture(&screen)?;
    (unlocked.as_slice() == edited)
      .then_some(())
      .ok_or("lost viewport or form on unlock")?;
    self.press_next(&["r"], "Browser field repainted")?;
    let typed = self.monitor.capture(&screen)?;
    check_form(&typed, b"Tab [foxr_]")?;
    Ok(())
  }

  fn replace_form(&mut self) -> Result<(), Failure> {
    let screen = self.serial.with_file_name(super::SCREENSHOT);
    self.trace(&[
      Next(&["backspace"], "Browser field repainted"),
      Next(&["tab"], "Browser field repainted"),
      Next(&["r"], "Native browser replaced the faulted renderer"),
    ])?;
    let replaced = self.monitor.capture(&screen)?;
    check_form(&replaced, b"Tab [fox]")?;
    println!(
      "A2 recovered focused HTML input and exact pixels across suspend and renderer replacement"
    );
    self.close_tab(TabNotices {
      closed: 1,
      shown: 2,
    })
  }

  fn lock_editor(&mut self) -> Result<(), Failure> {
    self.trace(&[Press(&["f9"], LOCKED, 2), Visible(LOCKED)])?;
    super::expect_visible(self.monitor, self.serial, "Editor [draft-01x]", 0)?;
    self.trace(&[
      Press(&["z"], LOCKED, 2),
      Press(&["ret"], "Key refused", 2),
      Key(FixtureKey::First, "Editor length 9", 3),
      Visible("Editor [draft-01x]"),
    ])?;
    println!(
      "A2 lock preserved viewport and draft, refused the other key and discarded locked input"
    );
    Ok(())
  }
}

const START_DOWNLOAD: &str = "Received first part. B: Continue";
const DIRECTORY_READY: &str = "Directory ready";
const ARCHIVED: &str = "File home/download.a (80 bytes)";
const MOVED: &str = "File work/café.txt (12 bytes)";
const RENAMED: &str = "File home/été.txt (12 bytes)";

impl Seat<'_> {
  fn files(&mut self, boot: CalculatorBoot) -> Result<(), Failure> {
    match boot {
      CalculatorBoot::Save => {
        self.interrupt_download()?;
        self.retry_download()?;
        self.organize_files()
      }
      CalculatorBoot::Reopen => self.reopened_files(),
    }
  }

  fn interrupt_download(&mut self) -> Result<(), Failure> {
    self.press(&["b"], START_DOWNLOAD, 1)?;
    self
      .monitor
      .execute("set_link", serde_json::json!({"name":"adapter","up":false}))?;
    self.trace(&[
      Press(&["b"], "Transfer interrupted. V: List | B: Restart", 1),
      Press(&["v"], DIRECTORY_READY, 1),
    ])?;
    self.expect_count(ARCHIVED, 0)
  }

  fn retry_download(&mut self) -> Result<(), Failure> {
    self
      .monitor
      .execute("set_link", serde_json::json!({"name":"adapter","up":true}))?;
    self.trace(&[
      Press(&["b"], START_DOWNLOAD, 2),
      Press(&["b"], DIRECTORY_READY, 2),
    ])?;
    self.expect_count(ARCHIVED, 1)
  }

  fn organize_files(&mut self) -> Result<(), Failure> {
    for (key, ready, notice, count) in [
      ("e", 3, "File home/café.txt (12 bytes)", 1),
      ("n", 4, RENAMED, 1),
      ("o", 5, "File home/copy.txt (12 bytes)", 1),
      ("m", 6, MOVED, 1),
      ("j", 7, RENAMED, 3),
    ] {
      self.trace(&[Press(&[key], DIRECTORY_READY, ready), Count(notice, count)])?;
    }

    Ok(())
  }

  fn reopened_files(&mut self) -> Result<(), Failure> {
    self.trace(&[
      Press(&["v"], DIRECTORY_READY, 1),
      Count(ARCHIVED, 1),
      Count(MOVED, 1),
      Count(RENAMED, 0),
      Count("File home/copy.txt (12 bytes)", 0),
    ])?;
    self.expect_count("File home/café.txt (12 bytes)", 0)
  }
}

pub(super) fn check_directory(work: &Path) -> Result<(), Failure> {
  let disk = LocalFiles::run(console_operating_system_atomic_writes::filesystem::read(
    work.join("session.img"),
  ))?;
  check_entries(&disk)?;
  println!(
    "P1-01 interrupted download stayed private, retried and checked Unicode paths and bytes on reboot"
  );
  Ok(())
}

use console_operating_system_consoleos::{
  files::{directory, versioned::Volume},
  filesystem::{boot, folders},
  login::seat::User,
};
use console_program_contract::services::storage::{
  Block, BlockReading, BlockSynchronization, BlockWriting,
};

struct Snapshot<'a>(&'a [[u8; 512]]);

impl BlockReading for Snapshot<'_> {
  type Error = Failure;

  fn read_blocks(&mut self, block: Block, into: &mut [u8]) -> Result<(), Failure> {
    let sector = boot::sector(User::First, block).map_err(|_| "outside home grant")?;
    let at = console_core_number_conversion::checked_index(sector)?;
    let source = self.0.get(at).ok_or("short session disk")?;
    let target: &mut [u8; 512] = into.try_into()?;
    *target = *source;
    Ok(())
  }
}

impl BlockWriting for Snapshot<'_> {
  type Error = Failure;

  fn write_blocks(&mut self, _: Block, _: &[u8]) -> Result<(), Failure> {
    Err(Failure::from(
      "a cold-boot check must never repair the disk",
    ))
  }
}

impl BlockSynchronization for Snapshot<'_> {
  type Error = Failure;

  fn flush(&mut self) -> Result<(), Failure> {
    Ok(())
  }
}

fn check_entries(bytes: &[u8]) -> Result<(), Failure> {
  use console_core_effect::portable::Effect;
  let mut disk = Snapshot(bytes.as_chunks::<512>().0);
  let index = console_core_number_conversion::checked_index(boot::HEADER)?;
  let header = disk.0.get(index).ok_or("missing installation header")?;
  let prefix = boot::prefix(header).map_err(|_| "damaged installation header")?;
  let user = User::First;
  let active = boot::active(user, prefix)
    .run(&mut disk)
    .map_err(|_| "damaged selector")?;
  active.ok_or("directory migration incomplete")?;
  let Ok(namespace) = boot::namespace(user, prefix);
  let mut volume = Volume::open(disk, namespace, boot::BLOCKS)
    .map_err(|error| format!("directory replay failed {error:?}"))?;
  let Ok(owner) = boot::owner(user);
  let mut view = folders::local(&mut volume, owner)
    .map_err(|error| format!("missing boot folders {error:?}"))?;
  let directory = directory::read()
    .run(&mut view)
    .map_err(|error| format!("directory read failed {error:?}"))?;
  let Ok(entries) = directory.entries();
  (entries.count() == 2)
    .then_some(())
    .ok_or("unexpected directory length")?;

  for (name, expected) in [
    ("home/download.a", ARCHIVE.as_bytes()),
    ("work/café.txt", b"Hello world!".as_slice()),
  ] {
    let contents = directory
      .read(name)
      .map_err(|_| "missing directory entry")?;
    (contents == expected)
      .then_some(())
      .ok_or("published bytes differ")?;
  }

  Ok(())
}

enum Link {
  Interrupt,
  Keep,
}

impl From<u32> for Link {
  fn from(revision: u32) -> Self {
    match revision.checked_rem(2) {
      Some(0) => Self::Interrupt,
      Some(1..) | None => Self::Keep,
    }
  }
}

impl Seat<'_> {
  fn sleep_cycle(&mut self, revision: u32) -> Result<(), Failure> {
    let link = Link::from(revision);
    let child = revision.checked_add(2).ok_or("child number overflow")?;
    let marker = format!("Child {child} started. Press F7 to continue");
    let scrolled = self.open_waiting_child(&marker)?;
    self.sleep_with_link(&link, revision)?;
    self.verify_wake(&scrolled)?;
    self.trace(&[
      Next(&["esc"], "Browser grants and charges released"),
      Next(&["f7"], "Child joined Completed. Pipe closed"),
      Count(&marker, 1),
      Count("Child joined Completed. Pipe closed", revision),
    ])?;

    self.rejoin_network(link, revision)
  }

  fn open_waiting_child(&mut self, marker: &str) -> Result<Vec<u8>, Failure> {
    self.trace(&[
      Press(&["f7"], marker, 1),
      Next(&["f5"], "Native browser opened the local HTML page"),
      Next(&["down"], "Native browser scrolled"),
    ])?;
    let screen = self.serial.with_file_name(super::SCREENSHOT);
    self.monitor.capture(&screen)
  }

  fn sleep_with_link(&mut self, link: &Link, revision: u32) -> Result<(), Failure> {
    self.power(SUSPENDED)?;

    match link {
      Link::Interrupt => self
        .monitor
        .execute("set_link", serde_json::json!({"name":"adapter","up":false}))?,
      Link::Keep => {}
    }

    let file = self.serial.with_file_name("lan").join("fresh.bin");
    LocalFiles::run(whole_with_folders(&file, &revision.to_be_bytes()))?;
    self.power(LOCKED)
  }

  fn verify_wake(&mut self, scrolled: &[u8]) -> Result<(), Failure> {
    let screen = self.serial.with_file_name(super::SCREENSHOT);
    let next = self.next_notice("Native browser scrolled")?;
    self.token(FixtureKey::First, "Native browser scrolled", next)?;
    let resumed = self.monitor.capture(&screen)?;
    (resumed.as_slice() == scrolled)
      .then_some(())
      .ok_or("page changed across suspend")
      .map_err(Failure::from)
  }

  fn rejoin_network(&mut self, link: Link, revision: u32) -> Result<(), Failure> {
    // The first sleep precedes any network use. Subsequent even turns
    // interrupt the link during sleep and allow a fresh manual request.
    let previous = revision.checked_sub(1).ok_or("missing revision")?;
    self.expect_count("Network reconnected after sleep", previous.div_euclid(2))?;
    self.expect_count("Network reconnect failed Timeout", revision.div_euclid(2))?;
    match link {
      Link::Interrupt => {
        self.press_next(&["f6"], "Network offline Timeout")?;
        self
          .monitor
          .execute("set_link", serde_json::json!({"name":"adapter","up":true}))?;
      }
      Link::Keep => {}
    }

    self.press(&["f6"], &format!("Network token {revision:08x}"), 1)?;
    self.expect_count("Resolved console.test", revision)
  }
}

fn panels(seat: &mut Seat<'_>) -> Result<(), Failure> {
  seat.prepare_displays()?;
  seat.repeat_panel_inputs()?;
  seat.exercise_peripherals()?;
  seat.finish_panel_run()
}

fn check_tone(serial: &Path) -> Result<(), Failure> {
  let data = LocalFiles::run(console_operating_system_atomic_writes::filesystem::read(
    serial.with_file_name("tone.wav"),
  ))?;
  let (header, samples) = data.split_first_chunk::<44>().ok_or("missing test sound")?;
  matches!(
    (header.starts_with(b"RIFF"), header.get(8..12)),
    (true, Some(b"WAVE"))
  )
  .then_some(())
  .ok_or("expected WAV recording")?;
  let pairs = samples.as_chunks::<2>().0;
  let audible = pairs
    .iter()
    .reject(|sample| i16::from_le_bytes(**sample).unsigned_abs() <= 1024);
  let Ok(peaks) = console_core_number_conversion::fixed_index(audible.count());
  (peaks >= 1024)
    .then_some(())
    .ok_or("speaker produced no audible samples")?;
  println!("P1-03 recorded {peaks} non-silent samples from the QEMU speaker");
  Ok(())
}

impl Seat<'_> {
  fn tap(&mut self, [across, down]: [u16; 2]) -> Result<(), Failure> {
    let y = 32767u16
      .checked_sub(across)
      .ok_or("invalid tablet position")?;
    self.monitor.execute(
      "input-send-event",
      serde_json::json!({"events":[
        {"type":"abs","data":{"axis":"x","value":down}},
        {"type":"abs","data":{"axis":"y","value":y}},
        {"type":"btn","data":{"button":"left","down":true}}
      ]}),
    )?;
    let Ok(()) = wait_for_escape_release();
    self.monitor.execute(
      "input-send-event",
      serde_json::json!({"events":[
        {"type":"btn","data":{"button":"left","down":false}}
      ]}),
    )
  }

  fn select(&mut self, position: [u16; 2], expected: &str) -> Result<(), Failure> {
    let count = self.next_notice(expected)?;
    self.tap(position)?;
    expect_line(self.guest, self.serial, expected, count, SHUTDOWN_TIMEOUT)
  }

  fn prepare_displays(&mut self) -> Result<(), Failure> {
    expect_line(
      self.guest,
      self.serial,
      "USB tablet ready",
      1,
      super::MONITOR_TIMEOUT,
    )?;

    self.trace(&[
      Key(FixtureKey::First, "Console launcher", 1),
      Press(&["f1"], "Editor length 0", 1),
      Press(&["a"], "Editor length 1", 1),
    ])?;
    self.external_sign_out()?;
    self.external()?;
    Ok(())
  }

  fn repeat_panel_inputs(&mut self) -> Result<(), Failure> {
    self.check_panels(1)?;
    self.wake_by_button()?;
    self.check_panels(2)?;
    self.trace(&[
      Next(&["b"], "Editor length 2"),
      Visible("Editor [ab]"),
      Next(&["esc"], "Console launcher"),
    ])
  }

  fn wake_by_button(&mut self) -> Result<(), Failure> {
    self.power(SUSPENDED)?;
    self.tap([4096, 800])?;
    self.power(LOCKED)?;
    self.tap([4096, 800])?;
    let resumed = self.next_notice("Editor length 1")?;
    self.token(FixtureKey::First, "Editor length 1", resumed)
  }

  fn exercise_peripherals(&mut self) -> Result<(), Failure> {
    self.controls()?;
    self.volume()?;
    self.player()?;
    self.change_appearance()?;
    Ok(())
  }

  fn finish_panel_run(&mut self) -> Result<(), Failure> {
    self.press_next(&["f12"], SIGN_IN)?;
    self.shutdown()?;
    println!(
      "P0-06 portrait USB tablet selected 24 exact tab targets, controls responded and editor focus returned"
    );
    check_tone(self.serial)?;
    check_pcm(self.serial)
  }

  fn check_panels(&mut self, round: u32) -> Result<(), Failure> {
    let openings = round.checked_mul(3).ok_or("count overflow")?;

    for (panel, positions) in [
      ("Network", [0, 8191, 4096]),
      ("Sound", [8192, 16383, 12288]),
      ("Power", [16384, 24575, 20480]),
      ("Clock", [24576, 32767, 28672]),
    ] {
      self.check_tab_edges(panel, positions)?;
      let [_, _, middle] = positions;
      self.apply_control(panel, middle, round)?;
      self.verify_panel_count(panel, openings)?;
    }

    Ok(())
  }

  fn verify_panel_count(&mut self, panel: &str, openings: u32) -> Result<(), Failure> {
    let count = match panel {
      "Sound" => openings.checked_add(1).ok_or("overflow")?,
      _ => openings,
    };
    self.trace(&[
      Count(&format!("Opened {panel} panel"), count),
      Visible("Editor [a]"),
    ])
  }

  fn check_tab_edges(&mut self, panel: &str, [first, last, _]: [u16; 3]) -> Result<(), Failure> {
    let opened = format!("Opened {panel} panel");
    self.select([first, 0], &opened)?;
    self.select([first, 0], "Panel dismissed")?;
    self.select([last, 1600], &opened)?;
    self.select([20000, 21000], "Panel dismissed")
  }

  fn apply_control(&mut self, panel: &str, middle: u16, round: u32) -> Result<(), Failure> {
    let opened = format!("Opened {panel} panel");
    self.select([middle, 820], &opened)?;
    self.visible(&opened)?;
    self.select([middle, 2400], &format!("Applied {panel} control"))?;
    self.verify_control(panel, round)?;
    self.select([12000, 16500], "Panel dismissed")
  }

  fn verify_control(&mut self, panel: &str, round: u32) -> Result<(), Failure> {
    match panel {
      "Sound" => self.mute_speaker(),
      "Network" => {
        self.expect_count("Ethernet token 41424344", round)?;
        let payload = round.checked_mul(4).ok_or("byte count overflow")?;
        let serial = LocalFiles::run(console_operating_system_atomic_writes::read_bounded_bytes(
          self.serial, 1_048_576,
        ))?;
        let totals = serial.split(|byte| *byte == b'\n')
          .flat_map(|line| line.strip_prefix(b"console-kernel: Panel bytes in "))
          .next_back()
          .ok_or("missing Network panel totals")?;
        totals.ends_with(format!("completed, data {payload}\r").as_bytes())
          .then_some(()).ok_or_else(|| Failure::from("incorrect Network panel totals"))
      }
      "Clock" => self.expect_count("Test calendar UTC 2024-02-28", round),
      "Power" => self.visible("Local timer interrupts "),
      _ => Err(Failure::from("unexpected panel")),
    }
  }

  fn mute_speaker(&mut self) -> Result<(), Failure> {
    self.visible("Test tone playing")?;
    self.select([10000, 2400], "Speaker muted")?;
    self.visible("Speaker muted")
  }
}

fn removable_bytes() -> Result<[u8; 1024], Failure> {
  let mut disk = [0u8; 1024];

  for (block, fragment) in disk
    .as_chunks_mut::<512>()
    .0
    .iter_mut()
    .zip(ARCHIVE.as_bytes().chunks(40))
  {
    let output = block.first_chunk_mut::<40>().ok_or("short volume")?;
    let part = <[u8; 40]>::try_from(fragment)?;
    *output = part;
  }

  Ok(disk)
}

pub(super) fn volume_fixture(work: &Path) -> Result<(), Failure> {
  let disk = removable_bytes()?;
  LocalFiles::run(whole_with_folders(&work.join("stick.bin"), &disk))?;
  Ok(())
}

impl Seat<'_> {
  fn attach_volume(&mut self) -> Result<(), Failure> {
    use super::{Clock, Duration, LiveClock};
    self.monitor.execute("device_add",serde_json::json!({
      "driver":"usb-storage","id":"stick","bus":"volume.0","port":"1","drive":"source","removable":true
    }))?;
    let Ok(()) = LiveClock::run(|clock: &mut LiveClock| clock.pause(Duration::from_millis(400)));
    Ok(())
  }

  fn volume(&mut self) -> Result<(), Failure> {
    const FIRST: &str = "USB volume 1 opened read-only";
    const SECOND: &str = "USB volume 2 opened read-only";
    const PART: &str = "Copy pending. H: Continue";
    self.interrupt_copy()?;
    self.attach_volume()?;
    self.trace(&[
      Press(&["h"], "No open USB volume", 1),
      Press(&["g"], SECOND, 1),
      Press(&["g"], "USB volume already open", 1),
      Press(&["h"], PART, 2),
      Press(&["h"], "Directory ready", 2),
      Count(ARCHIVED, 1),
      Press(&["e"], "File home/café.txt (12 bytes)", 1),
      Count(FIRST, 1),
      Count(SECOND, 1),
    ])?;
    self.check_copy_source()?;
    println!(
      "P1-04 unplug stopped a two-block USB copy, rejected the old handle, remounted once and recovered the intact source"
    );
    Ok(())
  }

  fn interrupt_copy(&mut self) -> Result<(), Failure> {
    const FIRST: &str = "USB volume 1 opened read-only";
    const PART: &str = "Copy pending. H: Continue";
    self.attach_volume()?;
    self.trace(&[Press(&["g"], FIRST, 1), Press(&["h"], PART, 1)])?;
    self
      .monitor
      .execute("device_del", serde_json::json!({"id":"stick"}))?;
    self.trace(&[
      Press(&["h"], "Copy interrupted. USB volume retired", 1),
      Visible("Copy interrupted. USB volume retired"),
      Press(&["v"], "Directory ready", 1),
      Count(ARCHIVED, 0),
    ])
  }

  fn check_copy_source(&mut self) -> Result<(), Failure> {
    let source = LocalFiles::run(console_operating_system_atomic_writes::filesystem::read(
      self.serial.with_file_name("stick.bin"),
    ))?;
    let expected = removable_bytes()?;
    (source.as_slice() == expected)
      .then_some(())
      .ok_or("removable source changed")?;
    Ok(())
  }
}

impl Seat<'_> {
  fn reader_frame(&mut self) -> Result<Vec<u8>, Failure> {
    self.press_next(&["f2"], "Reader length 0")?;
    let frame = self
      .monitor
      .capture(&self.serial.with_file_name(super::SCREENSHOT))?;
    self.press_next(&["esc"], "Console launcher")?;
    Ok(frame)
  }

  fn change_appearance(&mut self) -> Result<(), Failure> {
    let ordinary = self.reader_frame()?;
    self.press_next(&["z"], "Text 2x | Intensity 100%")?;
    let enlarged = self.reader_frame()?;
    self.press_next(&["y"], "Text 2x | Intensity 50%")?;
    let dimmed = self.reader_frame()?;

    self.check_scaled_view(&ordinary, &enlarged, &dimmed)
  }

  fn check_scaled_view(
    &mut self,
    ordinary: &[u8],
    enlarged: &[u8],
    dimmed: &[u8],
  ) -> Result<(), Failure> {
    verify_scale(ordinary, enlarged)?;
    verify_dimmed(enlarged, dimmed)?;
    LocalFiles::run(whole_with_folders(
      &self.serial.with_file_name("scaled.ppm"),
      dimmed,
    ))?;
    Ok(())
  }

  fn verify_reader_frame(&mut self) -> Result<(), Failure> {
    let saved = LocalFiles::run(console_operating_system_atomic_writes::filesystem::read(
      self.serial.with_file_name("scaled.ppm"),
    ))?;
    let reopened = self.reader_frame()?;
    (saved == reopened)
      .then_some(())
      .ok_or("display preferences did not survive reboot")?;
    Ok(())
  }
}

fn verify_scale(ordinary: &[u8], enlarged: &[u8]) -> Result<(), Failure> {
  let lit = |frame: &[u8]| {
    let Ok(total) = console_core_number_conversion::fixed_index(
      frame.iter().reject(|byte| **byte != 255).count(),
    );
    total
  };
  let dots = lit(ordinary);
  let large = lit(enlarged);
  matches!((dots, dots.checked_mul(4) == Some(large)), (1.., true))
    .then_some(())
    .ok_or_else(|| {
      Failure::from(format!(
        "expected four times the lit area, got {dots} and {large}"
      ))
    })
}

fn verify_dimmed(enlarged: &[u8], dimmed: &[u8]) -> Result<(), Failure> {
  let header = b"P6\n1600 2560\n255\n";
  let before = enlarged
    .strip_prefix(header)
    .ok_or("missing enlarged image")?;
  let after = dimmed.strip_prefix(header).ok_or("missing dimmed image")?;
  before
    .iter()
    .map(|value| value.div_euclid(2))
    .eq(after.iter().copied())
    .then_some(())
    .ok_or_else(|| Failure::from("display attenuation differs from 50 percent"))
}

fn appearance(seat: &mut Seat<'_>) -> Result<(), Failure> {
  expect_line(seat.guest, seat.serial, SIGN_IN, 1, super::MONITOR_TIMEOUT)?;

  seat.token(FixtureKey::First, "Console launcher", 1)?;
  seat.verify_reader_frame()?;
  seat.press(&["f12"], SIGN_IN, 2)?;
  seat.shutdown()?;
  println!("P1-06 verified text scale, software intensity and exact pixels across cold boot");
  Ok(())
}

impl Seat<'_> {
  fn choose(&mut self, steps: &[&str], expected: &str) -> Result<(), Failure> {
    self.press_next(
      &["grave_accent"],
      "Launcher selection Editor. Arrows select. Enter opens.",
    )?;

    for next in steps {
      self.press_next(
        &["right"],
        &format!("Launcher selection {next}. Arrows select. Enter opens."),
      )?;
    }

    self.press_next(&["ret"], expected)
  }

  fn controls(&mut self) -> Result<(), Failure> {
    self.choose_move()?;
    self.drag_to_second_workspace()?;
    self.touch_keyboard()?;
    self.exclusive_game_input()?;
    self.desktop_input_after_game()?;
    println!(
      "P1-05 keyboard bindings, tablet drag, on-screen key and exclusive Game Mode input verified"
    );
    Ok(())
  }

  fn choose_move(&mut self) -> Result<(), Failure> {
    self.choose(&[], "Editor length 2")?;
    self.choose(
      &["Keyboard", "Move"],
      "Drag from the left edge to the right workspace",
    )?;
    Ok(())
  }

  fn drag_to_second_workspace(&mut self) -> Result<(), Failure> {
    self.monitor.execute(
      "input-send-event",
      serde_json::json!({"events":[
        {"type":"abs","data":{"axis":"x","value":16384}},
        {"type":"abs","data":{"axis":"y","value":30000}},
        {"type":"btn","data":{"button":"left","down":true}}
      ]}),
    )?;
    expect_line(
      self.guest,
      self.serial,
      "Release at the right edge to move",
      1,
      SHUTDOWN_TIMEOUT,
    )?;
    self.monitor.execute(
      "input-send-event",
      serde_json::json!({"events":[
        {"type":"abs","data":{"axis":"y","value":1000}},
        {"type":"btn","data":{"button":"left","down":false}}
      ]}),
    )?;
    expect_line(
      self.guest,
      self.serial,
      "Workspace Second",
      1,
      SHUTDOWN_TIMEOUT,
    )?;
    Ok(())
  }

  fn touch_keyboard(&mut self) -> Result<(), Failure> {
    self.choose(&["Keyboard"], "On-screen keyboard")?;
    self.select([10240, 4096], "Editor length 3")?;
    let redrawn = self.next_notice("Editor length 3")?;
    self.select([30720, 28672], "Workspace Second")?;
    expect_line(
      self.guest,
      self.serial,
      "Editor length 3",
      redrawn,
      SHUTDOWN_TIMEOUT,
    )?;
    self.visible("Editor [abc]")
  }

  fn exclusive_game_input(&mut self) -> Result<(), Failure> {
    self.choose(
      &["Keyboard", "Move", "Game"],
      "Game Mode input count 0. Esc returns",
    )?;
    self.press_next(&["right"], "Game Mode input count 1. Esc returns")?;
    self.monitor.send_keys(&["z"])?;
    let Ok(()) = wait_for_escape_release();
    self.tap([4096, 800])?;
    self.trace(&[
      Next(&["ret"], "Game Mode input count 2. Esc returns"),
      Next(&["esc"], "Editor length 3"),
      Visible("Editor [abc]"),
    ])?;
    Ok(())
  }

  fn desktop_input_after_game(&mut self) -> Result<(), Failure> {
    self.select([4096, 800], "Opened Network panel")?;
    self.select([4096, 800], "Panel dismissed")?;
    self.trace(&[
      Next(&["d"], "Editor length 4"),
      Visible("Editor [abcd]"),
      Count("Opened Network panel", 7),
      Count("Game Mode input count 1. Esc returns", 1),
      Next(&["esc"], "Console launcher"),
    ])?;
    self.select(
      [27800, 15000],
      "Calculator opened. Type a calculation and press Enter. Esc returns.",
    )?;
    self.select([18800, 16600], "Calculator input updated")?;
    self.select([29900, 21000], "Calculator input updated")?;
    self.select([22500, 16600], "Calculator input updated")?;
    self.select([26200, 21100], "Calculator result displayed")?;
    self.visible("1+2 = 3")?;
    self.select([4000, 3800], "Console launcher")?;
    self.visible("ConsoleOS")?;
    self.select([4500, 15000], "Editor length 4")?;
    self.select([20000, 22100], "Allow Editor to write draft once? Y or N")?;
    self.select([20000, 25000], "Write denied")?;
    self.select([4500, 22100], "Reader length 0")?;
    self.select([12000, 22100], "Allow Reader to read draft once? Y or N")?;
    self.select([20000, 25000], "Reader access denied")?;
    self.select([4000, 3800], "Console launcher")?;
    self.visible("ConsoleOS")
  }
}

#[doc = "In the centered 256 by 128 browser at scale five the second document row appears at y=520 after one scroll step."]
fn check_form(frame: &[u8], expected: &[u8]) -> Result<(), Failure> {
  let pixels = frame
    .strip_prefix(b"P6\n1600 2560\n255\n")
    .ok_or("missing portrait frame")?;
  let mut columns = pixels.rchunks_exact(4800).skip(640);

  for byte in expected {
    check_form_letter(*byte, &mut columns)?;
  }

  Ok(())
}

impl Seat<'_> {
  fn player(&mut self) -> Result<(), Failure> {
    const PAUSED: &str = "Calibration 500 Hz paused. Idle sleep allowed";
    const PLAYING: &str = "Calibration 500 Hz Full. Idle sleep inhibited";
    self.trace(&[
      Next(&["a"], PAUSED),
      Next(&["spc"], PLAYING),
      Next(&["s"], "Idle sleep deferred during playback"),
    ])?;

    self.adjust_playback()?;
    self.power(SUSPENDED)?;
    self.wake_launcher()?;
    self.trace(&[
      Next(&["a"], PAUSED),
      Visible(PAUSED),
      Next(&["spc"], PLAYING),
      Next(&["spc"], PAUSED),
      Next(&["s"], SUSPENDED),
    ])?;
    self.wake_launcher()
  }

  fn adjust_playback(&mut self) -> Result<(), Failure> {
    use super::{Clock, Duration, LiveClock};

    for (key, level) in [("left", "Quiet"), ("m", "Muted"), ("right", "Full")] {
      let Ok(()) =
        LiveClock::run(|clock: &mut LiveClock| clock.pause(Duration::from_millis(650)));
      self.press_next(
        &[key],
        &format!("Calibration 500 Hz {level}. Idle sleep inhibited"),
      )?;
    }

    let Ok(()) = LiveClock::run(|clock: &mut LiveClock| clock.pause(Duration::from_millis(650)));
    Ok(())
  }

  fn wake_launcher(&mut self) -> Result<(), Failure> {
    self.power(LOCKED)?;
    let next = self.next_notice("Console launcher")?;
    self.token(FixtureKey::First, "Console launcher", next)
  }
}

fn check_pcm(serial: &Path) -> Result<(), Failure> {
  let data = LocalFiles::run(console_operating_system_atomic_writes::filesystem::read(
    serial.with_file_name("pcm.wav"),
  ))?;
  let (header, samples) = data
    .split_first_chunk::<44>()
    .ok_or("missing audio recording")?;
  ((header.starts_with(b"RIFF"), header.get(24..28))
    == (true, Some(48000u32.to_le_bytes().as_slice())))
    .then_some(())
    .ok_or("wrong recording format")?;
  let peaks: Vec<_> = samples
    .as_chunks::<2>()
    .0
    .chunks_exact(4800)
    .flat_map(|block| {
      block
        .iter()
        .map(|sample| i16::from_le_bytes(*sample).unsigned_abs())
        .max()
    })
    .collect();
  check_levels(&peaks)
}

impl Seat<'_> {
  fn external_sign_out(&mut self) -> Result<(), Failure> {
    self.sign_out_on_monitor()?;
    let next = self.next_notice("Console launcher")?;
    self.trace(&[
      Key(FixtureKey::Second, "Console launcher", next),
      Next(&["f1"], "Editor length 0"),
      Next(&["delete"], "No screenshot available"),
      Visible("Editor []"),
      Next(&["f12"], SIGN_IN),
    ])?;
    let returning = self.next_notice("Console launcher")?;
    self.trace(&[
      Key(FixtureKey::First, "Console launcher", returning),
      Next(&["f1"], "Editor length 0"),
      Next(&["a"], "Editor length 1"),
    ])?;
    println!("P0-02 sign-out from the external display erased the internal capture");
    Ok(())
  }

  fn sign_out_on_monitor(&mut self) -> Result<(), Failure> {
    self.trace(&[
      Next(&["insert"], "Screenshot saved. Delete previews"),
      Next(&["scroll_lock"], "Display changed"),
    ])?;
    self.landscape("Editor [a]")?;
    self.press_next(&["f12"], SIGN_IN)?;
    Ok(())
  }

  #[doc = "The same absolute USB coordinates on the rotated panel would miss the tab bar."]
  fn external(&mut self) -> Result<(), Failure> {
    self.switch_monitor()?;
    self.external_panel()?;
    self.disconnect_monitor()?;
    self.trace(&[
      Visible("Editor [a]"),
      Next(&["q"], "Editor length 2"),
      Visible("Editor [aq]"),
      Next(&["backspace"], "Editor length 1"),
      Next(&["scroll_lock"], "External display unavailable"),
    ])?;
    println!(
      "P1-06 external frame, touch after rotation change and focus return on PCI hot unplug verified"
    );
    Ok(())
  }

  fn switch_monitor(&mut self) -> Result<(), Failure> {
    self.press_next(&["scroll_lock"], "Display changed")?;
    super::expect_visible(self.monitor, self.serial, "Editor [a]", 0)?;
    self.landscape("Editor [a]")?;
    Ok(())
  }

  fn external_panel(&mut self) -> Result<(), Failure> {
    self.select([31967, 12288], "Opened Sound panel")?;
    self.landscape("Opened Sound panel")?;
    self.select([31967, 12288], "Panel dismissed")?;
    Ok(())
  }

  fn disconnect_monitor(&mut self) -> Result<(), Failure> {
    self
      .monitor
      .execute("device_del", serde_json::json!({"id":"monitor"}))?;
    expect_line(
      self.guest,
      self.serial,
      "External display detached",
      1,
      SHUTDOWN_TIMEOUT,
    )?;
    Ok(())
  }

  fn landscape(&mut self, text: &str) -> Result<(), Failure> {
    let frame = self.monitor_frame()?;
    let pixels = frame
      .strip_prefix(b"P6\n2560 1600\n255\n")
      .ok_or("missing landscape frame")?;
    let mut matched = super::graphical::count(pixels, super::graphical::Panel::Landscape, text)?;

    for strip in pixels.chunks_exact(122880) {
      let equal = landscape_row(strip, text)?;

      let count = matched
        .checked_add(u32::from(equal == Equality::Equal))
        .ok_or("line count overflow")?;
      matched = count;
    }

    (matched == 1)
      .then_some(())
      .ok_or_else(|| Failure::from(format!("expected {text} once on monitor, found {matched}")))
  }

  fn monitor_frame(&mut self) -> Result<Vec<u8>, Failure> {
    self.monitor.execute(
      "screendump",
      serde_json::json!({"filename":"landscape.ppm","device":"monitor"}),
    )?;
    let frame = LocalFiles::run(console_operating_system_atomic_writes::filesystem::read(
      self.serial.with_file_name("landscape.ppm"),
    ))?;
    Ok(frame)
  }
}

#[doc = "Host-assisted checkpoint of a locked VM. Resume uses the same disk and firmware variables."]
#[derive(Clone, Copy)]
pub(super) enum Checkpoint {
  Save,
  Resume,
}

fn checkpoint(seat: &mut Seat<'_>, stage: Checkpoint) -> Result<(), Failure> {
  match stage {
    Checkpoint::Save => seat.checkpoint(),
    Checkpoint::Resume => seat.resume_checkpoint(),
  }
}

fn transfer_status(raw: &str, stage: Checkpoint) -> Result<Option<()>, Failure> {
  let status = reported_status(raw)?;

  let complete = match stage {
    Checkpoint::Save => "completed",
    Checkpoint::Resume => "paused",
  };

  match status.as_str() {
    "failed" | "cancelled" => Err(Failure::from(format!("Checkpoint failed {raw}"))),
    _ => Ok((status == complete).then_some(())),
  }
}

impl Monitor {
  fn transfer(&mut self, stage: Checkpoint) -> Result<(), Failure> {
    use super::{LiveClock, POLL, Schedule, until_some_handed_result};
    let (command, query) = match stage {
      Checkpoint::Save => ("migrate", "query-migrate"),
      Checkpoint::Resume => ("migrate-incoming", "query-status"),
    };
    self.execute(command, serde_json::json!({"uri": "file:sleep.vm"}))?;
    let Ok(schedule) = Schedule::asking_every(super::MONITOR_TIMEOUT, POLL);
    let Ok(mut clock) = LiveClock::started();
    let done = console_operating_system_waiting::Effect::run(
      until_some_handed_result(schedule, self, |monitor| {
        let reply = monitor.query(query, serde_json::json!({}))?;
        transfer_status(reply.get(), stage)
      }),
      &mut clock,
    )?;
    done.ok_or_else(|| Failure::from(format!("Timed out waiting for {command}")))
  }
}

const STARTED: &str = "Child 3 started. Press F7 to continue";
const FINISHED: &str = "Child joined Completed. Pipe closed";

impl Seat<'_> {
  fn checkpoint(&mut self) -> Result<(), Failure> {
    self.ready()?;
    self.open_checkpoint_views()?;
    self.suspend_checkpoint()?;
    self.save_machine()?;
    Ok(())
  }

  fn open_checkpoint_views(&mut self) -> Result<(), Failure> {
    self.trace(&[
      Key(FixtureKey::First, "Console launcher", 1),
      Press(&["f7"], STARTED, 1),
      Press(&["f6"], "Network token 41424344", 1),
      Count("Resolved console.test", 1),
    ])?;
    self.checkpoint_link(&[49152])?;
    self.switch_during_save()?;
    self.trace(&[
      Press(&["x"], "Editor length 9", 1),
      Press(&["pgup"], "Editor length 9", 2),
      Visible("Workspace Second"),
    ])?;
    Ok(())
  }

  fn suspend_checkpoint(&mut self) -> Result<(), Failure> {
    let edited = self.edited_form()?;
    LocalFiles::run(whole_with_folders(
      &self.serial.with_file_name("edited.ppm"),
      &edited,
    ))?;
    self.power(SUSPENDED)?;
    self.trace(&[Count(STARTED, 1), Count(FINISHED, 0)])?;
    Ok(())
  }

  fn save_machine(&mut self) -> Result<(), Failure> {
    self.monitor.execute("stop", serde_json::json!({}))?;
    self.monitor.transfer(Checkpoint::Save)?;
    self.monitor.execute("quit", serde_json::json!({}))?;
    let exit = super::wait_for_exit(self.guest)?;
    exit.success().then_some(()).ok_or("source guest failed")?;
    println!("A2 VM saved while suspended and source QEMU exited");
    Ok(())
  }

  fn resume_checkpoint(&mut self) -> Result<(), Failure> {
    self.resume_machine()?;
    self.verify_checkpoint_form()?;
    self.verify_checkpoint_views()?;
    self.finish_checkpoint()?;
    println!(
      "A2 VM restored live child, account lock, both fields, positions, HTML pixels and new server bytes"
    );
    Ok(())
  }

  fn resume_machine(&mut self) -> Result<(), Failure> {
    self.monitor.transfer(Checkpoint::Resume)?;
    self.monitor.execute("cont", serde_json::json!({}))?;
    self.visible(SUSPENDED)?;
    self.power(LOCKED)?;
    self.trace(&[Key(FixtureKey::Second, "Key refused", 1)])?;
    self.checkpoint_link(&[])?;
    self.trace(&[
      Key(FixtureKey::First, "Native browser scrolled", 1),
      Count("Network reconnected after sleep", 1),
    ])?;
    self.checkpoint_link(&[49153])
  }

  fn verify_checkpoint_form(&mut self) -> Result<(), Failure> {
    let edited = LocalFiles::run(console_operating_system_atomic_writes::filesystem::read(
      self.serial.with_file_name("edited.ppm"),
    ))?;
    let screen = self.serial.with_file_name(super::SCREENSHOT);
    let resumed = self.monitor.capture(&screen)?;
    (resumed == edited)
      .then_some(())
      .ok_or("changed page after VM restore")?;
    self.press_next(&["a"], "Browser field repainted")?;
    let changed = self.monitor.capture(&screen)?;
    check_form(&changed, b"Tab [foxa_]")
  }

  fn verify_checkpoint_views(&mut self) -> Result<(), Failure> {
    self.trace(&[
      Next(&["esc"], "Editor length 9"),
      Visible("Editor [draft-01x]"),
      Visible("Workspace Second"),
      Next(&["pgdn"], "Reader length 7"),
      Visible("Reader [zB-only]"),
      Visible("Page 2 - Each field keeps its own input"),
      Next(&["f7"], FINISHED),
      Count(STARTED, 0),
      Count(FINISHED, 1),
      Count("Console keyboard ready", 0),
    ])?;
    Ok(())
  }

  fn checkpoint_link(&self, generations: &[u16]) -> Result<(), Failure> {
    use console_operating_system_atomic_writes::read_bounded_bytes;

    let serial = LocalFiles::run(read_bounded_bytes(self.serial, 1_048_576))?;
    verify_checkpoint_link(&serial, generations)
  }

  fn finish_checkpoint(&mut self) -> Result<(), Failure> {
    let file = self.serial.with_file_name("lan").join("fresh.bin");
    LocalFiles::run(whole_with_folders(&file, b"EFGH"))?;
    self.checkpoint_link(&[49153])?;
    self.trace(&[
      Count("Resolved console.test", 0),
      Press(&["f6"], "Network token 45464748", 1),
      Count("Resolved console.test", 1),
    ])?;
    self.checkpoint_link(&[49153, 49154])?;
    self.press(&["f12"], SIGN_IN, 1)?;
    self.shutdown()?;
    Ok(())
  }
}

fn verify_checkpoint_link(serial: &[u8], generations: &[u16]) -> Result<(), Failure> {
  let mut links = serial
    .split(|byte| *byte == b'\n')
    .flat_map(|line| line.strip_prefix(b"console-kernel: Ethernet "));

  for number in generations {
    let prefix = format!("generation {number} submitted ");
    match links.next() {
      Some(line) if line.starts_with(prefix.as_bytes()) => {}
      _ => return Err(format!("expected Ethernet generation {number}").into()),
    }
  }
  match links.next() {
    None => Ok(()),
    Some(_) => Err("unexpected extra Ethernet activity".into()),
  }
}

#[test]
fn restored_network_requires_a_single_new_generation_after_authorization() -> Result<(), Failure> {
  let previous = b"console-kernel: Ethernet generation 49152 submitted 6/902 completed 6/902 delivered 5/912 (frames/bytes)\r\n";
  let current = b"console-kernel: Ethernet generation 49153 submitted 6/902 completed 6/902 delivered 5/912 (frames/bytes)\r\n";
  verify_checkpoint_link(b"console-kernel: locked\r\n", &[])?;
  verify_checkpoint_link(previous, &[49152])?;
  verify_checkpoint_link(current, &[49153])?;
  assert!(verify_checkpoint_link(current, &[]).is_err());
  assert!(verify_checkpoint_link(previous, &[49153]).is_err());
  let ordered = [previous.as_slice(), current].concat();
  verify_checkpoint_link(&ordered, &[49152, 49153])?;
  assert!(verify_checkpoint_link(&ordered, &[49153, 49152]).is_err());
  let duplicate = [current.as_slice(), current].concat();
  assert!(verify_checkpoint_link(&duplicate, &[49153]).is_err());
  Ok(())
}

fn landscape_row(strip: &[u8], text: &str) -> Result<Equality, Failure> {
  let mut equal = true;

  for (dot, row) in (0u16..8)
    .flat_map(|dot| [dot, dot])
    .zip(strip.chunks_exact(7680))
  {
    let cells = row.chunks_exact(48);

    let same = landscape_text(cells, text, dot)?;
    equal &= same == Equality::Equal;
  }

  Ok(Equality::from(equal))
}

fn landscape_text(
  mut cells: std::slice::ChunksExact<'_, u8>,
  text: &str,
  dot: u16,
) -> Result<Equality, Failure> {
  let Ok(at) = index(dot);
  let mut equal = true;

  for byte in text.bytes() {
    let Ok(glyph) = index(byte);
    let bits = console_core_bitmap_font::legacy::BASIC_LEGACY
      .get(glyph)
      .and_then(|letter| letter.get(at))
      .ok_or("missing glyph")?;
    let bytes = [1, 2, 4, 8, 16, 32, 64, 128]
      .into_iter()
      .flat_map(|mask| match bits & mask {
        0 => [0u8; 6],
        _ => [255u8; 6],
      });
    let cell = cells.next().ok_or("short frame")?;
    equal &= cell.iter().copied().eq(bytes);
  }

  Ok(Equality::from(equal))
}

fn check_form_letter<'a>(
  byte: u8,
  columns: &mut impl Iterator<Item = &'a [u8]>,
) -> Result<(), Failure> {
  let Ok(position) = index(byte);
  let glyph = console_core_bitmap_font::legacy::BASIC_LEGACY
    .get(position)
    .ok_or("missing glyph")?;

  for bit in [1, 2, 4, 8, 16, 32, 64, 128] {
    let wanted = glyph.iter().flat_map(|row| match row & bit {
      0 => [255u8; 15],
      _ => [0u8; 15],
    });

    verify_scaled_column(columns, wanted, byte)?;
  }

  Ok(())
}

fn verify_scaled_column<'a>(
  columns: &mut impl Iterator<Item = &'a [u8]>,
  wanted: impl Iterator<Item = u8> + Clone,
  byte: u8,
) -> Result<(), Failure> {
  for _ in 0..5 {
    let column = columns.next().ok_or("missing column")?;
    verify_column(column, wanted.clone(), byte)?;
  }

  Ok(())
}

fn verify_column(
  column: &[u8],
  wanted: impl Iterator<Item = u8>,
  byte: u8,
) -> Result<(), Failure> {
  let expected = column.get(1560..1680).ok_or("incomplete glyph")?;
  expected
    .iter()
    .copied()
    .eq(wanted)
    .then_some(())
    .ok_or_else(|| Failure::from(format!("wrong browser form pixels for ASCII {byte}")))
}

fn check_levels(peaks: &[u16]) -> Result<(), Failure> {
  let maximum = peaks.iter().copied().max().ok_or("empty playback")?;
  (maximum >= 1024)
    .then_some(())
    .ok_or("PCM output too quiet")?;
  let mut windows = peaks.windows(3);

  for expected in [maximum, maximum.div_euclid(4), 0, maximum] {
    windows
      .any(|window| window.iter().all(|value| value.abs_diff(expected) < 32))
      .then_some(())
      .ok_or_else(|| format!("missing PCM output at {expected}, observed {peaks:?}"))?;
  }

  println!(
    "P1-03 PCM peak {maximum}, quarter amplitude, mute, resume and idle sleep policy verified"
  );
  Ok(())
}

fn reported_status(raw: &str) -> Result<String, Failure> {
  let report: std::collections::BTreeMap<String, Box<serde_json::value::RawValue>> =
    serde_json::from_str(raw)?;
  let state = report
    .get("status")
    .ok_or("missing QEMU checkpoint status")?;
  let status = serde_json::from_str(state.get())?;
  Ok(status)
}
