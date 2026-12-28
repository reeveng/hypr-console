//! The Wayland viewer only sees RGB frames and sends input over private pipes.
use super::*;
use console_core_computer_concepts::Equality;
use console_core_external_programs::{Program, command_for};
use console_operating_system::Effect;

#[derive(Clone, Copy)]
pub(super) enum Viewer {
  Installed,
  Reuse,
  Build,
}

enum Ethernet<'a> {
  Offline,
  Adapter { work: &'a Path, connected: bool },
}

enum Pointer {
  Released,
  Dragging,
}

struct Key {
  code: u32,
  modifiers: u32,
}

fn key(code: u32) -> std::result::Result<Option<(String, bool)>, Never> {
  let shifted = matches!(code, 43 | 42 | 0xffab | 0xffaa | 65..=90);
  let name = match code {
    0xff1b => "esc",
    0xff08 => "backspace",
    0xff09 => "tab",
    0xff0d | 0xff8d => "ret",
    0xff14 => "scroll_lock",
    0xff50 => "home",
    0xff51 => "left",
    0xff52 => "up",
    0xff53 => "right",
    0xff54 => "down",
    0xff55 => "pgup",
    0xff56 => "pgdn",
    0xff57 => "end",
    0xff63 => "insert",
    0xffff => "delete",
    0xffab | 43 | 61 => "equal",
    0xffaa | 42 => "8",
    0xffad | 45 => "minus",
    0xffaf | 47 => "slash",
    96 => "grave_accent",
    32 => "spc",
    46 => "dot",
    0xffb0..=0xffb9 => {
      return Ok(
        code
          .checked_sub(0xffb0)
          .map(|digit| (digit.to_string(), false)),
      );
    }
    0xffbe..=0xffc9 => {
      return Ok(
        code
          .checked_sub(0xffbd)
          .map(|number| (format!("f{number}"), false)),
      );
    }
    48..=57 | 65..=90 | 97..=122 => {
      return Ok(
        char::from_u32(code).map(|letter| (letter.to_ascii_lowercase().to_string(), shifted)),
      );
    }
    _ => return Ok(None),
  };
  Ok(Some((String::from(name), shifted)))
}

struct Display<'a> {
  monitor: Monitor,
  lan: Ethernet<'a>,
  pointer: Pointer,
  framebuffer: File,
  filename: String,
  last: Vec<u8>,
  last_change: Instant,
  next: Instant,
}

impl Display<'_> {
  fn press(&mut self, input: Key) -> Result<()> {
    let Ok(mapped) = key(input.code);
    let (name, shifted) = match mapped {
      Some(keypress) => keypress,
      None => return Ok(()),
    };

    match (input.modifiers, name.as_str(), &mut self.lan) {
      (2.., _, _) => return Ok(()),
      (1, "f9", _) => return self.monitor.execute("system_powerdown", json!({})),
      (1, "f6", Ethernet::Adapter { connected, .. }) => {
        *connected = !*connected;
        println!("Test Ethernet connected {connected}");
        return self
          .monitor
          .execute("set_link", json!({"name":"adapter","up":*connected}));
      }
      (0, "f6", Ethernet::Adapter { work, .. }) => {
        let mut token = [0; 4];
        SystemRandomness.fill(&mut token)?;
        LocalFiles::run(publish(&work.join("lan/fresh.bin"), &token))?;
      }
      _ => {}
    }

    match Equality::from(shifted) {
      Equality::Equal => self.monitor.send_keys(&["shift", &name])?,
      Equality::Unequal => self.monitor.send_keys(&[&name])?,
    }

    let Ok(()) = super::super::wait_for_escape_release();
    Ok(())
  }

  fn pointer(&mut self, event: &str, args: &[&str]) -> Result<()> {
    match (event, &self.pointer) {
      ("down", _) | (_, Pointer::Dragging) => {}
      (_, Pointer::Released) => return Ok(()),
    }

    let mut events = Vec::new();

    match (event, args) {
      ("up", _) => {}
      (_, [x, y]) => {
        for (axis, coordinate) in [("x", x), ("y", y)] {
          let value = coordinate.parse::<u16>()?;
          (value <= 32767)
            .then_some(())
            .ok_or("invalid pointer coordinate")?;
          events.push(json!({"type":"abs","data":{"axis":axis,"value":value}}));
        }
      }
      _ => return Err(Failure::from("missing coordinates")),
    }

    match event {
      "move" => {}
      action => {
        let down = action == "down";
        self.pointer = match action {
          "down" => Pointer::Dragging,
          _ => Pointer::Released,
        };
        events.push(json!({"type":"btn","data":{"button":"left","down":down}}));
      }
    }

    self
      .monitor
      .execute("input-send-event", json!({"events":events}))?;

    match event {
      "down" => {
        let Ok(()) = super::super::wait_for_escape_release();
      }
      _ => {}
    }

    Ok(())
  }

  fn pixels(&mut self) -> Result<Vec<u8>> {
    const HEADER: &[u8; 16] = b"P6\n1280 800\n255\n";
    self.monitor.execute(
      "screendump",
      json!({"filename":self.filename,"device":"internal"}),
    )?;
    let mut header = [0; 16];
    Effect::run(
      filesystem::read_exact_at(0, &mut header),
      &mut &self.framebuffer,
    )?;
    let mut pixels = vec![0; const { 1280 * 800 * 3 }];

    match Equality::from(&header == HEADER) {
      Equality::Equal => {
        let info = Effect::run(filesystem::file_metadata(), &mut &self.framebuffer)?;
        let offset = u64::try_from(header.len())?;
        let length = u64::try_from(pixels.len())?;
        (info.len().checked_sub(offset) == Some(length))
          .then_some(())
          .ok_or("truncated frame")?;
        Effect::run(
          filesystem::read_exact_at(offset, &mut pixels),
          &mut &self.framebuffer,
        )?;
      }
      Equality::Unequal => {}
    }

    Ok(pixels)
  }

  fn frame(&mut self, out: &mut impl Write) -> Result<()> {
    let Ok(now) = SystemMonotonicClock::observe();

    match now.cmp(&self.next) {
      std::cmp::Ordering::Less => {
        out.write_all(b"=")?;
        return Ok(());
      }
      std::cmp::Ordering::Greater | std::cmp::Ordering::Equal => {}
    }

    let pixels = self.pixels()?;

    match Equality::from(self.last == pixels) {
      Equality::Equal => {
        let Ok(idle) = SystemMonotonicClock::elapsed_since(self.last_change);

        match idle.cmp(&Duration::from_secs(1)) {
          std::cmp::Ordering::Greater => {
            let next = now
              .checked_add(Duration::from_millis(750))
              .ok_or("frame deadline overflow")?;
            self.next = next;
          }
          std::cmp::Ordering::Less | std::cmp::Ordering::Equal => {}
        }

        out.write_all(b"=")?;
      }
      Equality::Unequal => {
        self.last_change = now;
        self.last = pixels;
        out.write_all(b"F")?;
        out.write_all(&self.last)?;
      }
    }

    Ok(())
  }

  fn serve(&mut self, viewer: &mut BoundToParent) -> Result<()> {
    let Ok(events) = viewer.take_stdout();
    let Ok(out) = viewer.take_stdin();
    let mut display_input = out.ok_or("no display input")?;

    let output = events.ok_or("no display output")?;
    let Ok(lines) = console_core_bounded_reads::text_lines(io::BufReader::new(output), 1024);

    for line in lines {
      let message = line?;
      let parts = message.split_whitespace().collect::<Vec<_>>();

      match parts.as_slice() {
        ["frame"] => {
          self.frame(&mut display_input)?;
          display_input.flush()?;
        }
        input => {
          let Ok(changed) = SystemMonotonicClock::observe();
          self.last_change = changed;
          self.next = changed;
          self.input(input)?;
        }
      }
    }

    Ok(())
  }

  fn input(&mut self, parts: &[&str]) -> Result<()> {
    match parts {
      ["key", raw, flags] => {
        let code = raw.parse()?;
        let modifiers = flags.parse()?;
        self.press(Key { code, modifiers })
      }
      [event @ ("up" | "down" | "move"), args @ ..] => self.pointer(event, args),
      _ => Err(Failure::from("invalid display event")),
    }
  }
}

