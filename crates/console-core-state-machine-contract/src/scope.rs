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

#[doc = "Acquire a provisional resource and commit it in one serialized turn."]
#[doc = "A failed acquisition owns nothing. A failed commit returns the resource"]
#[doc = "to rollback exactly once. A rollback fault takes precedence over the"]
#[doc = "commit fault. On success the caller owns the resource and the receipt."]
#[must_use = "run the effect to acquire and commit the resource"]
pub fn provision<Context: ?Sized, Resource, Receipt, Fault, Error: From<Fault>>(
  acquire: impl FnOnce(&mut Context) -> Result<Resource, Fault>,
  commit: impl FnOnce(&mut Context, &Resource) -> Result<Receipt, Error>,
  rollback: impl FnOnce(&mut Context, Resource) -> Result<(), Fault>,
) -> impl crate::portable::Effect<(Resource, Receipt), Error, Context> {
  move |provider: &mut Context| {
    let Ok(result) = run(
      provider,
      |context| acquire(context).map_err(|fault| Err(Error::from(fault))),
      |context, resource| commit(context, resource),
      |context, resource, outcome| match outcome {
        Ok(receipt) => Ok((resource, receipt)),
        Err(fault) => {
          rollback(context, resource)?;
          Err(fault)
        }
      },
    );
    result
  }
}

#[cfg(test)]
mod tests {
  use super::provision;
  use crate::portable::Effect;

  #[derive(Debug, PartialEq, Eq)]
  enum Fault {
    Acquire,
    Commit,
    Rollback,
  }

  #[derive(Debug, PartialEq, Eq)]
  struct Resource;

  #[test]
  fn rollback_owns_only_an_acquired_resource_whose_commit_failed() {
    for (acquire, commit, rollback, expected, steps) in [
      (Err(Fault::Acquire), Ok(1), Ok(()), Err(Fault::Acquire), 1),
      (Ok(Resource), Ok(2), Ok(()), Ok((Resource, 2)), 2),
      (
        Ok(Resource),
        Err(Fault::Commit),
        Ok(()),
        Err(Fault::Commit),
        3,
      ),
      (
        Ok(Resource),
        Err(Fault::Commit),
        Err(Fault::Rollback),
        Err(Fault::Rollback),
        3,
      ),
    ] {
      let mut step = 0;
      let effect = provision(
        |at| {
          assert_eq!(*at, 0);
          *at = 1;
          acquire
        },
        |at, resource| {
          assert_eq!((*at, resource), (1, &Resource));
          *at = 2;
          commit
        },
        |at, resource| {
          assert_eq!((*at, resource), (2, Resource));
          *at = 3;
          rollback
        },
      );
      let result = effect.run(&mut step);
      assert_eq!(result, expected);
      assert_eq!(step, steps);
    }
  }
}
