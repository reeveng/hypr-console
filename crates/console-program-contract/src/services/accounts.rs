//! Authentication proofs and secret material stay with the trusted provider.
//! A grant can be delegated only to a live recipient and only with narrower
//! or equal rights. Revocation includes descendants still in transit.

use super::startup::Login;
use console_core_effect::portable::Effect;
use console_core_state_machine::identity::{Context, Grant, Operation, Session, User};

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum Fault {
  Denied,
  Expired,
  Revoked,
  Locked,
  Unavailable,
  AlreadyEnrolled,
  Cancelled,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum Principal {
  User(User),
  Session(Session),
  Program(Context),
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum Right {
  Read,
  Write,
  Execute,
  Delegate,
  Transfer,
  Capture,
  Control,
  Administer,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum Validity {
  Online,
  OfflineUntilRevocationObserved,
  Session(Session),
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct Delegation<'a> {
  pub parent: Grant,
  pub recipient: Principal,
  pub rights: &'a [Right],
  pub validity: Validity,
}

pub trait Authority {
  fn check(&mut self, grant: Grant, right: Right) -> Result<(), Fault>;

  fn delegate(&mut self, request: Delegation<'_>) -> Result<Grant, Fault>;

  fn revoke(&mut self, grant: Grant) -> Result<(), Fault>;
}

#[must_use = "check the caller's live grant"]
pub fn check<P: Authority>(grant: Grant, right: Right) -> impl Effect<(), Fault, P> {
  move |provider: &mut P| provider.check(grant, right)
}

#[must_use = "derive a recipient-local grant"]
pub fn delegate<P: Authority>(request: Delegation<'_>) -> impl Effect<Grant, Fault, P> {
  move |provider: &mut P| provider.delegate(request)
}

#[must_use = "invalidate the grant tree"]
pub fn revoke<P: Authority>(grant: Grant) -> impl Effect<(), Fault, P> {
  move |provider: &mut P| provider.revoke(grant)
}

pub trait Accounts {
  fn enroll(&mut self, approval: Grant, name: &str) -> Result<User, Fault>;

  fn challenge(&mut self, user: User) -> Result<Operation, Fault>;

  fn authenticate(&mut self, challenge: Operation, proof: Grant) -> Result<Login, Fault>;

  fn unlock(&mut self, session: Session, proof: Grant) -> Result<(), Fault>;

  fn end_session(&mut self, session: Session) -> Result<(), Fault>;
}

#[must_use = "create a user with explicit setup authority"]
pub fn enroll<P: Accounts>(approval: Grant, name: &str) -> impl Effect<User, Fault, P> {
  move |provider: &mut P| provider.enroll(approval, name)
}

#[must_use = "begin authentication"]
pub fn challenge<P: Accounts>(user: User) -> impl Effect<Operation, Fault, P> {
  move |provider: &mut P| provider.challenge(user)
}

#[must_use = "bind a fresh session to the confirmed identity"]
pub fn authenticate<P: Accounts>(
  request: Operation,
  proof: Grant,
) -> impl Effect<Login, Fault, P> {
  move |provider: &mut P| provider.authenticate(request, proof)
}

#[must_use = "unlock the matching session"]
pub fn unlock<P: Accounts>(session: Session, proof: Grant) -> impl Effect<(), Fault, P> {
  move |provider: &mut P| provider.unlock(session, proof)
}

#[must_use = "terminate the session and its grants"]
pub fn end_session<P: Accounts>(session: Session) -> impl Effect<(), Fault, P> {
  move |provider: &mut P| provider.end_session(session)
}

pub trait Secrets {
  fn random_bytes(&mut self, output: &mut [u8]) -> Result<(), Fault>;

  fn credential(&mut self, owner: Grant, service: &str) -> Result<Grant, Fault>;

  fn forget_credential(&mut self, credential: Grant) -> Result<(), Fault>;
}

#[must_use = "fill the entire buffer from the system entropy source"]
pub fn random_bytes<P: Secrets>(output: &mut [u8]) -> impl Effect<(), Fault, P> {
  move |provider: &mut P| provider.random_bytes(output)
}

#[must_use = "obtain permission to use the scoped credential"]
pub fn credential<P: Secrets>(owner: Grant, service: &str) -> impl Effect<Grant, Fault, P> {
  move |provider: &mut P| provider.credential(owner, service)
}

#[must_use = "retire the selected credential"]
pub fn forget_credential<P: Secrets>(credential: Grant) -> impl Effect<(), Fault, P> {
  move |provider: &mut P| provider.forget_credential(credential)
}
