# Mermaid renderer fixtures

These inputs come from [Merman v0.10.0-alpha.2](https://github.com/Latias94/merman/tree/a25f4e366236696bf962fcdd2ac325833ba9cdf0/fixtures)
under AGPL-3.0-or-later. Keep the upstream paths because the renderer reads
some files at compile time and others during tests.

From the repository root, render a sample flowchart to an SVG file.

```sh
cd forks/console-core-mermaid-renderer
mkdir -p target
cargo run --features all-diagrams,layout-cytoscape --example flowchart_debug_svg \
  < ../fixtures/flowchart/basic.mmd > target/flowchart.svg
```

From the renderer directory, run the library tests and the integration tests
for these inputs, hand-drawn paths, and theme decoding.

```sh
cargo test --features all-diagrams,layout-cytoscape --lib \
  --test architecture_layout_test --test class_layout_test \
  --test er_layout_test --test flowchart_layout_test --test state_layout_test \
  --test svg_entity_decode_test --test hand_drawn_seed_svg_test \
  --test diagram_theme_wire_test
```

This checkout contains a subset of the upstream corpus. Other integration
targets reference additional diagrams, browser captures, fonts, and SVG snapshots.
