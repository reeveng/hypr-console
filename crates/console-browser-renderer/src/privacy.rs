//! Handle addresses at the browser's navigation and storage boundaries.
//! Keep raw query bytes, including repeated keys, empty fields and escape spelling.
//! Each renderer uses temporary site storage. Private tabs also keep their
//! addresses out of desktop checkpoints and download recovery records.

use console_core_iteration::reject::*;
use std::borrow::Cow;

use console_core_never::Never;

use crate::tracking::{
  SIGNATURES, TRACKERS, YOUTUBE_FEATURE, YOUTUBE_FIELDS, YOUTUBE_HOSTS, YOUTUBE_PATHS,
  YOUTUBE_SHORT_HOSTS,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Browsing {
  Standard,
  Private,
}

impl Browsing {
  pub fn attach(self, directory: &str) -> Result<String, Never> {
    let command = match self {
      Self::Standard => "tab",
      Self::Private => "private-tab",
    };
    Ok(format!("{command} {directory}"))
  }

  pub fn attachment(request: &str) -> Result<Option<(Self, &str)>, Never> {
    Ok(match request.split_once(' ') {
      Some(("tab", directory)) => Some((Self::Standard, directory)),
      Some(("private-tab", directory)) => Some((Self::Private, directory)),
      Some(_) | None => None,
    })
  }
}

const PRIVATE_FIELDS: &[&str] = &[
  "access_token",
  "api_key",
  "apikey",
  "auth",
  "authorization",
  "client_secret",
  "code",
  "id_token",
  "password",
  "refresh_token",
  "session_id",
  "sessionid",
  "token",
  "x-amz-credential",
  "x-amz-security-token",
];

enum Query {
  Unchanged,
  Signed,
  Clean,
}

enum Field {
  Signature,
  Tracking,
  Keep,
}

fn field_name(field: &str) -> Result<Cow<'_, [u8]>, Never> {
  let key = match field.split_once('=') {
    Some((key, _)) => key,
    None => field,
  };
  Ok(key.find('%').map_or_else(
    || Cow::Borrowed(key.as_bytes()),
    |_| {
      let Ok(decoded) = console_core_percent_decoding::decoded(key.as_bytes());
      Cow::Owned(decoded)
    },
  ))
}

fn classify(field: &str, extra: &[&str]) -> Result<Field, Never> {
  let Ok(key) = field_name(field);
  let matches = |name: &&str| key.eq_ignore_ascii_case(name.as_bytes());
  Ok(
    match (
      SIGNATURES.iter().any(matches),
      TRACKERS.iter().chain(extra).any(matches),
    ) {
      (true, _) => Field::Signature,
      (false, true) => Field::Tracking,
      (false, false) => Field::Keep,
    },
  )
}

#[derive(Debug, PartialEq, Eq)]
pub enum Retention {
  Omit,
  Restore,
}

impl From<bool> for Retention {
  fn from(private: bool) -> Self {
    match private {
      true => Self::Omit,
      false => Self::Restore,
    }
  }
}

pub fn retention(web_address: &str) -> Result<Retention, Never> {
  let authority = web_address
    .split_once("://")
    .and_then(|(_, site)| site.split(['/', '?', '#']).next());
  let credentials = authority.is_some_and(|host| host.contains('@'));
  let sensitive = web_address
    .split(['?', '#'])
    .skip(1)
    .flat_map(|query| query.split(['&', ';']))
    .reject(|field| !field.contains('='))
    .any(|field| {
      let Ok(key) = field_name(field);
      PRIVATE_FIELDS
        .iter()
        .chain(SIGNATURES)
        .any(|name| key.eq_ignore_ascii_case(name.as_bytes()))
    });

  Ok(
    match (Retention::from(credentials), Retention::from(sensitive)) {
      (Retention::Restore, Retention::Restore) => Retention::Restore,
      (Retention::Omit, _) | (_, Retention::Omit) => Retention::Omit,
    },
  )
}

