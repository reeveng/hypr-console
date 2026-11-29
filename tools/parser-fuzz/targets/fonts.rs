#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|bytes: &[u8]| {
  use console_core_font_reading::TableProvider;

  match console_core_font_reading::FileRef::new(bytes) {
    Ok(console_core_font_reading::FileRef::Font(font)) => {
      let _header = font.head();
      let _glyphs = font.glyf();
      let _map = font.cmap();
    }
    Ok(console_core_font_reading::FileRef::Collection(collection)) => {
      let _first = collection.get(0);
    }
    Err(_invalid) => {}
  }
});
