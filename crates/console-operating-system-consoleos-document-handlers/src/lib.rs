//! Open a document using only a handler registered in the active generation.

#![no_std]
#![forbid(unsafe_code)]

use console_kernel::files::Digest;
use console_kernel::programs::{DocumentKind, Fault, Lifetime, Session, Started};

pub fn open<D: Digest + Clone>(
  session: &mut Session<D>,
  kind: DocumentKind,
) -> Result<Started, Fault> {
  let program = session.handler(kind)?;
  session.launch(program, Lifetime::Bound)
}
