//! A local test signal on QEMU's PC speaker. The Q35 power provider has
//! already established that the caller is on the emulated board. The tone
//! owns PIT channel two and restores the muted gate when its panel closes.
use super::Never;
use crate::virtio::{LocalDeviceAccess, Ports, Register};

const PIT: Ports = Ports(0x40);
const SPEAKER: Ports = Ports(0x61);

pub(super) struct Tone(u32);

impl Tone {
  pub(super) fn start() -> Result<Self, Never> {
    let Ok(previous) = LocalDeviceAccess::run(SPEAKER.read(Register::SPEAKER_GATE));
    let Ok(()) = LocalDeviceAccess::run(PIT.write(Register::PIT_MODE, 0xb6));

    for byte in 1808u16.to_le_bytes() {
      let Ok(()) = LocalDeviceAccess::run(PIT.write(Register::PIT_CHANNEL_TWO, u32::from(byte)));
    }

    let Ok(()) = LocalDeviceAccess::run(SPEAKER.write(Register::SPEAKER_GATE, previous | 3));
    Ok(Self(previous & !3))
  }
}

impl Drop for Tone {
  fn drop(&mut self) {
    let Ok(()) = LocalDeviceAccess::run(SPEAKER.write(Register::SPEAKER_GATE, self.0));
  }
}