fn policy(query: &str) -> Result<Query, Never> {
  let mut action = Query::Unchanged;

  for field in query.split('&') {
    let Ok(kind) = classify(field, &[]);

    match kind {
      Field::Signature => return Ok(Query::Signed),
      Field::Tracking => action = Query::Clean,
      Field::Keep => {}
    }
  }

  Ok(action)
}

struct Address<'a> {
  base: &'a str,
  query: &'a str,
  fragment: Option<&'a str>,
}

impl<'a> Address<'a> {
  fn parse(address: &'a str) -> Result<Self, Never> {
    let (page, fragment) = address
      .split_once('#')
      .map_or((address, None), |(page, anchor)| (page, Some(anchor)));
    let (base, query) = page
      .split_once('?')
      .map_or((page, ""), std::convert::identity);
    Ok(Self {
      base,
      query,
      fragment,
    })
  }

  fn host_and_path(&self) -> Result<Option<(&str, &str)>, Never> {
    let site = self
      .base
      .split_once("://")
      .reject(|(scheme, _)| {
        ["https", "http"]
          .into_iter()
          .all(|supported| !scheme.eq_ignore_ascii_case(supported))
      })
      .and_then(|(_, site)| site.split_once('/'))
      .and_then(|(authority, path)| {
        let host = match authority.split_once(':') {
          None => authority,
          Some((host, port)) => match port.parse::<u16>() {
            Ok(_service) => host,
            Err(_invalid_port) => return None,
          },
        };
        Some((
          host.strip_suffix('.').map_or(host, std::convert::identity),
          path.strip_suffix('/').map_or(path, std::convert::identity),
        ))
      });

    Ok(site)
  }

  fn video_feature(&self) -> Result<Option<&'static str>, Never> {
    let Ok(site) = self.host_and_path();
    let (host, path) = match site {
      Some(parts) => parts,
      None => return Ok(None),
    };
    let matches = |name: &&str| host.eq_ignore_ascii_case(name);

    match (
      YOUTUBE_SHORT_HOSTS.iter().any(matches),
      YOUTUBE_HOSTS.iter().any(matches),
    ) {
      (true, _) => video(path),
      (false, true) => self.youtube(path),
      (false, false) => Ok(None),
    }
  }

  fn youtube(&self, path: &str) -> Result<Option<&'static str>, Never> {
    let candidate = match path {
      "watch" => self.query.split('&').find_map(|field| {
        let (key, value) = field.split_once('=')?;
        let Ok(name) = field_name(key);
        let Ok(feature) = video(value);
        (name.as_ref() == b"v").then_some(feature).flatten()
      }),
      _ => path
        .split_once('/')
        .reject(|(folder, _)| !YOUTUBE_PATHS.contains(folder))
        .and_then(|(_, id)| {
          let Ok(feature) = video(id);
          feature
        }),
    };

    Ok(candidate)
  }

  fn cleaned(&self, feature: Option<&str>) -> Result<String, Never> {
    let mut output = self.base.to_owned();
    let mut separator = '?';
    let extra: &[&str] = feature.map_or(&[], |_| YOUTUBE_FIELDS);
    let fields = (!self.query.is_empty())
      .then_some(self.query)
      .into_iter()
      .flat_map(|query| query.split('&'));
    let kept = fields.reject(|field| {
      let Ok(kind) = classify(field, extra);

      matches!(kind, Field::Tracking)
    });

    for field in kept.chain(feature) {
      output.push(separator);
      output.push_str(field);
      separator = '&';
    }

    match self.fragment {
      Some(anchor) => {
        output.push('#');
        output.push_str(anchor);
      }
      None => {}
    }

    Ok(output)
  }
}

