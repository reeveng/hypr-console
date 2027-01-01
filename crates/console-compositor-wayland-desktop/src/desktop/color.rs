//! Version 1 parametric color management. Only advertise color pairs with
//! a renderer conversion and use the accepted DRM signal for output queries.

use super::{Desktop, OutputId, Presence, output::OutputBinding};
use crate::protocol::{HandleRequest, RequestContext};
pub(crate) use console_compositor_wayland_buffers::{Conversion, Encoding};
use console_core_computer_concepts::Equality;
use console_core_never::Never;
use console_operating_system::wayland::protocols::wp::color_management::v1::server::{
  wp_color_management_output_v1::{self, WpColorManagementOutputV1},
  wp_color_management_surface_feedback_v1::{self, WpColorManagementSurfaceFeedbackV1},
  wp_color_management_surface_v1::{self, WpColorManagementSurfaceV1},
  wp_color_manager_v1::{self, Primaries, RenderIntent, TransferFunction, WpColorManagerV1},
  wp_image_description_creator_params_v1::{self, WpImageDescriptionCreatorParamsV1},
  wp_image_description_info_v1::{self, WpImageDescriptionInfoV1},
  wp_image_description_v1::{self, WpImageDescriptionV1},
};
use console_operating_system::wayland::server::backend::{ClientId, ObjectId};
use console_operating_system::wayland::server::protocol::wl_surface::WlSurface;
use console_operating_system::wayland::server::{
  Client, DataInit, DisplayHandle, GlobalDispatch, New, Resource, WEnum,
};
use std::collections::BTreeSet;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Default)]
pub(crate) struct SurfaceColor(AtomicBool);

impl SurfaceColor {
  pub(crate) fn committed(surface: &WlSurface) -> Result<Encoding, Never> {
    Ok(
      match surface
        .data::<SurfaceColor>()
        .map(|data| data.0.load(Ordering::SeqCst))
      {
        Some(true) => Encoding::Pq,
        Some(false) | None => Encoding::Srgb,
      },
    )
  }
}

trait WireEncoding {
  fn identity(self) -> Result<u32, Never>;
  fn primaries(self) -> Result<Primaries, Never>;
  fn transfer(self) -> Result<TransferFunction, Never>;
  fn describe(
    self,
    id: New<WpImageDescriptionV1>,
    init: &mut DataInit<'_, Desktop>,
  ) -> Result<(), Never>;
}

impl WireEncoding for Encoding {
  fn identity(self) -> Result<u32, Never> {
    Ok(match self {
      Self::Srgb => 1,
      Self::Pq => 2,
    })
  }

  fn primaries(self) -> Result<Primaries, Never> {
    Ok(match self {
      Self::Srgb => Primaries::Srgb,
      Self::Pq => Primaries::Bt2020,
    })
  }

  fn transfer(self) -> Result<TransferFunction, Never> {
    Ok(match self {
      Self::Srgb => TransferFunction::Srgb,
      Self::Pq => TransferFunction::St2084Pq,
    })
  }

  fn describe(
    self,
    id: New<WpImageDescriptionV1>,
    init: &mut DataInit<'_, Desktop>,
  ) -> Result<(), Never> {
    let Ok(identity) = self.identity();
    init.init(id, Description::Reported(self)).ready(identity);

    Ok(())
  }
}

#[derive(Default)]
pub(super) struct Color {
  handle: Option<WpColorManagementSurfaceV1>,
  pending: Encoding,
}

impl Color {
  pub(super) fn commit(&self, surface: &WlSurface) -> Result<(), Never> {
    match surface.data::<SurfaceColor>() {
      Some(data) => data.0.store(self.pending == Encoding::Pq, Ordering::SeqCst),
      None => {}
    }

    Ok(())
  }
}

#[derive(Default)]
pub(crate) struct Outputs {
  hdr: BTreeSet<OutputId>,
  watchers: Vec<(OutputId, WpColorManagementOutputV1)>,
  preferences: Vec<(ObjectId, WpColorManagementSurfaceFeedbackV1, Encoding)>,
  pending_done: Vec<WpImageDescriptionInfoV1>,
}

