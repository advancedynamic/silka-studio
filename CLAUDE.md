# CLAUDE.md

Silka Studio is a drag-and-drop builder for desktop applications, made with the silka framework (`../silka`). Its users are not programmers: nothing they do may need a terminal, a Rust toolchain or knowledge of code.

`docs/ARCHITECTURE.md` is the contract between the crates. Change it together with the code.

```bash
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all -- --check
cargo run -p silka-studio
cargo run -p studio-runtime --bin silka-player -- templates/admin
```

- Everything in the repository is written in English.
- Only `crates/runtime` and `crates/studio` may depend on `silka`.
- Text shown to users says what to do, without programming words ("list", not "array"; "formula", not "expression").
- A project file never contains a password, a token or an API key.
