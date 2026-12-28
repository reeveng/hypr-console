//! Associate presentation promises with a surface commit and its submitted frame.

use super::{Desktop, Presence, output::Announcements};
use crate::protocol::{HandleRequest, RequestContext, unsupported_request};
use console_compositor_core::output::OutputId;
use console_core_iteration::reject::*;
use console_core_never::Never;
use console_core_number_conversion::fitted;
use console_core_time::Duration;
use console_operating_system::wayland::protocols::wp::presentation_time::server::{
  wp_presentation::{self, WpPresentation},
  wp_presentation_feedback::{self, WpPresentationFeedback},
};
use console_operating_system::wayland::server::backend::ObjectId;
use console_operating_system::wayland::server::{
  Client, DataInit, DisplayHandle, GlobalDispatch, New, Resource,
};
use std::collections::HashMap;
use std::num::NonZeroU32;

const LINUX_MONOTONIC_CLOCK: u32 = 1;
const REQUESTS_PER_SURFACE: u64 = 64;
const UNKNOWN_REFRESH_INTERVAL: u32 = 0;

#[derive(Default)]
pub struct Feedbacks(HashMap<ObjectId, SurfaceFeedback>);

#[derive(Default)]
struct SurfaceFeedback {
  requested: Vec<WpPresentationFeedback>,
  cached: Option<Vec<WpPresentationFeedback>>,
  applied: Vec<WpPresentationFeedback>,
}

#[derive(Default)]
pub struct Submitted(Vec<(OutputId, WpPresentationFeedback)>);

pub enum Retrace {
  #[cfg(feature = "kms")]
  Display(u64),
  Virtual,
}

pub struct Presented {
  pub timestamp: Duration,
  pub refresh_millihertz: Option<NonZeroU32>,
  pub retrace: Retrace,
}

pub fn register(display: &DisplayHandle) -> Result<(), Never> {
  let _global = display.create_global::<Desktop, WpPresentation, ()>(1, ());

  Ok(())
}

impl Feedbacks {
  fn request(&mut self, surface: ObjectId, wire: WpPresentationFeedback) -> Result<(), Never> {
    let requested = &mut self.0.entry(surface).or_default().requested;
    let Ok(count) = fitted::<_, u64>(requested.len());

    match count {
      ..REQUESTS_PER_SURFACE => requested.push(wire),
      REQUESTS_PER_SURFACE.. => wire.discarded(),
    }

    Ok(())
  }

  pub fn committed(&mut self, surface: &ObjectId) -> Result<(), Never> {
    match self.0.get_mut(surface) {
      Some(state) => {
        let discarded = state.cached.replace(std::mem::take(&mut state.requested));

        discard(discarded.into_iter().flatten())
      }
      None => Ok(()),
    }
  }

  pub fn applied(&mut self, surface: &ObjectId) -> Result<(), Never> {
    let replaced = self.0.get_mut(surface).and_then(|state| {
      let committed = state.cached.take()?;

      Some(std::mem::replace(&mut state.applied, committed))
    });

    discard(replaced.into_iter().flatten())
  }

  pub fn forget(&mut self, surface: &ObjectId) -> Result<(), Never> {
    match self.0.remove(surface) {
      Some(SurfaceFeedback {
        requested,
        cached,
        applied,
      }) => discard(
        requested
          .into_iter()
          .chain(cached.into_iter().flatten())
          .chain(applied),
      ),
      None => Ok(()),
    }
  }

  pub(super) fn submit(
    &mut self,
    outputs: &Announcements,
    order: impl Iterator<Item = OutputId>,
  ) -> Result<Submitted, Never> {
    let mut submitted = Vec::new();

    match Presence::from(self.0.values().any(|state| !state.applied.is_empty())) {
      Presence::Absent => return Ok(Submitted(submitted)),
      Presence::Present => {}
    }

    for output in order {
      let Ok(()) = self.submit_for_order(outputs, &mut submitted, output);
    }

    Ok(Submitted(submitted))
  }

  fn submit_for_order(
    &mut self,
    outputs: &Announcements,
    submitted: &mut Vec<(OutputId, WpPresentationFeedback)>,
    output: OutputId,
  ) -> Result<(), Never> {
    let Ok(shown) = outputs.visible_surfaces(output);

    for surface in shown {
      match self.0.get_mut(surface) {
        Some(state) => submitted.extend(state.applied.drain(..).map(|wire| (output, wire))),
        None => {}
      }
    }

    Ok(())
  }

  #[cfg(feature = "kms")]
  pub(super) fn discard_hidden(
    &mut self,
    outputs: &Announcements,
    waiting: impl Iterator<Item = OutputId>,
  ) -> Result<(), Never> {
    let deferred: std::collections::HashSet<_> = waiting
      .flat_map(|output| {
        let Ok(shown) = outputs.visible_surfaces(output);
        shown
      })
      .collect();
    self.0.retain(
      |surface, state| match Presence::from(deferred.contains(surface)) {
        Presence::Present => true,
        Presence::Absent => {
          let Ok(()) = discard(state.applied.drain(..));
          !matches!((state.requested.len(), &state.cached), (0, None))
        }
      },
    );
    Ok(())
  }

  pub fn discard_unsubmitted(&mut self) -> Result<(), Never> {
    self.0.retain(|_, state| {
      let Ok(()) = discard(state.applied.drain(..));

      !matches!((state.requested.len(), &state.cached), (0, None))
    });

    Ok(())
  }
}