impl Outputs {
  #[doc = "The backend installs object data after the creation handler returns."]
  #[doc = "Wait until dispatch finishes before sending done, which destroys the object."]
  pub(crate) fn finish_information(&mut self) -> Result<(), Never> {
    for info in self.pending_done.drain(..) {
      match Presence::from(info.is_alive()) {
        Presence::Present => info.done(),
        Presence::Absent => {}
      }
    }

    Ok(())
  }

  fn encoding(&self, id: OutputId) -> Result<Encoding, Never> {
    Ok(match Presence::from(self.hdr.contains(&id)) {
      Presence::Present => Encoding::Pq,
      Presence::Absent => Encoding::Srgb,
    })
  }

  #[cfg(feature = "kms")]
  pub(crate) fn update(&mut self, hdr: BTreeSet<OutputId>) -> Result<(), Never> {
    for (id, wire) in &self.watchers {
      let signal = Equality::from(self.hdr.contains(id) == hdr.contains(id));

      match (Presence::from(wire.is_alive()), signal) {
        (Presence::Present, Equality::Unequal) => wire.image_description_changed(),
        (Presence::Absent, _) | (Presence::Present, Equality::Equal) => {}
      }
    }

    self.hdr = hdr;
    Ok(())
  }
}

impl Desktop {
  fn preferred_color(&self, id: &ObjectId) -> Result<Encoding, Never> {
    let output = self.outputs.iter().find(|display| {
      let Ok(mut shown) = self.output_events.visible_surfaces(display.id);
      shown.any(|surface| surface == id)
    });
    let output_id = match output {
      Some(display) => display.id,
      None => {
        let Ok(fallback) = self.selected_display();

        fallback.id
      }
    };

    self.colors.encoding(output_id)
  }

  #[cfg(feature = "kms")]
  pub fn update_hdr_outputs(&mut self, hdr: BTreeSet<OutputId>) -> Result<(), Never> {
    self.colors.update(hdr)
  }

  pub fn finish_color_information(&mut self) -> Result<(), Never> {
    self.colors.finish_information()
  }

  pub fn refresh_colors(&mut self) -> Result<(), Never> {
    let Ok(()) = self.colors.finish_information();
    self.colors.watchers.retain(|(_, wire)| wire.is_alive());
    let mut preferences = std::mem::take(&mut self.colors.preferences);
    preferences.retain_mut(|(surface, wire, earlier)| {
      let Ok(next) = self.preferred_color(surface);
      let alive = wire.is_alive();

      match (Presence::from(alive), Equality::from(*earlier == next)) {
        (Presence::Present, Equality::Unequal) => {
          let Ok(identity) = next.identity();
          *earlier = next;
          wire.preferred_changed(identity);
        }
        (Presence::Absent, _) | (Presence::Present, Equality::Equal) => {}
      }

      wire.is_alive()
    });
    self.colors.preferences = preferences;
    Ok(())
  }
}

pub(crate) fn register(display: &DisplayHandle) -> Result<(), Never> {
  let _global = display.create_global::<Desktop, WpColorManagerV1, ()>(1, ());
  Ok(())
}

impl GlobalDispatch<WpColorManagerV1, ()> for Desktop {
  fn bind(
    _: &mut Self,
    _: &DisplayHandle,
    _: &Client,
    id: New<WpColorManagerV1>,
    _: &(),
    data: &mut DataInit<'_, Self>,
  ) {
    let manager = data.init(id, ());
    manager.supported_intent(RenderIntent::Perceptual);
    manager.supported_feature(wp_color_manager_v1::Feature::Parametric);

    for encoding in [Encoding::Srgb, Encoding::Pq] {
      let Ok(transfer) = encoding.transfer();
      let Ok(primaries) = encoding.primaries();
      manager.supported_tf_named(transfer);
      manager.supported_primaries_named(primaries);
    }

    manager.done();
  }
}

