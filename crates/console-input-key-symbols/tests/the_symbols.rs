use console_input_key_symbols::{Keysym, Lettercase, Region, syms};

#[test]
fn names_and_aliases_resolve_without_a_keymap() {
  assert_eq!(Keysym::from_str("Return"), Ok(Some(Keysym::Return)));
  assert_eq!(Keysym::from_str("quoteright"), Ok(Some(Keysym::apostrophe)));
  assert_eq!(
    Keysym::from_str("XF86_AudioMute"),
    Ok(Some(Keysym::XF86AudioMute))
  );
  assert_eq!(Keysym::from_str("U"), Ok(Some(Keysym::U)));
  assert_eq!(Keysym::from_str("U0041"), Ok(Some(Keysym::A)));
  assert_eq!(
    Keysym::from_str("XF86__AudioMute"),
    Ok(Some(Keysym::XF86AudioMute))
  );
  assert_eq!(
    Keysym::from_str("XF86____AudioMute"),
    Ok(Some(Keysym::XF86AudioMute))
  );
  assert_eq!(syms::Return, Keysym::Return);
  assert_eq!(Keysym::Return.char(), Ok(Some('\r')));
}

#[test]
fn characters_and_casing_cover_legacy_and_unicode_symbols() {
  assert_eq!(Keysym::from_char('a'), Ok(Keysym::a));
  assert_eq!(Keysym::a.lettercase(), Ok(Lettercase::Lower));
  assert_eq!(Keysym::A.lettercase(), Ok(Lettercase::Upper));
  assert_eq!(Keysym::a.to_uppercase(), Ok(Keysym::A));
  assert_eq!(Keysym::from_char('α'), Ok(Keysym::Greek_alpha));
  assert_eq!(Keysym::Greek_alpha.to_uppercase(), Ok(Keysym::Greek_ALPHA));
  let Ok(deseret) = Keysym::from_char('𐐨');
  assert_eq!(deseret.lettercase(), Ok(Lettercase::Lower));
  assert_eq!(Keysym(0x0101_0400).lettercase(), Ok(Lettercase::Upper));
  assert_eq!(deseret.to_uppercase(), Keysym::from_char('𐐀'));
  let expanding = Keysym(0x0100_0149);
  assert_eq!(expanding.to_uppercase(), Ok(expanding));
  let Ok(emoji) = Keysym::from_char('😀');
  assert_eq!(emoji.lettercase(), Ok(Lettercase::Uncased));
  assert_eq!(Keysym::from_str("U1f600"), Ok(Some(emoji)));
  assert_eq!(emoji.char(), Ok(Some('😀')));
  assert_eq!(Keysym::KP_Space.region(), Ok(Region::Keypad));
  assert_eq!(Keysym::KP_1.region(), Ok(Region::Keypad));
  assert_eq!(Keysym::KP_Equal.region(), Ok(Region::Keypad));
  assert_eq!(Keysym::_1.region(), Ok(Region::Main));
}

#[test]
fn unknown_names_are_rejected_after_the_hash_candidate_is_checked() {
  for name in [
    "",
    "return",
    "a-name-with-no-symbol",
    "Return ",
    "0x100000000",
    "U110000",
    "XF86_",
    "XF86____",
    "XF86_Audio_Mute",
    "0x",
    "U-no-hex",
  ] {
    assert_eq!(Keysym::from_str(name), Ok(None), "{name}");
  }

  assert_eq!(
    Keysym::from_str("0xdeadbeef"),
    Ok(Some(Keysym(0xdead_beef)))
  );
}
