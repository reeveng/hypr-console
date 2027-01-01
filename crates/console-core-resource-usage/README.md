# Hardware observations

Run `console-resource-usage hardware` for one live reading. It skips process
accounting and writes no log. Run `console-resource-usage hardware-history`
to summarize the local `used.jsonl` log. Add `--file PATH` to read another log.

On Linux the existing user timer runs `console-resource-usage note` roughly
every five minutes when installed and active. That command includes a hardware
snapshot with the regular resource reading. It honors the shared `measuring`
setting, which defaults to `on`. Setting it to `off` stops new readings from
this timer. Old logs remain readable. The full log may contain program names
and boot identifiers. Review the summary before sharing anything.

## Reading the report

- Each sample keeps one sensor per component. Critical takes priority over
  high, then readings below a known limit, then readings without limits.
  Ties favor the hottest. Peak refers to the selected readings. High and
  critical count samples in separate categories, including equality. A count
  cannot establish how long a threshold was exceeded between readings.
- Battery capacity compares the last reported full and design energy from
  the same reading. Charge level changes independently.
- One sample shows error totals. History adds only observable increases
  between adjacent readings with matching boot IDs and increasing timestamps
  on the monotonic clock, falling back to uptime. Missing readings, counter
  resets and restarts can hide errors. Unknown means the evidence is missing.
- The Linux provider checks up to 64 hardware monitor entries and reads
  channel 1 on recognized devices. It limits each attribute to 128 bytes and
  each PCIe error report to 4096 bytes. It skips devices reporting suspension
  and avoids alarm flags that clear on read. Power states can change during
  a read. The kernel may contact a device to obtain its temperature.
- Memory error counters cover EDAC controller `mc0`. PCIe errors concern
  the `nvme0` link. Drive media health requires separate diagnostics.

This collector performs no stress testing, component isolation, network
reporting or failure prediction. The Kani harnesses in `proofs/hardware.rs`
check threshold classification, sensor selection and counter arithmetic.
They assume the supplied observations are accurate.