impl HandleRequest<WpColorManagerV1, ()> for Desktop {
  fn request(
    desktop: &mut Self,
    wire: &WpColorManagerV1,
    request: wp_color_manager_v1::Request,
    _: &(),
    RequestContext { init: data, .. }: RequestContext<'_, '_>,
  ) -> Result<(), Never> {
    use wp_color_manager_v1::{
      REQ_CREATE_PARAMETRIC_CREATOR_SINCE, REQ_DESTROY_SINCE, REQ_GET_OUTPUT_SINCE,
      REQ_GET_SURFACE_FEEDBACK_SINCE, REQ_GET_SURFACE_SINCE, Request,
    };

    match (wire.version(), request) {
      (REQ_DESTROY_SINCE.., Request::Destroy) => {}
      (REQ_GET_OUTPUT_SINCE.., Request::GetOutput { id, output }) => {
        let Ok(binding) = desktop.output_binding(&output);
        let output_resource = data.init(id, binding);

        match binding {
          Some(bound) => desktop.colors.watchers.push((bound.id, output_resource)),
          None => {}
        }
      }
      (REQ_GET_SURFACE_SINCE.., Request::GetSurface { id, surface }) => {
        let Ok(found) = desktop.surface_mut(&surface.id());

        match found {
          Some(slot) => match Presence::from(slot.color.handle.is_some()) {
            Presence::Absent => slot.color.handle = Some(data.init(id, surface.id())),
            Presence::Present => wire.post_error(
              wp_color_manager_v1::Error::SurfaceExists,
              "duplicate color surface",
            ),
          },
          None => wire.post_error(wp_color_manager_v1::Error::SurfaceExists, "unknown surface"),
        }
      }
      (REQ_GET_SURFACE_FEEDBACK_SINCE.., Request::GetSurfaceFeedback { id, surface }) => {
        let Ok(preferred) = desktop.preferred_color(&surface.id());
        let feedback = data.init(id, surface.id());
        desktop
          .colors
          .preferences
          .push((surface.id(), feedback, preferred));
      }
      (REQ_CREATE_PARAMETRIC_CREATOR_SINCE.., Request::CreateParametricCreator { obj }) => {
        let _creator = data.init(obj, Mutex::new(Parameters::default()));
      }
      (_, _) => wire.post_error(
        wp_color_manager_v1::Error::UnsupportedFeature,
        "unsupported color feature",
      ),
    }

    Ok(())
  }
}

impl HandleRequest<WpColorManagementOutputV1, Option<OutputBinding>> for Desktop {
  fn request(
    desktop: &mut Self,
    wire: &WpColorManagementOutputV1,
    request: wp_color_management_output_v1::Request,
    binding: &Option<OutputBinding>,
    RequestContext { init: data, .. }: RequestContext<'_, '_>,
  ) -> Result<(), Never> {
    use wp_color_management_output_v1::{REQ_GET_IMAGE_DESCRIPTION_SINCE, Request};

    match (wire.version(), request) {
      (REQ_GET_IMAGE_DESCRIPTION_SINCE.., Request::GetImageDescription { image_description }) => {
        let live = binding.and_then(|bound| {
          let Ok(display) = desktop.bound_display(bound);
          display
        });

        match live {
          Some(display) => {
            let Ok(encoding) = desktop.colors.encoding(display.id);
            let Ok(()) = encoding.describe(image_description, data);
          }
          None => data.init(image_description, Description::Failed).failed(
            wp_image_description_v1::Cause::NoOutput,
            "output removed".to_owned(),
          ),
        }
      }
      (_, _) => {}
    }

    Ok(())
  }
}

impl HandleRequest<WpColorManagementSurfaceFeedbackV1, ObjectId> for Desktop {
  fn request(
    desktop: &mut Self,
    wire: &WpColorManagementSurfaceFeedbackV1,
    request: wp_color_management_surface_feedback_v1::Request,
    id: &ObjectId,
    RequestContext { init: data, .. }: RequestContext<'_, '_>,
  ) -> Result<(), Never> {
    use wp_color_management_surface_feedback_v1::{
      REQ_GET_PREFERRED_PARAMETRIC_SINCE, REQ_GET_PREFERRED_SINCE, Request,
    };

    match (wire.version(), request) {
      (REQ_GET_PREFERRED_SINCE.., Request::GetPreferred { image_description })
      | (
        REQ_GET_PREFERRED_PARAMETRIC_SINCE..,
        Request::GetPreferredParametric { image_description },
      ) => match desktop.surface_ref(id) {
        Ok(Some(_)) => {
          let Ok(preferred) = desktop.preferred_color(id);
          let Ok(()) = preferred.describe(image_description, data);
        }
        Ok(None) => wire.post_error(
          wp_color_management_surface_feedback_v1::Error::Inert,
          "surface destroyed",
        ),
      },
      (_, _) => {}
    }

    Ok(())
  }
}

