# Rebuilding the font fixtures

```sh
cargo run --locked -p console-development-tasks --example rebuild-font-fixtures
```

The runner installs the pinned FontTools and FreeType versions from
`requirements.txt` in its virtual environment. It uses those implementations
to compile fixture fonts and record reference outlines. Use `--venv PATH` to
reuse an existing environment.
