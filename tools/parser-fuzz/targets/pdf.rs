#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|bytes: &[u8]| {
  let _parsed = console_core_portable_document_syntax::Pdf::new(bytes.to_vec());
});
