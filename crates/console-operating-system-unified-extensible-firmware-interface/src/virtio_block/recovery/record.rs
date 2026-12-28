//! One immutable revision. The selector is the only publication point.
//! Interrupted body writes are invisible. A torn selector or a mismatched
//! body is damage and must never be treated as permission to overwrite it.
//! Reopening must confirm even a selector left visible by an interrupted flush.

use console_core_checksums::fnv1a;
use console_core_computer_concepts::Equality;
use console_core_effect::portable::Effect;
use console_core_never::Never;
use console_kernel::document_store::{Document, Publication, Store};
use console_program_contract::services::storage::{
  Block, BlockDevice, flush, read_blocks, write_blocks,
};

const BODY: Block = Block(0);
const SELECTOR: Block = Block(1);
const SIGNATURE: [u8; 8] = *b"CONSDOC2";
pub(crate) const VACANT: [u8; 512] = [0x55; 512];

pub(crate) struct Volume<D>(pub(crate) D);

#[derive(Debug)]
pub(crate) struct Damaged;

impl<D: BlockDevice> Publication for Volume<D>
where
  D::Error: From<Damaged>,
{
  type Error = D::Error;

  fn reopen(&mut self) -> Result<Option<Document>, Self::Error> {
    let mut selector = [0; 512];
    read_blocks(SELECTOR, &mut selector).run(&mut self.0)?;

    match Equality::from(selector == VACANT) {
      Equality::Equal => return Ok(None),
      Equality::Unequal => {}
    }

    let document = selected(&mut self.0, &selector)?;
    flush().run(&mut self.0)?;
    Ok(Some(document))
  }

  fn persist(&mut self, document: Document) -> Result<(), Self::Error> {
    let Ok((body, selector)) = encode(document);
    write_blocks(BODY, &body).run(&mut self.0)?;
    flush().run(&mut self.0)?;
    write_blocks(SELECTOR, &selector).run(&mut self.0)?;
    flush().run(&mut self.0)
  }
}

fn selected<D: BlockDevice>(device: &mut D, selector: &[u8; 512]) -> Result<Document, D::Error>
where
  D::Error: From<Damaged>,
{
  let mut body = [0; 512];
  read_blocks(BODY, &mut body).run(device)?;
  decode(&body, selector).map_err(D::Error::from)
}

fn encode(document: Document) -> Result<([u8; 512], [u8; 512]), Never> {
  let mut store = Store::default();
  let Ok(_first) = store.commit(document);
  let Ok(record) = store.record();
  let Ok(checksum) = fnv1a::of64(&record);
  let mut body = [0; 512];
  let mut selector = [0; 512];

  for (place, byte) in body.iter_mut().zip(SIGNATURE.into_iter().chain(record)) {
    *place = byte;
  }

  for (place, byte) in selector
    .iter_mut()
    .zip(SIGNATURE.into_iter().chain(checksum.to_le_bytes()))
  {
    *place = byte;
  }

  Ok((body, selector))
}

fn decode(body: &[u8; 512], selector: &[u8; 512]) -> Result<Document, Damaged> {
  let record = body
    .get(8..24)
    .and_then(|bytes| bytes.first_chunk::<16>())
    .ok_or(Damaged)?;
  let Ok(store) = Store::recover(*record);
  let Ok(published) = store.published();
  let document = published.ok_or(Damaged)?;
  let Ok((expected_body, expected_selector)) = encode(document);

  match Equality::from((body, selector) == (&expected_body, &expected_selector)) {
    Equality::Equal => Ok(document),
    Equality::Unequal => Err(Damaged),
  }
}
