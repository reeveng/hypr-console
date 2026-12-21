//! Browser scans publish each outcome before starting a coalesced follow-up.

use std::io;

use console_core_state_machine::Service;
use console_core_state_machine::refresh::{Policy, Publish, Refresh};

use crate::download_catalog::Catalog;

pub(crate) type DownloadRefresh = Refresh<io::Result<Catalog>>;

pub(crate) const POLICY: Policy = Policy {
  publish: Publish::Each,
  reading: &[Service::FileSystem],
  publishing: &[Service::Display],
};

#[cfg(test)]
mod tests {
  use super::*;
  use console_core_state_machine::refresh::{Effect, Request};
  use console_core_state_machine::{Machine, Never};

  fn complete() -> Result<Request<io::Result<Catalog>>, Never> {
    Ok(Request::Completed(Err(io::Error::other(
      "sample scan result",
    ))))
  }

  #[test]
  fn multiple_changes_during_a_scan_queue_one_follow_up() {
    let Ok(initial) = DownloadRefresh::initial_transition(&POLICY, None);
    let Ok(scanning) = DownloadRefresh::transition(initial.state, Request::Refresh);
    assert!(matches!(
      scanning.effects.as_slice(),
      [Effect::Read([Service::FileSystem])]
    ));
    let Ok(changed) = DownloadRefresh::transition(scanning.state, Request::Refresh);
    let Ok(changed_again) = DownloadRefresh::transition(changed.state, Request::Refresh);
    assert!(changed.effects.is_empty());
    assert!(changed_again.effects.is_empty());

    let Ok(report) = complete();
    let Ok(follow_up) = DownloadRefresh::transition(changed_again.state, report);
    assert!(matches!(
      follow_up.effects.as_slice(),
      [
        Effect::Publish([Service::Display], Err(_scan_failed)),
        Effect::Read([Service::FileSystem])
      ]
    ));
    let Ok(report_2) = complete();
    let Ok(finished) = DownloadRefresh::transition(follow_up.state, report_2);
    assert!(matches!(
      finished.effects.as_slice(),
      [Effect::Publish([Service::Display], Err(_scan_failed))]
    ));
    let Ok(next) = DownloadRefresh::transition(finished.state, Request::Refresh);
    assert!(matches!(
      next.effects.as_slice(),
      [Effect::Read([Service::FileSystem])]
    ));
  }
}
