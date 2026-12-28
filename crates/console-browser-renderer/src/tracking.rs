//! The desktop workers share a small local list of tracking hosts. Each entry
//! includes its subdomains. Match a parsed DNS name, never a whole URL.

use console_core_never::Never;

pub const HOSTS: &[&str] = &[
  "adnxs.com",
  "adsrvr.org",
  "analytics.tiktok.com",
  "bat.bing.com",
  "clarity.ms",
  "doubleclick.net",
  "google-analytics.com",
  "googleadservices.com",
  "googlesyndication.com",
  "hotjar.com",
  "hotjar.io",
  "scorecardresearch.com",
];

#[path = "../../../generated/console-browser-scripts/privacy.rs"]
mod policy;
pub use policy::{SCRIPT, SIGNATURES, TITLE_BINDING, TRACKERS};
pub(crate) use policy::{
  YOUTUBE_FEATURE, YOUTUBE_FIELDS, YOUTUBE_HOSTS, YOUTUBE_PATHS, YOUTUBE_SHORT_HOSTS,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Access {
  Allow,
  Block,
}

impl From<bool> for Access {
  fn from(listed: bool) -> Self {
    match listed {
      true => Self::Block,
      false => Self::Allow,
    }
  }
}

pub fn access(host: &str) -> Result<Access, Never> {
  let name = host.trim_end_matches('.');
  let listed = HOSTS.iter().any(|domain| {
    name
      .len()
      .checked_sub(domain.len())
      .and_then(|offset| name.split_at_checked(offset))
      .is_some_and(|(prefix, suffix)| match prefix.as_bytes().last() {
        None | Some(b'.') => suffix.eq_ignore_ascii_case(domain),
        Some(_) => false,
      })
  });
  Ok(Access::from(listed))
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn every_entry_is_a_literal_host_with_its_own_subdomains() {
    for domain in HOSTS {
      assert!(domain.contains('.'));
      assert!(domain.split('.').all(|label| {
        match label {
          "" => false,
          _ => label
            .bytes()
            .all(|byte| matches!(byte, b'a'..=b'z' | b'0'..=b'9' | b'-')),
        }
      }));
      assert_eq!(access(domain), Ok(Access::Block));
      assert_eq!(access(&format!("sub.{domain}.")), Ok(Access::Block));
      assert_eq!(access(&format!("other{domain}")), Ok(Access::Allow));
      assert_eq!(access(&format!("{domain}.example")), Ok(Access::Allow));
    }
  }

  #[test]
  fn case_and_host_boundaries_are_independent_of_the_page_address() {
    assert_eq!(access("A.B.GoOgLe-AnALyTiCs.CoM."), Ok(Access::Block));

    for host in [
      "",
      "127.0.0.1",
      "[::1]",
      "bing.com",
      "www.tiktok.com",
      "éoubleclick.net",
    ] {
      assert_eq!(access(host), Ok(Access::Allow));
    }
  }
}
