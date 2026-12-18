# Upstream patch series

The repo carries only patch files against pinned upstream sources,
never a vendored crate tree; nix materializes each patched tree at
build time (see `nix/patched-crates.nix` and `nix/probe-rs.nix`).
A patch is a derivative of the file it modifies, so each series below
carries the license of its upstream project, not the repository-wide
GPL-3.0-or-later grant.

| Series | Upstream project | Pin | License |
|--------|------------------|-----|---------|
| `edge-nal-embassy-*.patch` | [sysgrok/edge-net](https://github.com/sysgrok/edge-net), `edge-nal-embassy` subdirectory | crates.io `0.9.1` | MIT OR Apache-2.0 |
