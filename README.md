# Silka Studio

Build desktop applications for macOS, Windows and Linux by dragging and
dropping. No programming needed.

Silka Studio is made with [silka](https://github.com/advancedynamic/silka), and
so are the applications it builds.

**Status:** in development. The project format is ready; the runtime, the
installers and the Studio itself are being built. The design is described in
[docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

## For developers

Check out silka next to this repository:

```bash
git clone -b studio-components https://github.com/galihlasahido/silka
git clone https://github.com/advancedynamic/silka-studio
cd silka-studio
cargo test --workspace
```

## License

MIT or Apache-2.0, at your choice.
