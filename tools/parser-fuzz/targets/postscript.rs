#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|bytes: &[u8]| {
  let Ok(mut scanner) = console_core_postscript_tokens::Scanner::new(bytes);
  let _object = scanner.parse_object();
});
