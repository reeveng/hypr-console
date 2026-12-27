use super::*;

#[kani::proof]
fn destroying_a_touch_surface_or_its_root_selects_the_captured_contact() {
  let first = TouchId {
    device: kani::any(),
    contact: kani::any(),
  };
  let target: u8 = kani::any();
  let root: u8 = kani::any();
  let replacement: u8 = kani::any();
  kani::assume(target != replacement && root != replacement);

  assert_eq!(
    Cancel::Surface(&target).targets(first, &target, &root),
    Ok(Equality::Equal)
  );
  assert_eq!(
    Cancel::Surface(&root).targets(first, &target, &root),
    Ok(Equality::Equal)
  );
  assert_eq!(
    Cancel::Surface(&replacement).targets(first, &target, &root),
    Ok(Equality::Unequal)
  );
}

#[kani::proof]
fn cancelling_a_device_selects_its_contacts_even_when_other_devices_reuse_the_contact_id() {
  let device: u64 = kani::any();
  let other: u64 = kani::any();
  kani::assume(device != other);
  let contact: i32 = kani::any();
  let surface: u8 = kani::any();
  let root: u8 = kani::any();

  assert_eq!(
    Cancel::Device(device).targets(TouchId { device, contact }, &surface, &root),
    Ok(Equality::Equal)
  );
  assert_eq!(
    Cancel::Device(device).targets(
      TouchId {
        device: other,
        contact
      },
      &surface,
      &root
    ),
    Ok(Equality::Unequal)
  );
}
