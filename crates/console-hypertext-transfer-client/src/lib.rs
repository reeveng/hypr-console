//! Single-origin HTTP exchanges. Hosts supply the transport and callers own
//! authentication, response decoding and any decision to retry a write.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;
use alloc::{format, string::String, vec::Vec};

use console_core_effect::portable::Effect;
use console_core_never::Never;
use console_core_state_machine::{EffectDependencies, Service};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Method {
  Get,
  Post,
  Patch,
  Put,
  Delete,
}

#[derive(Clone, Copy)]
pub enum Authorization<'a> {
  Basic(&'a str),
  Bearer(&'a str),
}

#[derive(Clone, Copy)]
#[must_use = "this effect does nothing until it is run"]
pub struct Request<'a> {
  pub method: Method,
  pub origin: &'a str,
  pub target: &'a str,
  pub authorization: Option<Authorization<'a>>,
  pub content_type: &'a str,
  pub body: &'a [u8],
  pub response_limit: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InvalidRequest {
  Origin,
  Target,
  Header,
  Limit,
}

fn host(authority: &str) -> Result<&str, InvalidRequest> {
  match authority.split_once(':') {
    Some((name, port)) => {
      let _number = port
        .parse::<core::num::NonZeroU16>()
        .map_err(|_| InvalidRequest::Origin)?;
      Ok(name)
    }
    None => Ok(authority),
  }
}

fn origin(value: &str) -> Result<(), InvalidRequest> {
  let (scheme, authority) = value.split_once("://").ok_or(InvalidRequest::Origin)?;
  let name = host(authority)?;

  match (scheme, name) {
    ("http", "localhost" | "127.0.0.1") => Ok(()),
    ("https", _) => name.split('.').try_for_each(validate_label),
    _ => Err(InvalidRequest::Origin),
  }
}

fn validate_label(label: &str) -> Result<(), InvalidRequest> {
  let valid = label
    .bytes()
    .all(|byte| matches!(byte, b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-'));

  match (label.is_empty(), valid) {
    (false, true) => Ok(()),
    (true, _) | (false, false) => Err(InvalidRequest::Origin),
  }
}

fn target(value: &str) -> Result<(), InvalidRequest> {
  let path = value.split('?').next().ok_or(InvalidRequest::Target)?;
  let traversal = path.split('/').any(|part| matches!(part, "." | ".."));

  match (
    path.starts_with('/'),
    path.starts_with("//"),
    value.contains('#'),
    traversal,
  ) {
    (true, false, false, false) => Ok(()),
    _ => Err(InvalidRequest::Target),
  }
}

fn header(value: &str) -> Result<(), InvalidRequest> {
  value
    .bytes()
    .all(|byte| byte.is_ascii_graphic() && !matches!(byte, b'"' | b'\\'))
    .then_some(())
    .ok_or(InvalidRequest::Header)
}

impl Request<'_> {
  #[doc = "Validate the origin, path and header values before dispatch. Only local endpoints may use cleartext HTTP."]
  pub fn validate(&self) -> Result<(), InvalidRequest> {
    origin(self.origin)?;
    target(self.target)?;
    self.validate_headers()?;

    match self.response_limit {
      0 => Err(InvalidRequest::Limit),
      1.. => Ok(()),
    }
  }

  fn validate_headers(&self) -> Result<(), InvalidRequest> {
    header(self.target)?;
    header(self.content_type)?;

    match self.authorization {
      None => Ok(()),
      Some(Authorization::Basic(value) | Authorization::Bearer(value)) => header(value),
    }
  }
}

impl EffectDependencies for Request<'_> {
  fn services(&self) -> Result<&'static [Service], Never> {
    Ok(&[Service::Network])
  }
}

pub struct Response {
  pub status: u16,
  pub body: Vec<u8>,
}

pub trait Transport {
  type Error;

  fn exchange(&mut self, request: Request<'_>) -> Result<Response, Self::Error>;
}

impl<Provider: Transport> Effect<Response, Provider::Error, Provider> for Request<'_> {
  fn run(self, host: &mut Provider) -> Result<Response, Provider::Error> {
    host.exchange(self)
  }
}

#[must_use = "this effect does nothing until it is run"]
pub fn exchange<Provider: Transport>(
  request: Request<'_>,
) -> impl Effect<Response, Provider::Error, Provider> {
  request
}

#[doc = "Encode one path component or query value as UTF-8 percent escapes."]
pub fn component(value: &str) -> Result<String, Never> {
  let mut encoded = String::new();

  for byte in value.bytes() {
    match byte {
      b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'~' | b'.' => {
        encoded.push(char::from(byte));
      }

      other => encoded.push_str(&format!("%{other:02X}")),
    }
  }

  Ok(encoded)
}
