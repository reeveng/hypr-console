//! Statically typed service environments.

#![no_std]
#![forbid(unsafe_code)]

use console_core_never::Never;

#[doc = "The typed services available to a program for the duration of a layer."]
pub struct Context<Services> {
  services: Services,
}

impl<Services> Context<Services> {
  pub fn with<Next>(self, next: Next) -> Result<Context<(Services, Next)>, Never> {
    Ok(Context {
      services: (self.services, next),
    })
  }

  pub fn into_services(self) -> Result<Services, Never> {
    Ok(self.services)
  }
}

impl<'a, Service> Context<&'a Service> {
  pub fn borrowed(service: &'a Service) -> Result<Self, Never> {
    Ok(Self { services: service })
  }

  pub fn service(&self) -> Result<&'a Service, Never> {
    Ok(self.services)
  }
}