pub(super) fn viewer(mode: Viewer) -> Result<PathBuf> {
  let target = "target/consoleos/vm/cargo";
  let binary = Path::new(target).join("release/examples/guest-display");

  match mode {
    Viewer::Installed | Viewer::Reuse => {
      let existing = entry(&binary)?;

      match existing {
        Entry::Present(info) => match Equality::from(info.is_file()) {
          Equality::Equal => return Ok(binary),
          Equality::Unequal => {}
        },
        Entry::Missing => {}
      }
    }
    Viewer::Build => {}
  }

  let Ok(mut cargo) = Program::Cargo.command();
  checked(cargo.args([
    "build",
    "--locked",
    "--release",
    "--quiet",
    "-p",
    "console-draw-surface",
    "--example",
    "guest-display",
    "--target-dir",
    target,
  ]))?;
  Ok(binary)
}

pub(super) fn show(mut command: Command, work: &Path, mode: Viewer) -> Result<()> {
  let binary = viewer(mode)?;
  let Ok(mut viewer) = command_for(binary);
  let lan = match mode {
    Viewer::Installed => {
      println!("Shift+F6 toggles isolated Ethernet. Shift+F9 presses the power button.");
      workspace::network(work, &mut command)?;
      Ethernet::Adapter {
        work,
        connected: true,
      }
    }
    Viewer::Build | Viewer::Reuse => Ethernet::Offline,
  };

  let memory = console_operating_system_descriptors::memory::anonymous("consoleos-display")?;
  let shared = memory.try_clone()?;
  let fd = BoundToParent::inherit(&mut command, shared)?;
  let filename = format!("/proc/self/fd/{fd}");
  viewer.stdin(Stdio::piped()).stdout(Stdio::piped());
  let window = Effect::run(super::super::alongside(), &mut viewer)?;
  resolver::with_guest(command, move |guest| {
    let mut child = window;
    let monitor = Monitor::connect(guest)?;
    let Ok(now) = SystemMonotonicClock::observe();
    let mut display = Display {
      monitor,
      lan,
      pointer: Pointer::Released,
      framebuffer: File::from(memory),
      filename,
      last: Vec::new(),
      last_change: now,
      next: now,
    };
    let result = display.serve(&mut child);

    match &result {
      Ok(()) => {
        let exit = super::super::wait_for_exit(&mut child)?;
        exit.success().then_some(()).ok_or("display failed")?;
      }
      Err(_display_failed) => {}
    }

    let shutdown = display.monitor.execute("quit", json!({}));
    let exit = super::super::wait_for_exit(guest)?;

    match exit.code() {
      Some(65) => Ok(()),
      Some(0) => result.and(shutdown),
      Some(_) | None => Err(Failure::from("guest display session failed")),
    }
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn translates_shifted_letters_keypad_and_function_keys() {
    assert_eq!(key(65), Ok(Some((String::from("a"), true))));
    assert_eq!(key(0xffb9), Ok(Some((String::from("9"), false))));
    assert_eq!(key(0xffc9), Ok(Some((String::from("f12"), false))));
    assert_eq!(key(0xffca), Ok(None));
  }
}
