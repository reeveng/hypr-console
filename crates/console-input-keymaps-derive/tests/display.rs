use console_input_keymaps_derive::ad_hoc_display;

#[test]
fn a_literal_keeps_its_braces() {
  let message = ad_hoc_display!("expected {key}");
  assert_eq!(message.to_string(), "expected {key}");
}

#[test]
fn arguments_are_interpolated_in_order() {
  let message = ad_hoc_display!("{}: {}", "key" => &'static str, 42 => u32);
  assert_eq!(message.to_string(), "key: 42");
}