impl HandleRequest<WpColorManagementSurfaceV1, ObjectId> for Desktop {
  fn request(
    desktop: &mut Self,
    wire: &WpColorManagementSurfaceV1,
    request: wp_color_management_surface_v1::Request,
    id: &ObjectId,
    _: RequestContext<'_, '_>,
  ) -> Result<(), Never> {
    use wp_color_management_surface_v1::{
      REQ_DESTROY_OPCODE, REQ_SET_IMAGE_DESCRIPTION_SINCE, REQ_UNSET_IMAGE_DESCRIPTION_SINCE,
      Request,
    };

    let Ok(found) = desktop.surface_mut(id);
    let slot = match found {
      Some(slot) => slot,
      None => {
        match request.opcode().cmp(&REQ_DESTROY_OPCODE) {
          std::cmp::Ordering::Equal => {}
          std::cmp::Ordering::Less | std::cmp::Ordering::Greater => wire.post_error(
            wp_color_management_surface_v1::Error::Inert,
            "surface destroyed",
          ),
        }

        return Ok(());
      }
    };

    match (wire.version(), request) {
      (REQ_UNSET_IMAGE_DESCRIPTION_SINCE.., Request::UnsetImageDescription) => {
        slot.color.pending = Encoding::Srgb
      }
      (
        REQ_SET_IMAGE_DESCRIPTION_SINCE..,
        Request::SetImageDescription {
          image_description,
          render_intent,
        },
      ) => {
        match Equality::from(matches!(
          render_intent,
          WEnum::Value(RenderIntent::Perceptual)
        )) {
          Equality::Equal => {}
          Equality::Unequal => {
            wire.post_error(
              wp_color_management_surface_v1::Error::RenderIntent,
              "unsupported intent",
            );
            return Ok(());
          }
        }

        match image_description.data::<Description>() {
          Some(Description::Reported(color) | Description::Created(color)) => {
            slot.color.pending = *color
          }
          Some(Description::Failed) | None => wire.post_error(
            wp_color_management_surface_v1::Error::ImageDescription,
            "description is not ready",
          ),
        }
      }
      (_, _) => {}
    }

    Ok(())
  }

  fn destroyed(
    desktop: &mut Self,
    _: ClientId,
    _: &WpColorManagementSurfaceV1,
    id: &ObjectId,
  ) -> Result<(), Never> {
    match desktop.surface_mut(id) {
      Ok(Some(slot)) => slot.color = Color::default(),
      Ok(None) => {}
    }

    Ok(())
  }
}

#[derive(Default)]
struct Parameters {
  transfer: Option<TransferFunction>,
  primaries: Option<Primaries>,
  max_cll: Option<u32>,
  max_fall: Option<u32>,
}

enum Description {
  Failed,
  Created(Encoding),
  Reported(Encoding),
}