impl Desktop {
  fn request_presentation_feedback(
    &mut self,
    id: ObjectId,
    wire: WpPresentationFeedback,
  ) -> Result<(), Never> {
    let Ok(surface) = self.surface_ref(&id);

    match Presence::from(surface.is_some()) {
      Presence::Present => self.feedback.request(id, wire),
      Presence::Absent => {
        wire.discarded();

        Ok(())
      }
    }
  }
}

impl Submitted {
  pub fn presented(
    mut self,
    desktop: &Desktop,
    timing: impl Fn(OutputId) -> Option<Presented>,
  ) -> Result<(), Never> {
    let submitted = std::mem::take(&mut self.0);

    for group in submitted.chunk_by(|(before, _), (after, _)| before == after) {
      let output = match group {
        [(output, _), ..] => *output,
        [] => continue,
      };
      let mut wires = group
        .iter()
        .map(|(_, wire)| wire)
        .reject(|wire| !wire.is_alive())
        .peekable();

      match Presence::from(wires.peek().is_some()) {
        Presence::Absent => continue,
        Presence::Present => {}
      }

      match timing(output) {
        Some(stamp) => {
          let Ok(()) = stamp.send(desktop, output, wires);
        }
        None => {
          for wire in wires {
            wire.discarded();
          }
        }
      }
    }

    Ok(())
  }
}

impl Drop for Submitted {
  fn drop(&mut self) {
    let Ok(()) = discard(self.0.drain(..).map(|(_, wire)| wire));
  }
}

impl Presented {
  fn send<'feedback>(
    self,
    desktop: &Desktop,
    output: OutputId,
    wires: impl Iterator<Item = &'feedback WpPresentationFeedback>,
  ) -> Result<(), Never> {
    let seconds = self.timestamp.as_secs();
    let (sequence, flags) = match self.retrace {
      #[cfg(feature = "kms")]
      Retrace::Display(sequence) => (sequence, wp_presentation_feedback::Kind::Vsync),
      Retrace::Virtual => (0, wp_presentation_feedback::Kind::empty()),
    };
    let Ok(refresh) = refresh_interval(self.refresh_millihertz);
    let Ok((high_seconds, low_seconds)) = split(seconds);
    let Ok((high_sequence, low_sequence)) = split(sequence);
    let nanos = self.timestamp.subsec_nanos();

    for wire in wires {
      let Ok(()) = desktop.send_presentation_output(output, wire);
      wire.presented(
        high_seconds,
        low_seconds,
        nanos,
        refresh,
        high_sequence,
        low_sequence,
        flags,
      );
    }

    Ok(())
  }
}

fn refresh_interval(millihertz: Option<NonZeroU32>) -> Result<u32, Never> {
  let rate = match millihertz {
    Some(rate) => rate,
    None => return Ok(UNKNOWN_REFRESH_INTERVAL),
  };
  let interval = 1_000_000_000_000_u64.div_euclid(u64::from(rate.get()));

  Ok(match u32::try_from(interval) {
    Ok(wire_interval) => wire_interval,
    Err(_out_of_range) => UNKNOWN_REFRESH_INTERVAL,
  })
}

fn split(value: u64) -> Result<(u32, u32), Never> {
  let [high_a, high_b, high_c, high_d, low_a, low_b, low_c, low_d] = value.to_be_bytes();
  let high = u32::from_be_bytes([high_a, high_b, high_c, high_d]);
  let low = u32::from_be_bytes([low_a, low_b, low_c, low_d]);

  Ok((high, low))
}

fn discard(wires: impl IntoIterator<Item = WpPresentationFeedback>) -> Result<(), Never> {
  for wire in wires.into_iter().reject(|item| !Resource::is_alive(item)) {
    wire.discarded();
  }

  Ok(())
}

impl GlobalDispatch<WpPresentation, ()> for Desktop {
  fn bind(
    _: &mut Self,
    _: &DisplayHandle,
    _: &Client,
    wire: New<WpPresentation>,
    _: &(),
    data: &mut DataInit<'_, Self>,
  ) {
    data.init(wire, ()).clock_id(LINUX_MONOTONIC_CLOCK);
  }
}

impl HandleRequest<WpPresentation, ()> for Desktop {
  fn request(
    desktop: &mut Self,
    wire: &WpPresentation,
    request: wp_presentation::Request,
    _: &(),
    RequestContext { init: data, .. }: RequestContext<'_, '_>,
  ) -> Result<(), Never> {
    use wp_presentation::{REQ_DESTROY_SINCE, REQ_FEEDBACK_SINCE, Request};

    let opcode = request.opcode();

    match (wire.version(), request) {
      (REQ_DESTROY_SINCE.., Request::Destroy) => {}
      (REQ_FEEDBACK_SINCE.., Request::Feedback { surface, callback }) => {
        let promise = data.init(callback, ());
        let Ok(()) = desktop.request_presentation_feedback(surface.id(), promise);
      }
      (_, _) => {
        let Ok(()) = unsupported_request(wire, opcode);
      }
    }

    Ok(())
  }
}

impl HandleRequest<WpPresentationFeedback, ()> for Desktop {
  fn request(
    _: &mut Self,
    _: &WpPresentationFeedback,
    _: wp_presentation_feedback::Request,
    _: &(),
    _: RequestContext<'_, '_>,
  ) -> Result<(), Never> {
    Ok(())
  }
}
