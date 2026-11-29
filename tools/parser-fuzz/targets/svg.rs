#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|bytes: &[u8]| {
  use console_core_scalable_vector_graphics::{ImageHrefResolver, Options, Tree};

  let options = Options {
    image_href_resolver: ImageHrefResolver {
      resolve_data: Box::new(|_, _, _| None),
      resolve_string: Box::new(|_, _| None),
    },
    ..Options::default()
  };
  let _parsed = Tree::from_data(bytes, &options);
});
