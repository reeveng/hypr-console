//! Virtual devices use their own keymaps and contribute to seat capabilities.
use super::*;
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
use console_operating_system::shared_memory::LocalMemory;
use console_operating_system::wayland::protocols_misc::zwp_virtual_keyboard_v1::server::zwp_virtual_keyboard_v1::{
  Error, Request, ZwpVirtualKeyboardV1,
};

pub(super) struct Keyboard {
  map: Keymap,
  modifiers: Modifiers,
}

fn keymap(file: File, size: u32) -> io::Result<Keymap> {
  let mut bytes = keymap_run_shared(&file, size)?;
  run_shared(filesystem::read_exact_at(0, &mut bytes), &file)?;

  match bytes.last() {
    Some(0) => {}
    Some(_) | None => return Err(io::Error::other("unterminated virtual keyboard keymap")),
  }

  let chunks = [bytes.as_slice()];
  let memory = sealed_bytes("console-virtual-keymap", &chunks).run(&mut LocalMemory)?;
  Ok(Keymap {
    file: memory.file,
    size,
  })
}

fn keymap_run_shared(file: &File, size: u32) -> io::Result<std::vec::Vec<u8>> {
  let is_file_equality = keymap_run_shared_is_file_equality(file, size)?;

  match is_file_equality {
    Equality::Equal => {}
    Equality::Unequal => return Err(io::Error::other("invalid virtual keyboard keymap extent")),
  }

  let Ok(count) = console_core_number_conversion::index(u64::from(size));
  let bytes = vec![0; count.min(4_194_304)];
  Ok(bytes)
}

fn keymap_run_shared_is_file_equality(file: &File, size: u32) -> io::Result<Equality> {
  let metadata = run_shared(filesystem::file_metadata(), file)?;

  Ok(match Equality::from(metadata.is_file()) {
    Equality::Equal => match Equality::from((1..=4_194_304).contains(&size)) {
      Equality::Equal => Equality::from(metadata.len() >= u64::from(size)),
      Equality::Unequal => Equality::Unequal,
    },
    Equality::Unequal => Equality::Unequal,
  })
}

impl Seat {
  pub fn add_virtual_pointer(&mut self) -> Result<(), Never> {
    self.virtual_pointers = self.virtual_pointers.within_limits_add(1);
    self.capabilities(self.device_capabilities)
  }

  pub fn remove_virtual_pointer(&mut self) -> Result<Bit, Never> {
    self.virtual_pointers = self.virtual_pointers.within_limits_subtract(1);
    let Ok(()) = self.capabilities(self.device_capabilities);
    Ok(Bit::from(
      self.available.contains(wl_seat::Capability::Pointer),
    ))
  }

  pub fn remove_virtual_keyboard(&mut self, wire: &ZwpVirtualKeyboardV1) -> Result<(), Never> {
    let _removed = self.virtual_keys.remove(&wire.id());
    Ok(())
  }

  pub fn virtual_keyboard(
    &mut self,
    wire: &ZwpVirtualKeyboardV1,
    request: Request,
    serial: u32,
  ) -> Result<(), Never> {
    match request {
      Request::Keymap {
        format: 1,
        fd,
        size,
      } => match keymap(File::from(fd), size) {
        Ok(map) => {
          let _old = self.virtual_keys.insert(
            wire.id(),
            Keyboard {
              map,
              modifiers: Modifiers::default(),
            },
          );
        }
        Err(why) => wire.post_error(Error::NoKeymap, why.to_string()),
      },
      Request::Modifiers {
        mods_depressed,
        mods_latched,
        mods_locked,
        group,
      } => match self.virtual_keys.get_mut(&wire.id()) {
        Some(keyboard) => {
          keyboard.modifiers = Modifiers {
            depressed: mods_depressed,
            latched: mods_latched,
            locked: mods_locked,
            group,
          }
        }
        None => wire.post_error(Error::NoKeymap, "no keyboard layout"),
      },
      Request::Key {
        time,
        key,
        state: edge,
      } => {
        let keyboard = match self.virtual_keys.get(&wire.id()) {
          Some(keyboard) => keyboard,
          None => {
            wire.post_error(Error::NoKeymap, "no keyboard layout");
            return Ok(());
          }
        };
        let direction = match edge {
          0 => wl_keyboard::KeyState::Released,
          1 => wl_keyboard::KeyState::Pressed,
          _ => return Ok(()),
        };
        let Ok(()) = self.virtual_key(keyboard, key, direction, EventStamp { time, serial });
      }
      Request::Destroy => {}
      _ => wire.post_error(Error::NoKeymap, "unsupported keyboard request"),
    }

    Ok(())
  }

  pub fn paste(&self, target: &wl_surface::WlSurface, [down, up]: [u32; 2]) -> Result<(), ()> {
    (self.keyboard_focus.as_ref() == Some(target))
      .then_some(())
      .ok_or(())?;
    let Ok(clients) = client_resources(&self.keyboards, target);
    let mut delivered = None;

    for client in clients {
      client.modifiers(down, 4, 0, 0, 0);
      client.key(down, 0, 47, wl_keyboard::KeyState::Pressed);
      client.key(up, 0, 47, wl_keyboard::KeyState::Released);
      let Ok(()) = self.send_modifiers(client, up);
      delivered = Some(());
    }

    delivered.ok_or(())
  }

  fn virtual_key(
    &self,
    keyboard: &Keyboard,
    key: u32,
    direction: wl_keyboard::KeyState,
    EventStamp { time, serial }: EventStamp,
  ) -> Result<(), Never> {
    let (surface, hardware) = match (&self.keyboard_focus, &self.keymap) {
      (Some(surface), Some(map)) => (surface, map),
      _ => return Ok(()),
    };
    let Ok(clients) = client_resources(&self.keyboards, surface);
    let modifiers = keyboard.modifiers;

    for client in clients {
      client.keymap(
        wl_keyboard::KeymapFormat::XkbV1,
        keyboard.map.file.as_fd(),
        keyboard.map.size,
      );
      client.modifiers(
        serial,
        modifiers.depressed,
        modifiers.latched,
        modifiers.locked,
        modifiers.group,
      );
      client.key(serial, time, key, direction);
      client.keymap(
        wl_keyboard::KeymapFormat::XkbV1,
        hardware.file.as_fd(),
        hardware.size,
      );
      let Ok(()) = self.send_modifiers(client, serial);
    }

    Ok(())
  }
}
