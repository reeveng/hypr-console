//! Browser scans publish each outcome before starting a coalesced follow-up.

use std::io;

use console_core_state_machine::Service;
use console_core_state_machine::refresh::{Policy, Publish, Refresh};

use crate::download_catalogue::Catalogue;

pub(crate) type DownloadRefresh = Refresh<io::Result<Catalogue>>;

pub(crate) const POLICY: Policy = Policy {
  publish: Publish::Each,
  reading: &[Service::FileSystem],
  publishing: &[Service::Display],
};

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_state_machine::MultiEffectMachine;
  use console_core_state_machine::refresh::{Effect, ReadId, Request};

  #[test]
  fn multiple_changes_during_a_scan_queue_one_follow_up() {
    let Ok(initial) = DownloadRefresh::initial_transition(&POLICY, None);
    let Ok(scanning) = DownloadRefresh::transition(initial.state, Request::Refresh(ReadId(1)));
    assert!(matches!(
      scanning.effects.as_slice(),
      [Effect::Read(_, [Service::FileSystem])]
    ));
    let Ok(changed) = DownloadRefresh::transition(scanning.state, Request::Refresh(ReadId(2)));
    let Ok(changed_again) =
      DownloadRefresh::transition(changed.state, Request::Refresh(ReadId(3)));
    assert!(changed.effects.is_empty());
    assert!(changed_again.effects.is_empty());

    let report = Request::Completed(ReadId(1), Err(io::Error::other("initial scan failed")));
    let Ok(follow_up) = DownloadRefresh::transition(changed_again.state, report);
    assert!(matches!(
      follow_up.effects.as_slice(),
      [
        Effect::Publish([Service::Display], Err(_scan_failed)),
        Effect::Read(_, [Service::FileSystem])
      ]
    ));
    let report_2 = Request::Completed(ReadId(3), Err(io::Error::other("follow-up scan failed")));
    let Ok(finished) = DownloadRefresh::transition(follow_up.state, report_2);
    assert!(matches!(
      finished.effects.as_slice(),
      [Effect::Publish([Service::Display], Err(_scan_failed))]
    ));
    let Ok(next) = DownloadRefresh::transition(finished.state, Request::Refresh(ReadId(4)));
    assert!(matches!(
      next.effects.as_slice(),
      [Effect::Read(_, [Service::FileSystem])]
    ));
  }
}
