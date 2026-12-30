//! An optional second xHCI function, dedicated to the QEMU USB tablet.
//! Each controller owns its rings and DMA pages. Keep the hardware path
//! unchanged until there is support for multiple remapped controllers.
use super::{
  Controller, Device, Endpoint, Error, Keyboard, LocalConfiguration, Platform, Protocol, Scope,
  inspect_keyboard, pci,
};
use console_core_state_machine::portable::Effect;
use console_operating_system_consoleos::input::tablet::{Contact, Raw};

pub(crate) struct Tablet {
  input: Keyboard,
  contact: Contact,
}

impl Tablet {
  pub(crate) fn open(primary: &Keyboard) -> Result<Option<Self>, Error> {
    match primary.platform {
      Platform::Virtual => (),
      crate::xhci::Platform::Remapped { .. } | crate::xhci::Platform::Unavailable => {
        return Ok(None);
      }
    };

    let Ok(active) = primary.controller.pci.requester();
    Self::locate(active.0)
  }

  fn locate(active: u16) -> Result<Option<Self>, Error> {
    let controllers = LocalConfiguration::run(pci::controllers(Scope::Emulated))
      .map_err(|_| Error::TooManyControllers)?;
    let Ok(all) = controllers.all();

    for function in all {
      let Ok(id) = function.requester();
      let Ok(owner) = crate::generation::CONTROLLERS.owner(id.0);

      match (owner, id.0 == active) {
        (super::Owner::Tablet, false) => return Self::attach(function),
        _ => {}
      }
    }

    Ok(None)
  }

  fn attach(function: pci::Function) -> Result<Option<Self>, Error> {
    let mut platform = Platform::Virtual;
    let mut host = Controller::open(function, &mut platform)?;
    host.protocol = Protocol::Tablet;
    let inspected = inspect_keyboard(&mut platform, host)?;
    let (controller, device, endpoint) = match inspected {
      Some(found) => found,
      None => return Ok(None),
    };
    let mut input = Keyboard {
      controller,
      platform,
      device,
      dci: endpoint.dci,
      pending: 0,
    };
    let Ok(()) = input.request();
    Ok(Some(Self {
      input,
      contact: Contact::default(),
    }))
  }

  pub(crate) fn tap(&mut self) -> Result<Option<Raw>, Error> {
    let report = Keyboard::poll().run(&mut self.input)?;

    match report {
      None => Ok(None),
      Some(packet) => {
        let Ok(tap) = self.contact.report(packet);
        Ok(tap)
      }
    }
  }

  pub(crate) fn close(self) -> Result<(), Error> {
    self.input.close_controller()
  }
}

impl Controller {
  pub(super) fn tablet_endpoint(
    &mut self,
    device: Device,
    config: &[u8],
  ) -> Result<Option<Endpoint>, Error> {
    let mut identity = [0; 18];
    self.descriptor(device, 1, &mut identity)?;

    let (descriptors, pipe) = config.as_chunks::<9>();

    match (identity.get(8..12), descriptors, pipe) {
      (
        Some([0x27, 6, 1, 0]),
        [
          [9, 2, 34, 0, 1, 1, _, _, _],
          [9, 4, 0, 0, 1, 3, 0, 0, _],
          [9, 0x21, 1, 0, 0, 1, 0x22, 74, 0],
        ],
        [7, 5, 0x81, 3, 8, 0, interval @ 1..=255],
      ) => Ok(Some(Endpoint {
        configuration: 1,
        interface: 0,
        dci: 3,
        max_packet: 8,
        interval: *interval,
      })),
      _ => Ok(None),
    }
  }
}
