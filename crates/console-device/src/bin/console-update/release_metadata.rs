//! The fields used by the release updater are read once from a GitHub response bounded to 1 MiB.
//! Remaining fields, including release notes and author information, are consumed as ignored metadata.

use console_core_arithmetic::WithinLimitsSubtract;
use std::fmt;

use console_core_never::Never;
use serde::de::{Error, IgnoredAny, MapAccess, Visitor};
use serde::{Deserialize, Deserializer};

use super::UpdateError;

pub(super) const MAX_METADATA: u32 = 1_048_576;
#[doc = "Print the final response fields on stderr and keep the metadata JSON on stdout."]
pub(super) const CURL_REPLY: &str = concat!(
  "%{stderr}\\n%{response_code}\\t%header{x-ratelimit-remaining}",
  "\\t%header{x-ratelimit-reset}\\t%header{retry-after}"
);

pub(super) fn http_fault(output: &str, now: u64) -> Result<UpdateError, Never> {
  let Ok(limit) = rate_limit(output, now);
  let Ok(detail) = curl_diagnostic(output);

  Ok(match limit {
    Some(wait) => UpdateError::from(format!(
      "GitHub is temporarily limiting update checks from this connection. {wait}"
    )),
    None => UpdateError::from(format!("GitHub release metadata: {detail}")),
  })
}

pub(super) fn curl_diagnostic(output: &str) -> Result<&str, Never> {
  let Ok(reply) = curl_reply(output);

  Ok(reply.map_or(output.trim(), |(detail, _)| detail.trim()))
}

fn curl_reply(output: &str) -> Result<Option<(&str, [&str; 4])>, Never> {
  let reply = output.rsplit_once('\n').and_then(|(detail, trailer)| {
    let mut fields = trailer.split('\t');

    match (
      fields.next(),
      fields.next(),
      fields.next(),
      fields.next(),
      fields.next(),
    ) {
      (Some(status), Some(remaining), Some(reset), Some(retry), None) => {
        Some((detail, [status, remaining, reset, retry]))
      }
      _ => None,
    }
  });

  Ok(reply)
}

fn rate_limit(output: &str, now: u64) -> Result<Option<String>, Never> {
  let Ok(reply) = curl_reply(output);
  let (status, remaining, reset, retry) = match reply {
    Some((_, [status, remaining, reset, retry])) => (status, remaining, reset, retry),
    None => return Ok(None),
  };
  let Ok(retry_seconds) = seconds(retry);
  let Ok(reset_time) = seconds(reset);
  let Ok(until_reset) = rate_limit_until_reset(now, remaining, reset_time);

  match (status, remaining, retry_seconds) {
    ("429", _, _) | ("403", "0", _) | ("403", _, Some(_)) => {}
    _ => return Ok(None),
  }

  let delay = retry_seconds.into_iter().chain(until_reset).max();
  let Ok(wait) = rate_limit_wait(delay);

  Ok(Some(wait))
}

fn rate_limit_until_reset(
  now: u64,
  remaining: &str,
  reset_time: Option<u64>,
) -> Result<Option<u64>, Never> {
  Ok(match remaining {
    "0" => reset_time.map(|timestamp| timestamp.within_limits_subtract(now)),
    _ => None,
  })
}

fn rate_limit_wait(delay: Option<u64>) -> Result<String, Never> {
  Ok(match delay.map(|value| value.div_ceil(60)) {
    None | Some(0) => "Wait at least a minute before trying again.".to_owned(),
    Some(1) => "Try again in about a minute.".to_owned(),
    Some(minutes) => format!("Try again in about {minutes} minutes."),
  })
}

fn seconds(header: &str) -> Result<Option<u64>, Never> {
  Ok(match header.parse() {
    Ok(value) => Some(value),
    Err(_unusable_header) => None,
  })
}

pub(super) enum Publication {
  ImmutableRelease,
  Ineligible,
}

pub(super) struct GitHubRelease {
  pub(super) publication: Publication,
  pub(super) tag_name: String,
  pub(super) assets: Vec<ReleaseAsset>,
}

pub(super) struct ReleaseAsset {
  pub(super) name: String,
  pub(super) state: String,
  pub(super) digest: Option<String>,
  pub(super) size: Option<u64>,
}

pub(super) fn decode(response: &[u8]) -> Result<GitHubRelease, UpdateError> {
  let bytes = u64::try_from(response.len())?;

  match ::core::cmp::PartialOrd::partial_cmp(&(bytes), &(u64::from(MAX_METADATA))) {
    Some(::core::cmp::Ordering::Less | ::core::cmp::Ordering::Equal) => {}
    Some(::core::cmp::Ordering::Greater) | None => {
      return Err(UpdateError::from("GitHub release metadata exceeds 1 MiB"));
    }
  }

  serde_json::from_slice(response)
    .map_err(|fault| UpdateError::from(format!("GitHub release metadata: {fault}")))
}

enum Field<T> {
  Absent,
  Present(T),
}

