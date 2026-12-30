//! Opening and polling finish synchronously in the window driver. A stream
//! leaves this machine only through Release, including an unexpected open
//! reply. A frame and photo feedback belong to exactly one live stream.

use console_core_state_machine::{
  EffectDependencies, Never, Service, SingleEffectMachine, SingleTransition,
};

#[derive(Debug, Default, PartialEq, Eq)]
pub(super) enum Preview<S, F> {
  #[default]
  Opening,
  Unavailable(Problem),
  Waiting(S),
  Live {
    stream: S,
    frame: F,
    notice: Option<String>,
  },
  Closed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, console_core_words::Words)]
pub(super) enum Problem {
  #[words(message = "Couldn’t access a camera. Check its connection and permissions.")]
  Discovery,
  #[words(message = "No camera found. Connect a USB camera, then press Retry.")]
  Missing,
  #[words(message = "Couldn’t start the camera.")]
  Start,
  #[words(message = "Camera stopped. Check the connection or close other camera apps.")]
  Interrupted,
}

pub(super) enum Request<S, F> {
  Reset(Reset),
  Opened(S),
  Frame(F),
  Photo(String),
}

pub(super) enum Reset {
  Restart,
  Failed(Problem),
  Close,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Release<S>(pub(super) S);

impl<S> EffectDependencies for Release<S> {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[Service::Devices, Service::Process, Service::WorkQueue])
  }
}

type Turn<S, F> = SingleTransition<Preview<S, F>, Release<S>>;

#[doc = "Owner = Camera window"]
#[doc = "Lifetime = 1 preview session"]
#[doc = "Cost = 1 stream retained at most"]
#[doc = "Failure = A failed reset releases the stream and records the problem."]
#[doc = "Recovery = Restart enters the opening phase."]
#[doc = "Late events = An unexpected open releases its stream. Closed previews ignore frames and photo notices."]
#[doc = "Authorize Initialize by camera window -> Release"]
#[doc = "Authorize Opened by device opener -> Release"]
#[doc = "Authorize Reset by camera driver -> Release"]
#[doc = "Authorize Frame by stream reader -> none"]
#[doc = "Authorize Photo by photo capture -> none"]
impl<S, F> SingleEffectMachine for Preview<S, F> {
  type Input = ();
  type State = Self;
  type Request = Request<S, F>;
  type Effect = Release<S>;

  fn initialize((): &(), previous: Option<Self>) -> Result<Turn<S, F>, Never> {
    match previous {
      Some(old) => old.replace(Self::Opening),
      None => Ok(Turn {
        state: Self::Opening,
        effect: None,
      }),
    }
  }

  fn handle(state: Self, request: Self::Request) -> Result<Turn<S, F>, Never> {
    match (state, request) {
      (current, Request::Opened(stream)) => current.opened(stream),
      (Self::Closed, _) => Ok(Turn {
        state: Self::Closed,
        effect: None,
      }),
      (current, Request::Reset(reason)) => current.reset(reason),
      (current, Request::Frame(frame)) => current.received(frame),
      (current, Request::Photo(message)) => current.photo(message),
    }
  }
}

impl<S, F> Preview<S, F> {
  fn opened(self, stream: S) -> Result<Turn<S, F>, Never> {
    Ok(match self {
      Self::Opening => Turn {
        state: Self::Waiting(stream),
        effect: None,
      },
      Self::Waiting(_) | Self::Live { .. } | Self::Unavailable(_) | Self::Closed => Turn {
        state: self,
        effect: Some(Release(stream)),
      },
    })
  }

  fn reset(self, reason: Reset) -> Result<Turn<S, F>, Never> {
    let next = match reason {
      Reset::Restart => Self::Opening,
      Reset::Close => Self::Closed,
      Reset::Failed(problem) => Self::Unavailable(problem),
    };
    self.replace(next)
  }

  fn photo(mut self, message: String) -> Result<Turn<S, F>, Never> {
    match &mut self {
      Self::Live { notice, .. } => *notice = Some(message),
      Self::Waiting(_) | Self::Opening | Self::Unavailable(_) | Self::Closed => {}
    }

    Ok(Turn {
      state: self,
      effect: None,
    })
  }

  fn received(self, frame: F) -> Result<Turn<S, F>, Never> {
    let state = match self {
      Self::Waiting(stream) => Self::Live {
        stream,
        frame,
        notice: None,
      },
      Self::Live { stream, notice, .. } => Self::Live {
        stream,
        frame,
        notice,
      },
      Self::Opening | Self::Unavailable(_) | Self::Closed => self,
    };

    Ok(Turn {
      state,
      effect: None,
    })
  }

