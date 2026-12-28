//! A generation names a verified, closed set of immutable programs. Running
//! contexts and recovery roots retain their generations through an update.

use super::startup::Image;
use super::storage::Opened;
use console_core_effect::portable::Effect;
use console_core_state_machine::identity::{
  Context, Generation, Grant, Operation, Program, Session,
};

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum Fault {
  Missing,
  InvalidClosure,
  Denied,
  Unsupported,
  BadGeneration,
  Full,
  Failed,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct Update {
  pub operation: Operation,
  pub current: Generation,
  pub replacement: Image,
}

pub trait Generations {
  fn stage(&mut self, update: Update) -> Result<Generation, Fault>;

  fn activate(&mut self, update: Update) -> Result<(), Fault>;

  fn rollback(&mut self, operation: Operation, previous: Generation) -> Result<(), Fault>;

  fn collect(&mut self, store: Grant) -> Result<(), Fault>;
}

#[must_use = "verify and stage the complete replacement"]
pub fn stage<P: Generations>(update: Update) -> impl Effect<Generation, Fault, P> {
  move |provider: &mut P| provider.stage(update)
}

#[must_use = "switch from the expected generation"]
pub fn activate<P: Generations>(update: Update) -> impl Effect<(), Fault, P> {
  move |provider: &mut P| provider.activate(update)
}

#[must_use = "restore the retained generation"]
pub fn rollback<P: Generations>(
  operation: Operation,
  previous: Generation,
) -> impl Effect<(), Fault, P> {
  move |provider: &mut P| provider.rollback(operation, previous)
}

#[must_use = "collect only unreachable software"]
pub fn collect<P: Generations>(store: Grant) -> impl Effect<(), Fault, P> {
  move |provider: &mut P| provider.collect(store)
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum Lifetime {
  Bound(Context),
  Session(Session),
  Supervised(Grant),
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct Application<'a> {
  pub program: Program,
  pub generation: Generation,
  pub lifetime: Lifetime,
  pub budget: Grant,
  pub grants: &'a [Grant],
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum Exit {
  Completed,
  Cancelled,
  Failed(Fault),
}

pub trait Applications {
  fn handler(&mut self, document: Opened) -> Result<Program, Fault>;

  fn launch(
    &mut self,
    operation: Operation,
    application: Application<'_>,
  ) -> Result<Context, Fault>;

  fn stop(&mut self, context: Context) -> Result<(), Fault>;

  fn join(&mut self, context: Context) -> Result<Exit, Fault>;

  fn restart(&mut self, supervisor: Grant, context: Context) -> Result<Context, Fault>;
}

#[must_use = "resolve the permitted application"]
pub fn handler<P: Applications>(document: Opened) -> impl Effect<Program, Fault, P> {
  move |provider: &mut P| provider.handler(document)
}

#[must_use = "launch with the declared grants and lifetime"]
pub fn launch<P: Applications>(
  operation: Operation,
  application: Application<'_>,
) -> impl Effect<Context, Fault, P> {
  move |provider: &mut P| provider.launch(operation, application)
}

#[must_use = "request shutdown of this application"]
pub fn stop<P: Applications>(context: Context) -> impl Effect<(), Fault, P> {
  move |provider: &mut P| provider.stop(context)
}

#[must_use = "settle the exit and release resources"]
pub fn join<P: Applications>(context: Context) -> impl Effect<Exit, Fault, P> {
  move |provider: &mut P| provider.join(context)
}

#[must_use = "restart a supervised application with a fresh identity"]
pub fn restart<P: Applications>(
  supervisor: Grant,
  context: Context,
) -> impl Effect<Context, Fault, P> {
  move |provider: &mut P| provider.restart(supervisor, context)
}
