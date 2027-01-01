//! A single worker owns the Vulkan queue for the lifetime of the card.
//! Only owned scene data and the writable buffer cross the thread boundary.
//! The Wayland thread keeps the client leases and sole authority to flip.

use super::{Scene, Vulkan};
use crate::{Outcome, Target};
use console_core_effect_hosted::{Exit, Fiber};
use console_core_geometry::Bounds;
use console_core_never::Never;
use console_core_time::Duration;
use console_operating_system_descriptors::{notification_pipe, read_available, write_available};
use console_program_lifetime::threads::LocalThreads;
use std::io;
use std::os::fd::AsFd;
use std::sync::mpsc::{Receiver, SyncSender, TryRecvError, sync_channel};

pub(super) struct Job {
  pub scene: Scene,
  pub target: Target,
}

type Reply = (Scene, io::Result<Outcome>);

pub(super) struct Queue {
  // Close the mailbox before joining. Keep the receiver and pipe open
  // through the join so an outstanding job can always publish its result.
  sender: SyncSender<Job>,
  _worker: Fiber<SyncSender<Job>, (), Never>,
  replies: Receiver<Reply>,
  pub wake: io::PipeReader,
}

impl Job {
  fn execute(&self, device: &mut Vulkan) -> io::Result<Outcome> {
    let Some(regions) = self.target.regions else {
      return Ok(Outcome::Complete);
    };
    let submitted = device.submit_display_job(
      &self.scene,
      self.target.descriptor.as_fd(),
      self.target.layout,
      self.target.transform,
      regions,
    );
    match submitted {
      Ok(()) => {
        device.finish_display()?;
        Ok(Outcome::Complete)
      }
      Err(fault) => {
        console_core_logging::debug!("compositor: display submission refused: {fault}");
        Ok(Outcome::Refused)
      }
    }
  }
}

impl Queue {
  pub(super) fn open(mut device: Vulkan) -> io::Result<Self> {
    Self::start(move |job| job.execute(&mut device))
  }

  fn start(
    mut render: impl FnMut(&Job) -> io::Result<Outcome> + Send + 'static,
  ) -> io::Result<Self> {
    let (wake, signal) = notification_pipe()?;
    let (sender, jobs) = sync_channel::<Job>(1);
    let (finished, replies) = sync_channel(1);
    let work = Fiber::start(sender.clone(), move || {
      for mut job in jobs {
        let outcome = render(&job);
        let Ok(()) = job.scene.reset(Bounds::default());
        if finished.try_send((job.scene, outcome)).is_err() {
          break;
        }
        if write_available(&signal, &[1]).is_err() {
          break;
        }
      }
      Exit::Success(())
    });
    let worker = LocalThreads::run(work)?;
    Ok(Self {
      sender,
      _worker: worker,
      replies,
      wake,
    })
  }

  pub(super) fn submit(&self, job: Job) -> Result<(), Scene> {
    self.sender.try_send(job).map_err(|failure| match failure {
      std::sync::mpsc::TrySendError::Full(job)
      | std::sync::mpsc::TrySendError::Disconnected(job) => job.scene,
    })
  }

  pub(super) fn ready(&self) -> io::Result<Reply> {
    let _notification = read_available(&self.wake, &mut [0; 64])?;
    self.replies.try_recv().map_err(|fault| match fault {
      TryRecvError::Empty => io::Error::from(io::ErrorKind::WouldBlock),
      TryRecvError::Disconnected => io::Error::from(io::ErrorKind::BrokenPipe),
    })
  }

  pub(super) fn finish(&self, budget: Duration) -> io::Result<Reply> {
    use console_operating_system::Effect;
    use console_operating_system::descriptor_wait::{LocalPolling, Wake, wait};
    use console_operating_system_descriptors::{Conditions, WatchSource};
    let mut sources = [WatchSource::from((&self.wake, Conditions::READABLE))];
    match wait(&mut sources, Some(budget)).run(&mut LocalPolling)? {
      Wake::Ready => self.ready(),
      Wake::TimedOut => Err(io::Error::from(io::ErrorKind::TimedOut)),
      Wake::Interrupted => Err(io::Error::from(io::ErrorKind::Interrupted)),
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::{DisplayQueue, LinearLayout};
  use console_core_geometry::Size;
  use console_core_screen_orientation::Transform;
  use console_operating_system::vulkan::DeviceSelection;

  #[test]
  #[ignore = "requires a Vulkan device or a configured software Vulkan driver"]
  fn vulkan_worker_notifies_once_per_job_and_can_recover_from_refusal() -> io::Result<()> {
    use console_operating_system::Effect;
    use console_operating_system::descriptor_wait::{LocalPolling, Wake, wait};
    use console_operating_system_descriptors::{Conditions, WatchSource};

    let device = Vulkan::open(DeviceSelection::Any)?;
    let Ok(scene) = device.scene(Bounds::default());
    let (permit, resume) = sync_channel(1);
    let queue = Queue::start(move |_| {
      resume
        .recv_timeout(Duration::from_secs(3))
        .map_err(io::Error::other)
    })?;
    let mut display = super::super::Display {
      worker: queue,
      recording: Some(scene),
    };
    let (reader, input) = notification_pipe()?;
    for expected in [Outcome::Refused, Outcome::Complete] {
      let Ok(clip) = Bounds::new(0, 0, 1, 1);
      display.record(clip)?.fill(clip, [0; 3])?;
      let target = Target {
        descriptor: reader.as_fd().try_clone_to_owned()?,
        layout: LinearLayout {
          size: Size {
            width: 1,
            height: 1,
          },
          stride: 4,
          offset: 0,
        },
        transform: Transform::Normal,
        regions: None,
      };
      display.submit(target)?;
      assert!(
        matches!(display.record(clip), Err(error) if error.kind() == io::ErrorKind::WouldBlock)
      );
      assert!(matches!(display.ready(), Err(error) if error.kind() == io::ErrorKind::WouldBlock));
      assert!(
        matches!(display.finish(Duration::ZERO), Err(error) if error.kind() == io::ErrorKind::TimedOut)
      );
      // A stalled producer must leave the input descriptor independently serviceable.
      let mut watched = [
        WatchSource::from((&reader, Conditions::READABLE)),
        WatchSource::from((display.wake(), Conditions::READABLE)),
      ];
      let _sent = write_available(&input, &[1])?;
      assert!(matches!(
        wait(&mut watched, Some(Duration::ZERO)).run(&mut LocalPolling)?,
        Wake::Ready
      ));
      assert_eq!(watched[0].observed, Conditions::READABLE);
      assert_eq!(watched[1].observed, Conditions::EMPTY);
      let _received = read_available(&reader, &mut [0])?;
      permit.try_send(expected).map_err(io::Error::other)?;
      assert_eq!(display.finish(Duration::from_secs(2))?, expected);
      assert!(matches!(display.ready(), Err(error) if error.kind() == io::ErrorKind::WouldBlock));
    }
    Ok(())
  }
}
