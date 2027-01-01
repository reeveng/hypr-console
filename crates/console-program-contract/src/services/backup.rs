//! One authenticated, exclusive turn. Bind the source, destination and quotas
//! before running the effect. The provider owns its private stage and must
//! discard or quarantine it on failure. Revalidate the destination at publish.
//! No caller can infer success from a partial file or a lost commit reply.
//! Reopen and verify the same immutable name before retrying.
use console_core_effect::channel_schema::{Equivalence, Identity, Schema};
use console_core_effect::portable::Effect;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Receipt {
  pub bytes: u64,
  pub sha256: [u8; 32],
}

pub trait Capture {
  type Error;
  type Stage;

  #[doc = "Stream a bounded snapshot and flush it. The receipt covers the source."]
  fn stage(&mut self) -> Result<(Self::Stage, Receipt), Self::Error>;

  #[doc = "Reopen the private copy and independently measure its complete contents."]
  fn read_back(&mut self, stage: &Self::Stage) -> Result<Receipt, Self::Error>;

  #[doc = "Publish once without replacing a previous generation, then flush."]
  fn publish(&mut self, stage: Self::Stage) -> Result<(), Self::Error>;
}

#[derive(Debug, Eq, PartialEq)]
pub enum Failure<E> {
  Provider(E),
  Mismatch,
}

#[must_use = "only a flushed and verified generation earns a receipt"]
pub fn backup<P: Capture>() -> impl Effect<Receipt, Failure<P::Error>, P> {
  move |provider: &mut P| {
    let (stage, source) = provider.stage().map_err(Failure::Provider)?;
    let observed = provider.read_back(&stage).map_err(Failure::Provider)?;

    let Ok(result) = Identity::<Receipt>::SCHEMA.equivalent(&source, &observed);

    match result {
      Equivalence::Different => Err(Failure::Mismatch),
      Equivalence::Equal => {
        provider.publish(stage).map_err(Failure::Provider)?;
        Ok(source)
      }
    }
  }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Selection<'a> {
  FreshInstallation,
  File(&'a [u8]),
}

pub trait Verification {
  type Error;

  fn verify(&mut self) -> Result<Receipt, Self::Error>;
}

pub trait Restoration: Verification {
  #[doc = "Validate the selection, stage and check the same snapshot again before"]
  #[doc = "exposing it. An occupied target or unsupported selection must fail closed."]
  fn install(&mut self, selection: Selection<'_>, expected: Receipt) -> Result<(), Self::Error>;
}

#[must_use = "run against the selected backup"]
pub fn verify<P: Verification>() -> impl Effect<Receipt, P::Error, P> {
  P::verify
}

#[must_use = "run with the fresh installation or individual file grant"]
pub fn restore<P: Restoration>(selection: Selection<'_>) -> impl Effect<Receipt, P::Error, P> {
  move |provider: &mut P| {
    let expected = provider.verify()?;
    provider.install(selection, expected)?;
    Ok(expected)
  }
}
