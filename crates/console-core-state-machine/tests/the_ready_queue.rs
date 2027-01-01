//! A single ready queue for many independently changing panels.
//! Panel IDs are stable from the first update through the end of the frame.

#![cfg(feature = "alloc")]

use console_core_number_conversion::index;
use console_core_state_machine::batch::{self, Batch};
use console_core_state_machine::distinct::{self, Changed, Distinct};
use console_core_state_machine::{Queue, SingleEffectMachine};

#[derive(Clone, Copy, Default)]
struct Panel {
  level: Distinct<u8>,
  paint: Batch<()>,
}

#[derive(Debug)]
struct MissingPanel(u16);

fn update(
  panels: &mut [Panel],
  ready: &mut Queue<u16>,
  id: u16,
  level: u8,
) -> Result<(), MissingPanel> {
  let Ok(at) = index(id);
  let panel = panels.get_mut(at).ok_or(MissingPanel(id))?;
  let Ok(change) = panel.level.observe(distinct::Request::Observe(level));

  match change {
    None => return Ok(()),
    Some(Changed) => {}
  }

  let Ok(signal) = panel.paint.observe(batch::Request::Push(()));

  match signal {
    Some(batch::Effect::Schedule) => {
      let Ok(()) = ready.offer(id);
    }
    Some(batch::Effect::Ready(())) | None => {}
  }

  Ok(())
}

fn burst(panels: &mut [Panel], ready: &mut Queue<u16>) -> Result<(), MissingPanel> {
  for _ in 0..1024 {
    update(panels, ready, 4095, 1)?;
    update(panels, ready, 7, 2)?;
    update(panels, ready, 4095, 3)?;
  }

  Ok(())
}

#[test]
fn only_changed_panels_are_visited_once_per_frame() -> Result<(), MissingPanel> {
  let mut panels = [Panel::default(); 4096];
  let Ok(mut ready) = Queue::with_capacity(2);
  let missing = update(&mut panels, &mut ready, 4096, 1);
  assert!(matches!(missing, Err(MissingPanel(4096))));
  burst(&mut panels, &mut ready)?;
  let Ok(mut frame) = ready.drain();

  for (id, level) in [(4095, 3), (7, 2)] {
    let panel_id = frame.next();
    assert_eq!(panel_id, Some(id));
    let Ok(at) = index(id);
    let panel = panels.get_mut(at).ok_or(MissingPanel(id))?;
    let Ok(output) = panel.paint.observe(batch::Request::Flush);
    assert_eq!(output, Some(batch::Effect::Ready(())));
    assert_eq!(panel.level, Distinct::Current(level));
  }

  let exhausted = frame.next();
  assert_eq!(exhausted, None);
  drop(frame);

  update(&mut panels, &mut ready, 4095, 3)?;
  update(&mut panels, &mut ready, 7, 4)?;
  let Ok(mut next) = ready.drain();
  let only = next.next();
  assert_eq!(only, Some(7));
  let end = next.next();
  assert_eq!(end, None);
  Ok(())
}
