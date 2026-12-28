//! Exercise the concrete native providers through the contracts callers use.
use console_core_geometry::Size;
use console_core_never::Never;
use console_core_time::{Date, Duration, MonotonicClock};
use console_hypertext_transfer_client::{Method, Request, Response, Transport};
use console_kernel::handles::{
  Boot, ByteCount, CreatedProcess, HandleError, HandleValue, Kernel,
};
use console_operating_system_consoleos::{
  background_job::Job,
  calendar::{Calendar, Month, Utc},
  camera::Camera,
  descriptor_polling::{Interests, Wake, poll},
  file_watching::Watch,
  hypertext_transfer::{Failure, Origin},
  pixel_buffers::LinearLayout,
  process_groups::ProcessGroup,
  processes::Process,
  resource_usage,
  screen_capture::Surface,
  timers::Timer,
  wall_clock,
};
use console_operating_system_file_watching::{DirectoryWatch, FileInvalidation};
use console_program_contract::background_job::{Id, Name, Outcome, Status};
use console_program_contract::services::{
  Clock, Delivery, Grant,
  devices::{Capture, Sample},
  kernel::Fault,
};
use std::cell::Cell;

#[test]
fn stopping_a_process_group_refunds_the_reservation_and_invalidates_the_process()
-> Result<(), HandleError> {
  let mut boot = Kernel::boot(ByteCount(65536))?;
  let before = resource_usage::sample(&mut boot.kernel, boot.root, boot.root_job)?;
  let (group, child, handles) = start_child(&mut boot)?;
  assert_eq!(handles.len(), 1);
  group.stop(&mut boot.kernel)?;
  assert!(matches!(
    Process::bind(&mut boot.kernel, child.id),
    Err(HandleError::ProcessNotFound)
  ));
  let after = close_child(&mut boot, child)?;
  assert_eq!(after, before);
  Ok(())
}

fn start_child(
  boot: &mut Boot,
) -> Result<(ProcessGroup, CreatedProcess, Vec<HandleValue>), HandleError> {
  let group = ProcessGroup::reserve(&mut boot.kernel, boot.root, boot.root_job, ByteCount(8192))?;
  let child = group.launch(&mut boot.kernel)?;
  let mut owner = Process::bind(&mut boot.kernel, child.id)?;
  let handles = owner.handles()?;
  Ok((group, child, handles))
}

fn close_child(
  boot: &mut Boot,
  child: CreatedProcess,
) -> Result<resource_usage::Usage, HandleError> {
  let kernel = &mut boot.kernel;
  kernel.close(boot.root, child.channel)?;
  kernel.close(boot.root, child.process)?;
  resource_usage::sample(kernel, boot.root, boot.root_job)
}

#[test]
fn cancellation_cannot_consume_the_replacement_deadline() -> Result<(), Fault> {
  let mut timer = Timer::default();
  let first = timer.schedule(Duration::ZERO)?;
  let second = timer.schedule(Duration::from_secs(2))?;
  assert_eq!(timer.cancel_deadline(first), Err(Fault::Stale));
  assert_eq!(timer.advance(Duration::from_secs(1)), Ok(None));
  assert_eq!(timer.advance(Duration::ZERO), Err(Fault::Stale));
  assert_eq!(timer.advance(Duration::from_secs(2)), Ok(Some(second)));
  assert_eq!(timer.advance(Duration::from_secs(2)), Ok(None));
  assert_eq!(timer.cancel_deadline(second), Err(Fault::Stale));
  Ok(())
}

#[test]
fn only_interested_ready_descriptors_can_preempt_timeout() {
  let now = Duration::from_secs(1);
  let future = Some(Duration::from_secs(2));

  for interested in 0..16 {
    for ready in 0..16 {
      for (deadline, idle) in [
        (None, Wake::Park(None)),
        (Some(Duration::ZERO), Wake::Timeout),
        (Some(now), Wake::Timeout),
        (future, Wake::Park(future)),
      ] {
        let Ok(wake) = poll(Interests(interested), ready, now, deadline);
        let expected = match std::num::NonZeroU64::new(interested & ready) {
          Some(mask) => Wake::Ready(mask),
          None => idle,
        };
        assert_eq!(wake, expected);
      }
    }
  }
}

#[test]
fn stale_frames_and_grants_never_reach_a_reopened_camera() -> Result<(), Fault> {
  let Ok(mut camera) = Camera::bind(Grant(5), 720);
  assert_eq!(camera.start(Grant(6), 1080), Err(Fault::Denied));
  assert_eq!(camera.start(Grant(5), 1080), Err(Fault::Unsupported));
  let old = camera.start(Grant(5), 720)?;
  let sample = Sample {
    elapsed: Duration::ZERO,
    value: 7,
  };
  camera.deliver(old, sample)?;
  assert_eq!(camera.start(Grant(5), 720), Err(Fault::Busy));
  camera.stop(old)?;
  let next = camera.start(Grant(5), 720)?;
  assert_eq!(camera.deliver(old, sample), Err(Fault::Stale));
  assert_eq!(camera.stop(old), Err(Fault::Stale));
  assert_eq!(camera.sample(next), Ok(Delivery::CaughtUp));
  camera.deliver(next, sample)?;
  assert_eq!(camera.sample(next), Ok(Delivery::Fragment(sample)));
  assert_eq!(camera.sample(next), Ok(Delivery::CaughtUp));
  Ok(())
}

