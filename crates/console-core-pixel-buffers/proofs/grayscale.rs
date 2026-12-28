use super::grayscale_rgba;

#[kani::proof]
#[kani::unwind(2)]
fn grayscale_preserves_alpha_and_stays_within_the_input_color_range() {
  let [red, green, blue, alpha] = kani::any::<[u8; 4]>();
  let mut pixels = [[red, green, blue, alpha]];
  let Ok(()) = grayscale_rgba(&mut pixels);
  let [[gray, other_green, other_blue, other_alpha]] = pixels;
  assert!((&gray, &gray) == (&other_green, &other_blue));
  assert_eq!(other_alpha, alpha);
  assert!(gray >= red.min(green).min(blue));
  assert!(gray <= red.max(green).max(blue));
}
