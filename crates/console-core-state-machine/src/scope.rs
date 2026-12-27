//! One acquisition, one use, one release. Each transition consumes its
//! previous state. A failed acquisition never owns a release, and closing
//! owns both the resource and the body's outcome until cleanup finishes.
//! The caller decides how to combine a cleanup fault with the outcome.

use crate::Never;

#[must_use]
struct Active<Resource, Release> {
  resource: Resource,
  release: Release,
}

#[must_use]
struct Closing<Resource, Release, Outcome> {
  resource: Resource,
  release: Release,
  outcome: Outcome,
}

impl<Resource, Release> Active<Resource, Release> {
  fn finish<Context: ?Sized, Outcome>(
    mut self,
    context: &mut Context,
    body: impl FnOnce(&mut Context, &mut Resource) -> Outcome,
  ) -> Result<Closing<Resource, Release, Outcome>, Never> {
    let outcome = body(context, &mut self.resource);
    Ok(Closing {
      resource: self.resource,
      release: self.release,
      outcome,
    })
  }
}

impl<Resource, Release, Outcome> Closing<Resource, Release, Outcome> {
  fn close<Context: ?Sized, Final>(self, context: &mut Context) -> Result<Final, Never>
  where
    Release: FnOnce(&mut Context, Resource, Outcome) -> Final,
  {
    Ok((self.release)(context, self.resource, self.outcome))
  }
}

#[doc = "Drive the synchronous lifetime. Hosted callers capture unwinding in"]
#[doc = "their callbacks. Freestanding callers need only ordinary return values."]
pub fn run<Context: ?Sized, Resource, Body, Outcome>(
  context: &mut Context,
  acquire: impl FnOnce(&mut Context) -> Result<Resource, Outcome>,
  body: impl FnOnce(&mut Context, &mut Resource) -> Body,
  release: impl FnOnce(&mut Context, Resource, Body) -> Outcome,
) -> Result<Outcome, Never> {
  let resource = match acquire(context) {
    Ok(value) => value,
    Err(ended) => return Ok(ended),
  };
  let active = Active { resource, release };
  let Ok(closing) = active.finish(context, body);

  closing.close(context)
}
