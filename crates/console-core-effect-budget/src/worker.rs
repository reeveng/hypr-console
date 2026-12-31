use console_core_state_machine::{Never, portable::Effect};

#[doc = r#"A caller-defined measurement around an effect. No clock, registry or
allocation is required. Each invocation owns its initial reading.

The comparison can return a delta, a budget verdict, or both. Preserve
missing or reset counters in the report when a delta would be misleading.
A shared provider's readings include concurrent changes to that provider.

```
use console_core_effect_budget::WorkerBudget;
use console_core_state_machine::{Never, portable::Effect};

let Ok(bytes) = WorkerBudget::new(
  |buffer: &Vec<u8>| Ok(buffer.len()),
  |before, after: usize| Ok(after.checked_sub(before)),
);
let write = |buffer: &mut Vec<u8>| {
  buffer.extend_from_slice(b"ok");
  Ok::<_, Never>(())
};
let mut output = Vec::new();
let measured = bytes.measure(write, |growth| {
  assert_eq!(growth, Some(2));
  Ok(())
});
let Ok(()) = measured.run(&mut output);
```"#]
#[derive(Clone, Copy)]
pub struct WorkerBudget<Read, Compare> {
  read: Read,
  compare: Compare,
}

impl<Read, Compare> WorkerBudget<Read, Compare> {
  pub const fn new<Provider: ?Sized, Snapshot, Report>(
    read: Read,
    compare: Compare,
  ) -> Result<Self, Never>
  where
    Read: Fn(&Provider) -> Result<Snapshot, Never>,
    Compare: Fn(Snapshot, Snapshot) -> Result<Report, Never>,
  {
    Ok(Self { read, compare })
  }

  pub fn snapshot<Provider: ?Sized, Snapshot>(
    &self,
    provider: &Provider,
  ) -> Result<Snapshot, Never>
  where
    Read: Fn(&Provider) -> Result<Snapshot, Never>,
  {
    (self.read)(provider)
  }

  pub fn compare<Snapshot, Report>(
    &self,
    before: Snapshot,
    after: Snapshot,
  ) -> Result<Report, Never>
  where
    Compare: Fn(Snapshot, Snapshot) -> Result<Report, Never>,
  {
    (self.compare)(before, after)
  }

  #[doc = "Read only at execution time. Report after either outcome and forward"]
  #[doc = "the original result. Reporting itself is outside the measured interval."]
  #[must_use = "measurement starts when the effect runs"]
  pub fn measure<Value, Error, Provider: ?Sized, Snapshot, Report>(
    &self,
    work: impl Effect<Value, Error, Provider>,
    report: impl FnOnce(Report) -> Result<(), Never>,
  ) -> impl Effect<Value, Error, Provider>
  where
    Read: Fn(&Provider) -> Result<Snapshot, Never>,
    Compare: Fn(Snapshot, Snapshot) -> Result<Report, Never>,
  {
    move |provider: &mut Provider| {
      let Ok(before) = self.snapshot(provider);
      let result = work.run(provider);
      let Ok(after) = self.snapshot(provider);
      let Ok(change) = self.compare(before, after);
      let Ok(()) = report(change);
      result
    }
  }
}
