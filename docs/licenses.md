# License and Attribution Inventory

WoW Butler is licensed under **GPL-3.0-only** (see `LICENSE`).

## Bundled Assets

| Asset | License | Source |
| --- | --- | --- |
| Noto Sans / Noto Sans Mono fonts (`assets/fonts/`) | Apache License 2.0 | Google Fonts — see `assets/fonts/LICENSE` |
| App icons (`assets/icon/`) | GPL-3.0-only (project asset) | Created for this project |
| UI icons (Lucide via gpui-kit) | ISC License | [lucide.dev](https://lucide.dev) — bundled through `gpui-kit` |

## Rust Dependencies

Key dependencies and their licenses (full list: `cargo license` or `cargo deny`):

| Crate | License | Usage |
| --- | --- | --- |
| `gpui` / `gpui-kit` | Apache-2.0 | UI framework (Zed / longbridge) |
| `tokio` | MIT | Async runtime |
| `reqwest` | MIT/Apache-2.0 | HTTP client |
| `serde` / `serde_json` | MIT/Apache-2.0 | Serialization |
| `zip` | MIT | Archive extraction |
| `sha1` / `md-5` / `sha2` | MIT/Apache-2.0 | Fingerprints |
| `ksni` | MIT | Linux StatusNotifierItem tray |
| `dbus` | MIT/Apache-2.0 | Linux D-Bus (tray host detection) |
| `tray-icon` | MIT | Windows/macOS tray |
| `muda` | MIT/Apache-2.0 | Windows/macOS tray menus |
| `rfd` | MIT | Native file dialogs (XDG portal) |
| `open` | MIT | Open URLs/folders |
| `dirs` | MIT/Apache-2.0 | Platform directories |
| `chrono` | MIT/Apache-2.0 | Date/time formatting |
| `thiserror` | MIT/Apache-2.0 | Error types |
| `walkdir` | MIT | Directory traversal |
| `regex` | MIT/Apache-2.0 | Pattern matching |

All dependencies use permissive licenses (MIT, Apache-2.0, ISC, BSD) compatible
with GPL-3.0-only distribution.

## Packaging Tools (build-time only, not distributed)

| Tool | License | Usage |
| --- | --- | --- |
| `nfpm` | MIT | Linux deb/rpm/Arch + Windows MSI packaging |
| `just` | MIT | Task runner |
| Rust toolchain | MIT/Apache-2.0 | Compiler |

## Third-Party Services (not bundled)

The app communicates with these services via their public APIs; no code or
assets from them are bundled:

- CurseForge (API terms apply)
- Wago (API terms apply)
- WowUp Hub
- TukUI
- WoWInterface
- GitHub