impl HandleRequest<WpImageDescriptionCreatorParamsV1, Mutex<Parameters>> for Desktop {
  fn request(
    _: &mut Self,
    wire: &WpImageDescriptionCreatorParamsV1,
    request: wp_image_description_creator_params_v1::Request,
    state: &Mutex<Parameters>,
    RequestContext { init: data, .. }: RequestContext<'_, '_>,
  ) -> Result<(), Never> {
    use wp_image_description_creator_params_v1::{
      Error, REQ_CREATE_SINCE, REQ_SET_MAX_CLL_SINCE, REQ_SET_MAX_FALL_SINCE,
      REQ_SET_PRIMARIES_NAMED_SINCE, REQ_SET_TF_NAMED_SINCE, Request,
    };
    let mut values = match state.try_lock() {
      Ok(values) => values,
      Err(fault) => {
        console_core_logging::warn!("compositor: could not read color parameters: {fault}");

        wire.post_error(Error::IncompleteSet, "parameters unavailable");
        return Ok(());
      }
    };
    let duplicate = match (wire.version(), request) {
      (
        REQ_SET_TF_NAMED_SINCE..,
        Request::SetTfNamed {
          tf: WEnum::Value(tf @ (TransferFunction::St2084Pq | TransferFunction::Srgb)),
        },
      ) => values.transfer.replace(tf).is_some(),
      (REQ_SET_TF_NAMED_SINCE.., Request::SetTfNamed { .. }) => {
        wire.post_error(Error::InvalidTf, "unsupported transfer");
        return Ok(());
      }
      (
        REQ_SET_PRIMARIES_NAMED_SINCE..,
        Request::SetPrimariesNamed {
          primaries: WEnum::Value(primaries @ (Primaries::Srgb | Primaries::Bt2020)),
        },
      ) => values.primaries.replace(primaries).is_some(),
      (REQ_SET_PRIMARIES_NAMED_SINCE.., Request::SetPrimariesNamed { .. }) => {
        wire.post_error(Error::InvalidPrimariesNamed, "unsupported primaries");
        return Ok(());
      }
      (REQ_SET_MAX_CLL_SINCE.., Request::SetMaxCll { max_cll }) => {
        values.max_cll.replace(max_cll).is_some()
      }
      (REQ_SET_MAX_FALL_SINCE.., Request::SetMaxFall { max_fall }) => {
        values.max_fall.replace(max_fall).is_some()
      }
      (REQ_CREATE_SINCE.., Request::Create { image_description }) => {
        let encoding = match (values.transfer, values.primaries) {
          (Some(TransferFunction::Srgb), Some(Primaries::Srgb)) => Encoding::Srgb,
          (Some(TransferFunction::St2084Pq), Some(Primaries::Bt2020)) => Encoding::Pq,
          (None, _) | (_, None) => {
            wire.post_error(Error::IncompleteSet, "missing transfer or primaries");
            return Ok(());
          }
          _ => {
            data.init(image_description, Description::Failed).failed(
              wp_image_description_v1::Cause::Unsupported,
              "unsupported color pair".to_owned(),
            );
            return Ok(());
          }
        };
        let Ok(identity) = encoding.identity();
        data
          .init(image_description, Description::Created(encoding))
          .ready(identity);
        return Ok(());
      }
      (_, _) => {
        wire.post_error(Error::UnsupportedFeature, "unsupported parameter");
        return Ok(());
      }
    };

    match Presence::from(duplicate) {
      Presence::Present => wire.post_error(Error::AlreadySet, "parameter already set"),
      Presence::Absent => {}
    }

    Ok(())
  }
}

impl HandleRequest<WpImageDescriptionV1, Description> for Desktop {
  fn request(
    desktop: &mut Self,
    wire: &WpImageDescriptionV1,
    request: wp_image_description_v1::Request,
    description: &Description,
    RequestContext { init: data, .. }: RequestContext<'_, '_>,
  ) -> Result<(), Never> {
    use wp_image_description_v1::{REQ_GET_INFORMATION_SINCE, Request};

    match (wire.version(), request) {
      (REQ_GET_INFORMATION_SINCE.., Request::GetInformation { information }) => match description
      {
        Description::Reported(color) => {
          let info = data.init(information, ());
          let Ok(primaries) = color.primaries();
          let Ok(transfer) = color.transfer();
          info.primaries_named(primaries);
          info.tf_named(transfer);

          let Ok(()) = Self::request_for_reported(color, &info);

          desktop.colors.pending_done.push(info);
        }
        Description::Created(_) => wire.post_error(
          wp_image_description_v1::Error::NoInformation,
          "client-created description",
        ),
        Description::Failed => wire.post_error(
          wp_image_description_v1::Error::NotReady,
          "failed description",
        ),
      },
      (_, _) => {}
    }

    Ok(())
  }
}

impl Desktop {
  fn request_for_reported(
    color: &Encoding,
    info: &WpImageDescriptionInfoV1,
  ) -> Result<(), Never> {
    match color {
      Encoding::Srgb => {
        info.primaries(
          640000, 330000, 300000, 600000, 150000, 60000, 312700, 329000,
        );
        info.luminances(2000, 80, 80);
      }
      Encoding::Pq => {
        info.primaries(
          708000, 292000, 170000, 797000, 131000, 46000, 312700, 329000,
        );
        info.luminances(0, 10000, 203);
      }
    }

    Ok(())
  }
}

impl HandleRequest<WpImageDescriptionInfoV1, ()> for Desktop {
  fn request(
    _: &mut Self,
    _: &WpImageDescriptionInfoV1,
    _: wp_image_description_info_v1::Request,
    _: &(),
    _: RequestContext<'_, '_>,
  ) -> Result<(), Never> {
    Ok(())
  }
}
