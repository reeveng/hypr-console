//! Bind the advertised graphics formats and translate client requests into buffer imports.
use crate::desktop::Desktop;
use crate::protocol::{HandleRequest, RequestContext, unsupported_request};
use console_compositor_wayland_buffers::graphics::{
  CreationFault, Format, Importer, Plane, ResourceBuffer,
};
use console_core_geometry::Size;
use console_core_never::Never;
use console_operating_system::wayland::protocols::wp::linux_dmabuf::zv1::server::{
  zwp_linux_buffer_params_v1::{self, Error, ZwpLinuxBufferParamsV1},
  zwp_linux_dmabuf_feedback_v1::{self, ZwpLinuxDmabufFeedbackV1},
  zwp_linux_dmabuf_v1::{self, ZwpLinuxDmabufV1},
};
use console_operating_system::wayland::server::backend::ClientId;
use console_operating_system::wayland::server::protocol::wl_buffer::WlBuffer;
use console_operating_system::wayland::server::{
  Client, DataInit, DisplayHandle, GlobalDispatch, New, Resource,
};

pub fn register(
  desktop: &mut Desktop,
  display: &DisplayHandle,
  importer: Option<Box<dyn Importer>>,
) -> Result<(), Never> {
  if let Some(adapter) = importer {
    let Ok(advertised) = desktop.imports.install(adapter);
    if let Some((version, formats)) = advertised {
      let _global = display.create_global::<Desktop, ZwpLinuxDmabufV1, _>(version, formats);
    }
  }
  Ok(())
}

impl HandleRequest<ZwpLinuxDmabufFeedbackV1, ()> for Desktop {
  fn request(
    _: &mut Self,
    wire: &ZwpLinuxDmabufFeedbackV1,
    request: zwp_linux_dmabuf_feedback_v1::Request,
    _: &(),
    _: RequestContext<'_, '_>,
  ) -> Result<(), Never> {
    match request {
      zwp_linux_dmabuf_feedback_v1::Request::Destroy => Ok(()),
      _ => unsupported_request(wire, request.opcode()),
    }
  }
}

impl GlobalDispatch<ZwpLinuxDmabufV1, Vec<Format>> for Desktop {
  fn bind(
    _: &mut Self,
    _: &DisplayHandle,
    _: &Client,
    resource: New<ZwpLinuxDmabufV1>,
    formats: &Vec<Format>,
    data: &mut DataInit<'_, Self>,
  ) {
    let wire = data.init(resource, ());

    match wire.version() {
      0..=2 | 4.. => {}
      3 => {
        for &format in formats {
          let Ok(code) = format.code();
          wire.modifier(code, 0, 0);
        }
      }
    }
  }
}

impl HandleRequest<ZwpLinuxDmabufV1, ()> for Desktop {
  fn request(
    desktop: &mut Self,
    wire: &ZwpLinuxDmabufV1,
    request: zwp_linux_dmabuf_v1::Request,
    _: &(),
    RequestContext { init: data, .. }: RequestContext<'_, '_>,
  ) -> Result<(), Never> {
    use zwp_linux_dmabuf_v1::{REQ_CREATE_PARAMS_SINCE, REQ_DESTROY_SINCE, Request};
    let opcode = request.opcode();

    match (wire.version(), request) {
      (REQ_DESTROY_SINCE.., Request::Destroy) => {}
      (4.., Request::GetDefaultFeedback { id } | Request::GetSurfaceFeedback { id, .. }) => {
        let feedback = data.init(id, ());
        let Ok(()) = desktop.imports.send_feedback(&feedback);
      }
      (REQ_CREATE_PARAMS_SINCE.., Request::CreateParams { params_id }) => {
        let parameters = data.init(params_id, ());
        let Ok(()) = desktop.imports.begin(&parameters);
      }
      (_, _) => {
        let Ok(()) = unsupported_request(wire, opcode);
      }
    }

    Ok(())
  }
}

impl HandleRequest<ZwpLinuxBufferParamsV1, ()> for Desktop {
  fn request(
    desktop: &mut Self,
    wire: &ZwpLinuxBufferParamsV1,
    request: zwp_linux_buffer_params_v1::Request,
    _: &(),
    RequestContext {
      client,
      display,
      init: data,
    }: RequestContext<'_, '_>,
  ) -> Result<(), Never> {
    use zwp_linux_buffer_params_v1::{
      REQ_ADD_SINCE, REQ_CREATE_IMMED_SINCE, REQ_CREATE_SINCE, REQ_DESTROY_SINCE, Request,
    };
    let opcode = request.opcode();

    match (wire.version(), request) {
      (REQ_DESTROY_SINCE.., Request::Destroy) => {}
      (
        REQ_ADD_SINCE..,
        Request::Add {
          fd,
          plane_idx,
          offset,
          stride,
          modifier_hi,
          modifier_lo,
        },
      ) => {
        let modifier = u64::from(modifier_hi).wrapping_shl(32) | u64::from(modifier_lo);
        let plane = Plane {
          descriptor: fd,
          stride,
          offset,
          modifier,
        };

        let added = desktop.imports.add(wire, plane_idx, plane);

        match added {
          Ok(()) => {}
          Err(CreationFault::Protocol(code, message)) => wire.post_error(code, message),
          Err(CreationFault::Rejected(fault)) => {
            wire.post_error(Error::InvalidWlBuffer, fault.to_string())
          }
        }
      }
      (
        REQ_CREATE_SINCE..,
        Request::Create {
          width,
          height,
          format,
          flags,
        },
      ) => match desktop
        .imports
        .import(wire, Size { width, height }, format, flags)
      {
        Ok(imported) => match client.create_resource::<WlBuffer, _, Desktop>(
          display,
          1,
          ResourceBuffer::Imported(imported),
        ) {
          Ok(buffer) => wire.created(&buffer),
          Err(_client_gone) => wire.failed(),
        },
        Err(CreationFault::Protocol(code, message)) => wire.post_error(code, message),
        Err(CreationFault::Rejected(fault)) => {
          console_core_logging::debug!("compositor: graphics buffer import failed: {fault}");
          wire.failed();
        }
      },
      (
        REQ_CREATE_IMMED_SINCE..,
        Request::CreateImmed {
          buffer_id,
          width,
          height,
          format,
          flags,
        },
      ) => match desktop
        .imports
        .import(wire, Size { width, height }, format, flags)
      {
        Ok(imported) => {
          let _bound = data.init(buffer_id, ResourceBuffer::Imported(imported));
        }
        Err(creation_failed) => {
          let _rejected = data.init(buffer_id, ResourceBuffer::Rejected);

          match creation_failed {
            CreationFault::Protocol(code, message) => wire.post_error(code, message),
            CreationFault::Rejected(fault) => {
              wire.post_error(Error::InvalidWlBuffer, fault.to_string())
            }
          }
        }
      },
      (_, _) => {
        let Ok(()) = unsupported_request(wire, opcode);
      }
    }

    Ok(())
  }

  fn destroyed(
    desktop: &mut Self,
    _: ClientId,
    wire: &ZwpLinuxBufferParamsV1,
    _: &(),
  ) -> Result<(), Never> {
    let Ok(()) = desktop.imports.forget(wire);

    Ok(())
  }
}

impl HandleRequest<WlBuffer, ResourceBuffer> for Desktop {
  fn request(
    _: &mut Self,
    _: &WlBuffer,
    _: console_operating_system::wayland::server::protocol::wl_buffer::Request,
    _: &ResourceBuffer,
    _: RequestContext<'_, '_>,
  ) -> Result<(), Never> {
    Ok(())
  }
}

#[cfg(test)]
mod tests;
