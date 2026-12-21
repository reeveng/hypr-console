//! Single-origin HTTP exchanges. Hosts supply the transport and callers own
//! authentication, response decoding and any decision to retry a write.

#![forbid(unsafe_code)]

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
