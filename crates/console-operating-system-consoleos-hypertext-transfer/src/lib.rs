//! Bound requests to an already authenticated origin. The granted transport owns TLS and must never follow redirects.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;
pub mod https;

use console_network_hypertext_transfer_client::{Request, Response, Transport};

pub struct Origin<'a, T> {
  pub origin: &'a str,
  pub limit: u32,
  pub transport: T,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Failure<E> {
  Denied,
  Limit,
  Transport(E),
}

struct Limit(u32);

impl Limit {
  fn check<E>(self, length: u32) -> Result<(), Failure<E>> {
    match length.cmp(&self.0) {
      core::cmp::Ordering::Less | core::cmp::Ordering::Equal => Ok(()),
      core::cmp::Ordering::Greater => Err(Failure::Limit),
    }
  }
}

impl<T: Transport> Origin<'_, T> {
  fn authorize(&self, request: &Request<'_>) -> Result<(), Failure<T::Error>> {
    match (
      request.origin == self.origin,
      self.origin.starts_with("https://"),
    ) {
      (true, true) => request.validate().map_err(|_| Failure::Denied)?,
      (false, _) | (true, false) => return Err(Failure::Denied),
    }

    Limit(self.limit).check(request.response_limit)
  }
}

impl<T: Transport> Transport for Origin<'_, T> {
  type Error = Failure<T::Error>;

  fn exchange(&mut self, request: Request<'_>) -> Result<Response, Self::Error> {
    self.authorize(&request)?;
    let limit = request.response_limit;
    let response = self
      .transport
      .exchange(request)
      .map_err(Failure::Transport)?;
    let length = u32::try_from(response.body.len()).map_err(|_| Failure::Limit)?;
    Limit(limit).check(length)?;
    Ok(response)
  }
}
