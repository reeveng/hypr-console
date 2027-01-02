//! The supervisor lends read access to one frame endpoint and supplies
//! the live grant check and monotonic sample time for this caller.

use crate::frames::{Activity, Frames};
use console_core_time::Duration;
use console_program_contract::services::network_activity::{
  ByteCount, Bytes, Counters, Coverage, DisplayName, Failure, Interface, Kind, Link, Measurement,
  NetworkActivity, Record, Records, Sample, Scope,
};

pub struct LinkReader<'a, Check> {
  pub frames: &'a Frames,
  pub authorize: Check,
}

impl<Check: FnMut() -> Result<Duration, Failure>> NetworkActivity for LinkReader<'_, Check> {
  fn read(&mut self, offset: u32) -> Result<Sample, Failure> {
    let sampled_at = (self.authorize)()?;
    let activity = self.frames.activity().map_err(|_| Failure::Unavailable)?;
    let records = records_at(offset, &activity, sampled_at)?;
    (self.authorize)()?;
    Ok(Sample {
      scope: Scope::ServiceLink,
      sampled_at,
      generation: activity.generation,
      interfaces: Coverage::Observed,
      sockets: Coverage::Unavailable,
      owners: Coverage::Unavailable,
      firewall: Coverage::Unavailable,
      records,
      next: None,
    })
  }
}

fn records_at(
  offset: u32,
  activity: &Activity,
  sampled_at: Duration,
) -> Result<Records, Failure> {
  let mut records = Records::default();

  match offset {
    0 => {
      let link = Link {
        interface: Interface(0),
        name: DisplayName::from("Service Ethernet"),
        kind: Kind::Unknown,
        counters: Counters {
          generation: activity.generation,
          sampled_at,
          bytes: Bytes {
            received: ByteCount(activity.delivered.bytes),
            sent: ByteCount(activity.submitted.bytes),
          },
        },
        measurement: Measurement::Ethernet {
          completed: ByteCount(activity.completed.bytes),
        },
        change: None,
      };
      records
        .push(Record::Link(link))
        .map_err(|_| Failure::Unavailable)?;
    }
    1.. => {}
  }

  Ok(records)
}

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_effect::portable::Effect;
  use console_program_contract::services::network_activity::page;

  #[test]
  fn service_totals_do_not_imply_socket_visibility() -> Result<(), Failure> {
    let Ok(mut frames) = Frames::new(27);
    assert_eq!(frames.deliver(&[0; 64]), Ok(()));
    let mut reader = LinkReader {
      frames: &frames,
      authorize: || Ok(Duration::ZERO),
    };
    let sample = page(0).run(&mut reader)?;
    assert_eq!(sample.sockets, Coverage::Unavailable);
    assert_eq!(sample.generation, 27);

    let link = match &*sample.records {
      [Record::Link(link)] => link,
      _ => return Err(Failure::Unavailable),
    };

    assert_eq!(link.counters.bytes.received, ByteCount(64));
    let next = page(1).run(&mut reader)?;
    assert_eq!(next.records.len(), 0);
    Ok(())
  }

  #[test]
  fn revocation_before_delivery_stops_only_the_reader() {
    let Ok(mut frames) = Frames::new(2);
    let mut allowed = Some(Duration::ZERO);
    let mut reader = LinkReader {
      frames: &frames,
      authorize: move || allowed.take().ok_or(Failure::Denied),
    };
    assert_eq!(page(0).run(&mut reader), Err(Failure::Denied));
    assert_eq!(page(0).run(&mut reader), Err(Failure::Denied));
    assert_eq!(frames.deliver(&[0; 64]), Ok(()));
  }
}
