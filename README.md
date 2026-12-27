# Silka Studio

Build desktop applications for macOS, Windows and Linux by dragging and
dropping. No programming needed.

Silka Studio is made with [silka](https://github.com/advancedynamic/silka), and
so are the applications it builds.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/studio-dark.png">
  <img alt="The main window: components on the left, the page in the middle, the properties of a bar chart on the right and database tables below" src="docs/images/studio-light.png">
</picture>

**Status:** in development, not released yet. How to use it is in
[docs/GUIDE.md](docs/GUIDE.md), and how it is made in
[docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

## Screenshots

A new project begins with a description for the assistant or with a template:

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/start-dark.png">
  <img alt="The start screen with a text field for a description and four templates" src="docs/images/start-light.png">
</picture>

The shop from the first picture, built and running on a Mac with records from
PostgreSQL:

| Overview | Customers |
| --- | --- |
| ![Key figures and a chart of the orders](docs/images/built-app.png) | ![A table of customers](docs/images/built-app-table.png) |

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

## Support

If silka is useful to you, consider supporting its development:

[![Support via PayPal](https://img.shields.io/badge/PayPal-Support-00457C?style=for-the-badge&logo=paypal&logoColor=white)](https://paypal.me/abahido)
[![Support via Lynk.id](https://img.shields.io/badge/Lynk.id-Support-FB6B35?style=for-the-badge&logo=kofi&logoColor=white)](https://lynk.id/abahido/s/z52m3ekew032)
