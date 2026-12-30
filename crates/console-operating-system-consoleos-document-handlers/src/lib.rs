//! Open a document using only a handler registered in the active generation.

#![no_std]
#![forbid(unsafe_code)]

use console_operating_system_consoleos_file_versions::Digest;
use console_operating_system_consoleos_programs::{
  DocumentKind, Execution, Fault, Lifetime, Session, Started,
};

pub fn open<D: Digest + Clone>(
  session: &mut Session<D, Execution>,
  kind: DocumentKind,
) -> Result<Started, Fault> {
  let program = session.handler(kind)?;
  session.launch(program, Lifetime::Bound)
}