#[test]
fn capture_excludes_private_row_padding_and_honors_revocation() -> Result<(), Fault> {
  let layout = LinearLayout {
    size: Size {
      width: 1,
      height: 2,
    },
    stride: 8,
    offset: 4,
  };
  let Ok(mut frame) = Surface::bind(Grant(1), layout, b"skipabcdskipefgh");
  let mut output = [0; 8];
  assert_eq!(frame.capture(Grant(2), &mut output), Err(Fault::Denied));
  assert_eq!(output, [0; 8]);
  frame.capture(Grant(1), &mut output)?;
  assert_eq!(&output, b"abcdefgh");
  let Ok(()) = frame.revoke();
  assert_eq!(frame.capture(Grant(1), &mut output), Err(Fault::Stale));
  Ok(())
}

#[test]
fn one_directory_grant_coalesces_revisions() -> Result<(), Never> {
  let version = Cell::new(1);
  let Ok(watch) = Watch::open(&version);
  version.set(4);
  assert_eq!(watch.changed(&[]), Ok(None));
  assert_eq!(watch.changed(&[()]), Ok(Some(FileInvalidation::Rescan)));
  assert_eq!(watch.changed(&[()]), Ok(None));
  Ok(())
}

#[test]
fn a_job_has_one_terminal_result() -> Result<(), Fault> {
  let Ok(first) = Id::from_bits(1);
  let Ok(second) = Id::from_bits(2);
  let Ok(mut job) = Job::start(Name("index"), first);
  assert_eq!(job.settle(second, Outcome::Failed), Err(Fault::Stale));
  job.settle(first, Outcome::Succeeded)?;
  assert_eq!(job.settle(first, Outcome::Cancelled), Err(Fault::Stale));
  let Ok(status) = job.status();
  assert_eq!(
    status,
    Status::Finished {
      id: first,
      outcome: Outcome::Succeeded
    }
  );
  Ok(())
}

struct Time<'a>(&'a Cell<Duration>);

impl MonotonicClock for Time<'_> {
  type Instant = Duration;

  fn now(&self) -> Result<Duration, Never> {
    Ok(self.0.get())
  }
}

#[test]
fn the_calendar_handles_century_boundaries() {
  let elapsed = Cell::new(Duration::ZERO);
  let Ok(clock) = wall_clock::Clock::synchronize(Time(&elapsed), Duration::ZERO);
  let calendar = Utc(clock);

  for (seconds, year, month, day) in [
    (0, 1970, 1, 1),
    (951782400, 2000, 2, 29),
    (4107542400, 2100, 3, 1),
  ] {
    elapsed.set(Duration::from_secs(seconds));
    assert_eq!(calendar.today(), Ok(Date { year, month, day }));
  }

  let january = calendar.grid(Month {
    year: 1970,
    number: 1,
  });
  assert!(january.is_ok_and(|grid| {
    grid
      .weeks
      .first()
      .is_some_and(|row| row == &["", "", "", "1", "2", "3", "4"])
  }));
}

struct Endpoint(u32);

impl Transport for Endpoint {
  type Error = Never;

  fn exchange(&mut self, _: Request<'_>) -> Result<Response, Never> {
    self.0 = self.0.wrapping_add(1);
    Ok(Response {
      status: 200,
      body: vec![1],
    })
  }
}

#[test]
fn denied_requests_never_touch_the_transport() {
  let mut connection = Origin {
    origin: "https://example.test",
    limit: 32,
    transport: Endpoint(0),
  };
  let valid = Request {
    origin: connection.origin,
    target: "/records",
    method: Method::Get,
    content_type: "application/json",
    authorization: None,
    body: &[],
    response_limit: 32,
  };

  for request in [
    Request {
      origin: "https://different.test",
      ..valid
    },
    Request {
      target: "/../admin",
      ..valid
    },
    Request {
      target: "//other",
      ..valid
    },
    Request {
      content_type: "text\r\nheader",
      ..valid
    },
    Request {
      response_limit: 33,
      ..valid
    },
  ] {
    assert!(matches!(
      connection.exchange(request),
      Err(Failure::Denied | Failure::Limit)
    ));
  }

  assert_eq!(connection.transport.0, 0);
  assert!(matches!(
    connection.exchange(valid),
    Ok(Response { status: 200, .. })
  ));
  assert_eq!(connection.transport.0, 1);
}
