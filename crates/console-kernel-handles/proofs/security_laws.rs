//! Confidentiality laws over the memory backing of the kernel.
//! Run with `cargo kani -p console-kernel-handles --lib --harness security_laws`.

use super::{Backing, BackingLimits, ByteCount};

fn recycle([secret, public]: [u8; 2]) -> (u8, u8) {
  let mut backing = Backing::reserve_at_boot(BackingLimits {
    bytes: ByteCount(2),
    objects: 2,
  })
  .unwrap();
  let private = backing.claim(ByteCount(1)).unwrap();
  let visible = backing.claim(ByteCount(1)).unwrap();
  backing.contents(private).unwrap().fill(secret);
  backing.contents(visible).unwrap().fill(public);

  backing.release(private).unwrap();
  let recycled = backing.claim(ByteCount(1)).unwrap();
  assert_eq!(private, recycled);
  let new = *backing.contents(recycled).unwrap().first().unwrap();
  let held = *backing.contents(visible).unwrap().first().unwrap();

  (new, held)
}

#[kani::proof]
#[kani::unwind(6)]
fn reusing_memory_does_not_disclose_the_previous_owners_data() {
  let before: u8 = kani::any();
  let alternative: u8 = kani::any();
  let public: u8 = kani::any();
  let left = recycle([before, public]);
  let right = recycle([alternative, public]);

  assert_eq!(left, (0, public));
  assert_eq!(left, right);
  kani::cover!(![&alternative, &0].contains(&&before) && public != 0);
}
