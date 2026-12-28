//! Run with `cargo kani -p console-kernel --lib --harness amd_vi_tables::proofs`.

use super::*;

#[kani::proof]
fn a_window_requires_complete_pages_inside_the_physical_and_bus_address_limits() {
  let base = kani::any::<u64>();
  let bytes = kani::any::<u64>();
  let admitted = DmaWindow::new(PhysicalPages { base, bytes });
  let end = u128::from(base) + u128::from(bytes);

  assert_eq!(
    admitted.is_ok(),
    !matches!(base, 0 | 0x1_0000)
      && base % 4096 == 0
      && bytes % 4096 == 0
      && bytes > 0
      && bytes <= 0x1f_0000
      && end <= 1_u128 << 52
  );
  kani::cover!(admitted.is_ok() && end == 1_u128 << 52);
  kani::cover!(matches!((&admitted, bytes), (Ok(_), 0x1f_0000)));
}

#[kani::proof]
fn each_entry_maps_exactly_one_granted_page_and_stays_inside_the_table() {
  let base = kani::any::<u64>();
  let bytes = kani::any::<u64>();
  let ordinal = u64::from(kani::any::<u16>());
  let window = match DmaWindow::new(PhysicalPages { base, bytes }) {
    Ok(window) => window,
    Err(InvalidWindow) => return,
  };
  let Ok(entries) = window.entries();
  let (minimum, maximum) = entries.size_hint();
  assert_eq!(u64::try_from(minimum), Ok(bytes / 4096));
  assert_eq!(maximum, Some(minimum));

  let byte_offset = ordinal * 4096;
  kani::assume(byte_offset < bytes);
  let Ok(entry) = window.page_entry(ordinal);
  let Ok(bus) = window.bus_address();
  let bus_page = bus + byte_offset;
  let physical_page = base + byte_offset;
  assert_eq!(bus, 0x1_0000);
  assert_eq!(entry.table_offset, (bus_page / 4096) * 8);
  assert!(entry.table_offset < 4096);
  assert_eq!(entry.word & 0x000f_ffff_ffff_f000, physical_page);
  assert_eq!(entry.word & !0x000f_ffff_ffff_f000, (7 << 60) | 1);
  kani::cover!(entry.table_offset == 4096 - 8);
}

#[kani::proof]
fn completion_accepts_only_the_value_encoded_for_its_own_command() {
  let previous = kani::any::<u64>();
  let mut sequence = CompletionSequence { last: previous };
  let observed = kani::any::<u64>();
  let address = kani::any::<u64>() & PHYSICAL_PAGE_MASK;

  match sequence.issue() {
    Ok(current) => {
      let Ok((command, data)) = current.command(address);
      assert_eq!(command & PHYSICAL_PAGE_MASK, address);
      assert_eq!(command & !PHYSICAL_PAGE_MASK, (1 << 60) | 1);
      assert!(data > previous);
      assert!(data > 0);

      let Ok(status) = current.observe(observed);
      assert_eq!(
        matches!(status, CompletionStatus::Complete),
        observed == data
      );

      let Ok(stale) = current.observe(previous);
      assert!(matches!(stale, CompletionStatus::Pending));
      kani::cover!(matches!(status, CompletionStatus::Complete));
    }
    Err(CompletionExhausted) => {
      assert_eq!(previous, u64::MAX);
      assert_eq!(sequence.last, previous);
      assert!(matches!(sequence.issue(), Err(CompletionExhausted)));
    }
  }
}