fn video(id: &str) -> Result<Option<&'static str>, Never> {
  match id {
    "" | "videoseries" | "live_stream" => Ok(None),
    _ => {
      let valid = id
        .bytes()
        .all(|byte| matches!(byte, b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_'));

      Ok(valid.then_some(YOUTUBE_FEATURE))
    }
  }
}

pub fn clean_web_address(address: String) -> Result<String, Never> {
  let Ok(parsed) = Address::parse(&address);
  let Ok(feature) = parsed.video_feature();
  let Ok(action) = policy(parsed.query);

  match (action, feature) {
    (Query::Signed, _) | (Query::Unchanged, None) => Ok(address),
    (Query::Clean, _) | (Query::Unchanged, Some(_)) => parsed.cleaned(feature),
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn restoring_an_address_requires_both_authority_and_query_to_be_public() {
    for (address, policy) in [
      ("https://example.org/?q=page", Retention::Restore),
      ("https://user@example.org/", Retention::Omit),
      ("https://example.org/#access%5ftoken=abc", Retention::Omit),
      ("https://user@example.org/?password=abc", Retention::Omit),
    ] {
      assert_eq!(retention(address), Ok(policy));
    }
  }

  #[test]
  fn youtube_videos_have_one_shared_marker_and_no_individual_share_id() {
    for (url, expected) in [
      (
        "HtTp://youtu.be/A_b-3?&q=one&&",
        "HtTp://youtu.be/A_b-3?&q=one&&&feature=shared",
      ),
      (
        "https://www.youtube.com/watch?v=Abcd-1234_X&feature=other&si=one&t=3&list=p%2fQ#time",
        "https://www.youtube.com/watch?v=Abcd-1234_X&t=3&list=p%2fQ&feature=shared#time",
      ),
      (
        "https://youtu.be/Abcd-1234_X#top",
        "https://youtu.be/Abcd-1234_X?feature=shared#top",
      ),
      (
        "https://WWW.YOUTUBE.COM.:443/shorts/Abcd-1234_X?%73i=a&u%74m_source=x&%66eature=feed",
        "https://WWW.YOUTUBE.COM.:443/shorts/Abcd-1234_X?feature=shared",
      ),
      (
        "https://m.youtube.com/live/Abcd-1234_X?",
        "https://m.youtube.com/live/Abcd-1234_X?feature=shared",
      ),
      (
        "https://www.youtube-nocookie.com/embed/Abcd-1234_X?si=x",
        "https://www.youtube-nocookie.com/embed/Abcd-1234_X?feature=shared",
      ),
    ] {
      assert_eq!(clean_web_address(url.to_owned()), Ok(expected.to_owned()));
      assert_eq!(
        clean_web_address(expected.to_owned()),
        Ok(expected.to_owned())
      );
    }
  }

  #[test]
  fn unrelated_and_signed_links_keep_their_own_fields() {
    for url in [
      "https://youtube.com/watch?v=Abcd-1234_X&si=private&sig=keep",
      "https://youtube.com/watch?v=&si=empty",
      "https://youtube.com/playlist?list=a&feature=other",
      "https://youtube.com/embed/videoseries?list=a",
      "https://youtube.com/embed/live_stream?channel=b",
      "https://youtube.com/shorts/one/more",
      "https://youtu.be/robots.txt",
      "https://www.youtube.com@example.org/watch?v=abc",
      "https://notyoutube.com/watch?v=abc",
      "https://youtube.com.example.org/watch?v=abc",
      "https://example.org/?next=https://youtube.com/watch?v=abc&si=keep",
    ] {
      assert_eq!(clean_web_address(url.to_owned()), Ok(url.to_owned()));
    }
  }

  #[test]
  fn tab_attachments_preserve_privacy_and_staging_paths() {
    for mode in [Browsing::Private, Browsing::Standard] {
      for directory in ["", "/path with spaces/report"] {
        let Ok(request) = mode.attach(directory);
        assert_eq!(Browsing::attachment(&request), Ok(Some((mode, directory))));
      }
    }

    assert_eq!(Browsing::attachment("unknown tab"), Ok(None));
  }
}
