# Parser testing

The 30 coverage-guided targets are ordinary Cargo test executables in an
isolated workspace. LibFuzzer, its transitive dependencies, and the reference
decoders are dev dependencies of that workspace.

```sh
cargo run --locked -p console-development-tasks --example parser-fuzz -- --runs 256
cargo run --locked -p console-development-tasks --example parser-fuzz -- --asan --runs 100000 jpeg png webp gif
```

The runner compiles the selected parsers with LLVM coverage instrumentation.
It uses checked-in seed inputs and a selection of existing media fixtures.
It writes generated inputs and crash artifacts to the selected build
directory under `corpus/` and `artifacts/`. Use `--build-dir` to keep runs
with different settings apart. See the [LLVM LibFuzzer manual](https://llvm.org/docs/LibFuzzer.html)
for directly replaying a saved input on a test executable.

```sh
cargo test --locked --manifest-path tools/parser-fuzz/Cargo.toml \
  --test conformance --test rasterizer_goldens
cargo test --locked -p console-core-path-rasterizer \
  --lib source_over_matches_scalar_for_full_lanes_and_tails
cargo test --locked -p console-core-video-decoding-aomedia-video-1 \
  --lib eight_tap_backends_match_scalar_over_phases_filters_and_odd_strides
```

The PNG comparison uses unmodified PngSuite fixtures from [libpng at
`1de8239`](https://github.com/pnggroup/libpng/tree/1de8239f30b0aeda0ae20a5c8f115007aeb6b600/contrib/pngsuite)
with the [upstream permission notice](fixtures/PNGSUITE-LICENSE). The tests
compare pixels with the `png` crate, DEFLATE and zlib with `flate2`, XML
element order with `quick-xml`, and TrueType headers with `read-fonts`.
The three rasterizer tests compare every pixel with independently constructed
expected images.

For the W3C XML test, download the [2013 conformance archive](https://www.w3.org/XML/Test/xmlts20130923.zip)
and leave it intact. The test reads selected valid and malformed standalone
examples from the archive. CI verifies SHA-256
`f9510b3532926e1b4c2e54855b021e4b8a66ec98a5337dcf4ff07e8a41968deb`.

```sh
XML_CONFORMANCE_ARCHIVE=/path/to/xmlts20130923.zip cargo test --locked \
  --manifest-path tools/parser-fuzz/Cargo.toml --test conformance -- --include-ignored
```
