//! Run with cargo kani -p console-core-universally-unique-identifiers --lib.
//! No entropy quality assumption. Any draw can repeat any earlier draw.

use super::*;

enum Job {}
enum Worker {}

fn draw(bytes: &mut [u8; 16]) -> Result<(), Never> {
  *bytes = u128::to_be_bytes(kani::any());
  Ok(())
}

#[kani::proof]
#[kani::unwind(4)]
fn two_claims_cannot_reuse_a_uuid_even_across_kinds() {
  let mut scope = Registry::<2>::EMPTY;
  let Ok(first) = Uuid::<Job>::v4(draw);
  let Ok(second) = Uuid::<Worker>::v4(draw);
  assert_eq!(scope.claim(first.0), Ok(Claim::Reserved));
  let [left, right] = scope.slots;

  let result = scope.claim(second.0);
  let [a, b] = scope.slots;

  match result {
    Ok(Claim::Reserved) => {
      assert_ne!(first.0, second.0);
      assert!([&a, &b].contains(&&second.0));
    }
    Ok(Claim::Occupied) => {
      assert_eq!(first.0, second.0);
      assert_eq!(left, a);
      assert_eq!(right, b);
    }
    Err(_) => unreachable!(),
  }
  assert!([&a, &b].contains(&&first.0));
}

#[kani::proof]
#[kani::unwind(10)]
fn every_returned_id_was_reserved_and_never_matches_an_existing_id() {
  let Ok(prior) = Uuid::<Job>::v4(draw);
  let issued = Uuid::<Worker>::reserve(draw, |id| {
    Ok::<_, Never>(if id.0 == prior.0 {
      Claim::Occupied
    } else {
      Claim::Reserved
    })
  });
  match issued {
    Ok(id) => {
      assert_ne!(id.0, prior.0);
      assert_eq!(
        id.0 & 0x00000000_0000_f000_c000_000000000000,
        0x00000000_0000_4000_8000_000000000000
      );
    }
    Err(IssueError::Collisions) => {}
    Err(_) => unreachable!(),
  }
}

#[kani::proof]
#[kani::unwind(10)]
fn a_batch_delivers_each_reserved_slot_once_in_order() {
  let requested: u64 = kani::any();
  let count = usize::try_from(requested.min(2)).unwrap();
  let mut claims = [0_u128; 2];
  let mut issued = 0;
  let mut batch = Batch::<Job, 2>::reserve_up_to(
    requested,
    |bytes| {
      assert_eq!(bytes.len(), count * 16);
      for slot in bytes.chunks_exact_mut(16) {
        slot.copy_from_slice(&kani::any::<[u8; 16]>());
      }
      Ok::<_, u8>(())
    },
    |id| {
      claims[issued] = id.0;
      issued += 1;
      Ok::<_, u8>(Claim::Reserved)
    },
  )
  .unwrap();
  assert_eq!(issued, count);
  for reserved in claims.into_iter().take(count) {
    assert_eq!(batch.next().unwrap().0, reserved);
  }
  assert!(batch.next().is_none());
}