  fn replace(self, state: Self) -> Result<Turn<S, F>, Never> {
    let effect = match self {
      Self::Waiting(stream) | Self::Live { stream, .. } => Some(Release(stream)),
      Self::Opening | Self::Unavailable(_) | Self::Closed => None,
    };

    Ok(Turn { state, effect })
  }

  pub(super) fn stream(&mut self) -> Result<Option<&mut S>, Never> {
    Ok(match self {
      Self::Waiting(stream) | Self::Live { stream, .. } => Some(stream),
      Self::Opening | Self::Unavailable(_) | Self::Closed => None,
    })
  }

  pub(super) fn frame(&self) -> Result<Option<&F>, Never> {
    Ok(match self {
      Self::Live { frame, .. } => Some(frame),
      Self::Opening | Self::Waiting(_) | Self::Unavailable(_) | Self::Closed => None,
    })
  }

  pub(super) fn message(&self) -> Result<Option<&str>, Never> {
    Ok(match self {
      Self::Opening => Some("Opening camera…"),
      Self::Waiting(_) | Self::Closed => None,
      Self::Live { notice, .. } => notice.as_deref(),
      Self::Unavailable(problem) => {
        let Ok(message) = problem.message();
        Some(message)
      }
    })
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use Request::{Frame, Opened, Photo};

  type TestPreview = Preview<u8, u32>;

  #[test]
  fn a_photo_notice_survives_new_frames_but_never_a_camera_switch() {
    let mut preview = TestPreview::default();
    assert_eq!(TestPreview::apply_to(&mut preview, Opened(1)), Ok(None));
    assert_eq!(preview, Preview::Waiting(1));
    assert_eq!(preview.frame(), Ok(None));

    for request in [Frame(11), Photo(String::from("Saved")), Frame(12)] {
      assert_eq!(TestPreview::apply_to(&mut preview, request), Ok(None));
    }

    assert_eq!(preview.frame(), Ok(Some(&12)));
    assert_eq!(preview.message(), Ok(Some("Saved")));
    let switch = Request::Reset(Reset::Restart);
    assert_eq!(
      TestPreview::apply_to(&mut preview, switch),
      Ok(Some(Release(1)))
    );
    assert_eq!(preview, Preview::Opening);

    for request in [Frame(13), Photo(String::from("Late")), Opened(2), Frame(21)] {
      assert_eq!(TestPreview::apply_to(&mut preview, request), Ok(None));
    }

    assert_eq!(preview.frame(), Ok(Some(&21)));
    assert_eq!(preview.message(), Ok(None));
  }

  #[test]
  fn failure_releases_the_stream_even_before_its_first_frame_and_allows_retry() {
    for mut preview in [
      Preview::Waiting(7),
      Preview::Live {
        stream: 7,
        frame: 1,
        notice: None,
      },
    ] {
      let failed = Request::Reset(Reset::Failed(Problem::Interrupted));
      assert_eq!(
        TestPreview::apply_to(&mut preview, failed),
        Ok(Some(Release(7)))
      );
      assert_eq!(preview, Preview::Unavailable(Problem::Interrupted));
      assert_eq!(preview.frame(), Ok(None));
      assert_eq!(preview.stream(), Ok(None));

      for request in [Request::Reset(Reset::Restart), Opened(8)] {
        assert_eq!(TestPreview::apply_to(&mut preview, request), Ok(None));
      }

      assert_eq!(preview, Preview::Waiting(8));
    }
  }

  #[test]
  fn an_unexpected_stream_is_returned_to_the_driver_even_after_shutdown() {
    let mut preview = TestPreview::Waiting(1);
    assert_eq!(
      TestPreview::apply_to(&mut preview, Opened(2)),
      Ok(Some(Release(2)))
    );
    assert_eq!(preview, Preview::Waiting(1));
    let close = Request::Reset(Reset::Close);
    assert_eq!(
      TestPreview::apply_to(&mut preview, close),
      Ok(Some(Release(1)))
    );

    for request in [
      Request::Reset(Reset::Close),
      Request::Reset(Reset::Restart),
      Frame(42),
    ] {
      assert_eq!(TestPreview::apply_to(&mut preview, request), Ok(None));
      assert_eq!(preview, Preview::Closed);
    }

    assert_eq!(
      TestPreview::apply_to(&mut preview, Opened(3)),
      Ok(Some(Release(3)))
    );
    assert_eq!(preview, Preview::Closed);
  }
}
