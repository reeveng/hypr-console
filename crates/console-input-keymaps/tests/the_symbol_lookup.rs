use console_input_keymaps::{
  Context, Diagnostic, GroupIndex, KeyRepeat, Keycode, Keysym, ModifierMask,
};

const KEYMAP: &str = r#"
xkb_keymap {
    xkb_keycodes "test" {
        minimum = 8; maximum = 255;
        <AC01> = 38;
        <AC02> = 39;
    };
    xkb_types "test" {
        type "TWO_LEVEL" {
            modifiers = Shift;
            map[Shift] = Level2;
            level_name[Level1] = "Base";
            level_name[Level2] = "Shift";
        };
    };
    xkb_compatibility "test" {};
    xkb_symbols "test" {
        key <AC01> { type[Group1] = "TWO_LEVEL", symbols[Group1] = [ a, A ], repeat = yes };
        key <AC02> { type[Group1] = "TWO_LEVEL", symbols[Group1] = [ Greek_alpha, Greek_ALPHA ], repeat = no };
    };
};
"#;

#[test]
fn compiled_keymaps_return_the_shared_symbol_type_under_modifiers()
-> Result<(), Box<dyn std::error::Error>> {
  let context = Context::default();
  let mut diagnostics = Vec::<Diagnostic>::new();
  let keymap = console_operating_system_atomic_writes::LocalFiles::run(context.keymap_from_bytes(
    &mut diagnostics,
    None,
    KEYMAP,
  ))?;
  let Ok(builder) = keymap.to_builder();
  let Ok(table) = builder.build_lookup_table();

  for (evdev, base, shifted, repeat) in [
    (30, Keysym::a, Keysym::A, KeyRepeat::Repeats),
    (
      31,
      Keysym::Greek_alpha,
      Keysym::Greek_ALPHA,
      KeyRepeat::DoesNotRepeat,
    ),
  ] {
    let Ok(key) = Keycode::from_evdev(evdev);
    assert_eq!(table.repeat(key), Ok(repeat));

    for (modifiers, expected) in [(ModifierMask(0), base), (ModifierMask(1), shifted)] {
      let Ok(found) = table.lookup(GroupIndex(0), modifiers, key);
      let symbols: Vec<console_input_key_symbols::Keysym> = found.collect();
      assert_eq!(symbols, vec![expected]);
    }
  }

  Ok(())
}

#[test]
fn aliases_and_explicit_repeat_defaults_survive_compilation()
-> Result<(), Box<dyn std::error::Error>> {
  let source = r#"
xkb_keymap {
    xkb_keycodes "test" {
        <AC01> = 38;
        <AC02> = 39;
        alias <ALT1> = <ALT2>;
        alias <ALT2> = <AC01>;
    };
    xkb_types "test" {};
    xkb_compatibility "test" {};
    xkb_symbols "test" {
        key <ALT1> { [ a ] };
        key <AC02> { [ b ], repeat = default };
    };
};
"#;
  let context = Context::default();
  let mut diagnostics = Vec::<Diagnostic>::new();
  let keymap = console_operating_system_atomic_writes::LocalFiles::run(context.keymap_from_bytes(
    &mut diagnostics,
    None,
    source,
  ))?;
  let Ok(builder) = keymap.to_builder();
  let Ok(table) = builder.build_lookup_table();

  for (evdev, symbol, repeat) in [
    (30, Keysym::a, KeyRepeat::Repeats),
    (31, Keysym::b, KeyRepeat::DoesNotRepeat),
  ] {
    let Ok(key) = Keycode::from_evdev(evdev);
    let Ok(found) = table.lookup(GroupIndex(0), ModifierMask(0), key);
    assert_eq!(found.collect::<Vec<_>>(), vec![symbol]);
    assert_eq!(table.repeat(key), Ok(repeat));
  }

  Ok(())
}