impl<T> Field<T> {
  fn read<'de, A>(&mut self, name: &'static str, fields: &mut A) -> Result<(), A::Error>
  where
    T: Deserialize<'de>,
    A: MapAccess<'de>,
  {
    match self {
      Self::Absent => {
        let value = fields.next_value()?;
        *self = Self::Present(value);
        Ok(())
      }
      Self::Present(_) => Err(A::Error::duplicate_field(name)),
    }
  }

  fn required<E: Error>(self, name: &'static str) -> Result<T, E> {
    match self {
      Self::Absent => Err(E::missing_field(name)),
      Self::Present(value) => Ok(value),
    }
  }
}

impl<T> Field<Option<T>> {
  fn optional(self) -> Result<Option<T>, Never> {
    Ok(match self {
      Self::Absent => None,
      Self::Present(value) => value,
    })
  }
}

impl<'de> Deserialize<'de> for GitHubRelease {
  fn deserialize<D: Deserializer<'de>>(decoder: D) -> Result<Self, D::Error> {
    decoder.deserialize_map(ReleaseVisitor)
  }
}

struct ReleaseVisitor;

impl<'de> Visitor<'de> for ReleaseVisitor {
  type Value = GitHubRelease;

  fn expecting(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
    out.write_str("a GitHub release object")
  }

  fn visit_map<A: MapAccess<'de>>(self, mut fields: A) -> Result<Self::Value, A::Error> {
    let mut immutable_field = Field::Absent;
    let mut draft_field = Field::Absent;
    let mut prerelease_field = Field::Absent;
    let mut tag = Field::Absent;
    let mut assets_field = Field::Absent;

    for _ in 0..MAX_METADATA {
      let next = fields.next_key::<String>()?;
      let name = match next {
        Some(field) => field,
        None => break,
      };

      match name.as_str() {
        "immutable" => immutable_field.read("immutable", &mut fields)?,
        "draft" => draft_field.read("draft", &mut fields)?,
        "prerelease" => prerelease_field.read("prerelease", &mut fields)?,
        "tag_name" => tag.read("tag_name", &mut fields)?,
        "assets" => assets_field.read("assets", &mut fields)?,
        _ => {
          let _ignored: IgnoredAny = fields.next_value()?;
        }
      }
    }

    let immutable = immutable_field.required("immutable")?;
    let draft = draft_field.required("draft")?;
    let prerelease = prerelease_field.required("prerelease")?;
    let tag_name = tag.required("tag_name")?;
    let assets = assets_field.required("assets")?;
    let publication = match (immutable, draft, prerelease) {
      (true, false, false) => Publication::ImmutableRelease,
      (false, _, _) | (true, true, _) | (true, false, true) => Publication::Ineligible,
    };

    Ok(GitHubRelease {
      publication,
      tag_name,
      assets,
    })
  }
}

impl<'de> Deserialize<'de> for ReleaseAsset {
  fn deserialize<D: Deserializer<'de>>(decoder: D) -> Result<Self, D::Error> {
    decoder.deserialize_map(AssetVisitor)
  }
}

struct AssetVisitor;

impl<'de> Visitor<'de> for AssetVisitor {
  type Value = ReleaseAsset;

  fn expecting(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
    out.write_str("a GitHub release asset object")
  }

  fn visit_map<A: MapAccess<'de>>(self, mut fields: A) -> Result<Self::Value, A::Error> {
    let mut name_field = Field::Absent;
    let mut state_field = Field::Absent;
    let mut digest_field = Field::Absent;
    let mut size_field = Field::Absent;

    for _ in 0..MAX_METADATA {
      let next = fields.next_key::<String>()?;
      let field = match next {
        Some(field) => field,
        None => break,
      };

      match field.as_str() {
        "name" => name_field.read("name", &mut fields)?,
        "state" => state_field.read("state", &mut fields)?,
        "digest" => digest_field.read("digest", &mut fields)?,
        "size" => size_field.read("size", &mut fields)?,
        _ => {
          let _ignored: IgnoredAny = fields.next_value()?;
        }
      }
    }

    let name = name_field.required("name")?;
    let state = state_field.required("state")?;
    let Ok(digest) = digest_field.optional();
    let Ok(size) = size_field.optional();
    Ok(ReleaseAsset {
      name,
      state,
      digest,
      size,
    })
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn github_retry_times_are_rounded_up_and_the_longer_wait_wins() -> Result<(), Never> {
    let response = "curl: (22) The requested URL returned error: 403\n\n403\t0\t1061\t30";
    let Ok(fault) = http_fault(response, 1000);

    assert_eq!(
      fault.to_string(),
      "GitHub is temporarily limiting update checks from this connection. Try again in about 2 minutes."
    );

    let Ok(throttled) = http_fault("\n429\t\t\t", 1000);
    assert!(throttled.to_string().contains("Wait at least a minute"));

    Ok(())
  }

  #[test]
  fn a_forbidden_response_without_rate_limit_headers_keeps_its_diagnostic() -> Result<(), Never> {
    let error = "curl: (22) The requested URL returned error: 403";
    let reply = format!("{error}\n\n403\t12\t\t");
    let Ok(fault) = http_fault(&reply, 1000);

    assert_eq!(
      fault.to_string(),
      format!("GitHub release metadata: {error}")
    );

    Ok(())
  }
}
