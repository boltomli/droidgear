# Vendored: tauri-plugin-dialog 3.0.0-alpha.4

This directory is a copy of the published crate
[`tauri-plugin-dialog 3.0.0-alpha.4`](https://crates.io/crates/tauri-plugin-dialog/3.0.0-alpha.4)
(MIT / Apache-2.0), referenced from the workspace root as a path dependency.

## Why

The published plugin is a valid Tauri 3 port, but it pins `rfd = "0.16"`, and
`rfd 0.16` pulls `gtk-sys 0.18`. `tauri 3.0.0-alpha.7` moved to `gtk 0.19`, i.e.
`gtk-sys 0.19`. Cargo allows only one crate with a given `links` value in a
dependency graph, and both `gtk-sys` versions declare `links = "gtk-3"`, so the
whole graph fails to resolve:

```
package `gtk-sys` links to the native library `gtk-3`, but it conflicts with a
previous package which links to `gtk-3` as well
```

The conflict is in Linux-only crates, but cargo resolves the full graph on every
platform, so it blocks the Windows and macOS builds as well.

The fix already exists upstream: `rfd 0.18.0` uses `gtk-sys 0.19`. It is only
unreachable because `^0.16` excludes `0.18` (for `0.x`, the minor is the
compatibility boundary). Upstream has not published a Tauri 3 dialog plugin
with `rfd 0.18` yet, so the pin is relaxed here.

## What changed

One line in `Cargo.toml` (`Cargo.toml.orig` keeps the upstream manifest for
diffing):

```diff
 [target.'cfg(any(target_os = "macos", windows, target_os = "linux", target_os = "dragonfly", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd"))'.dependencies.rfd]
-version = "0.16"
+version = "0.18"
 features = ["common-controls-v6"]
 default-features = false
```

The Rust sources are byte-identical to the published crate. `rfd 0.18` keeps the
whole API surface the plugin uses (`AsyncFileDialog::pick_file` / `pick_files` /
`pick_folder` / `pick_folders` / `save_file`, `AsyncMessageDialog::set_title` /
`set_description` / `set_level` / `set_buttons` / `set_parent` / `show`,
`FileHandle::path`, `MessageLevel`, `MessageButtons`, `MessageDialogResult`) with
the same signatures, and still provides the `gtk3` and `common-controls-v6`
features the plugin enables.

## Removing the vendored copy

1. Check whether upstream published a Tauri 3 dialog plugin with `rfd >= 0.18`:
   `https://crates.io/api/v1/crates/tauri-plugin-dialog/versions` and the
   `rfd` requirement of the newest `3.0.0-alpha.*`.
2. If yes: delete this directory, set
   `tauri-plugin-dialog = "3.0.0-alpha.<new>"` in `src-tauri/Cargo.toml`, then
   `cd src-tauri && cargo update -p tauri-plugin-dialog` and re-run
   `npm run check:all` + `cargo audit`.
3. If upstream stays on `rfd 0.16`, the `tauri 3.0.0-alpha.7` wave cannot be
   adopted at all — reverting to `tauri 3.0.0-alpha.6` is the only option.

## License

MIT / Apache-2.0, same as upstream. `LICENSE_MIT`, `LICENSE_APACHE-2.0` and
`LICENSE.spdx` are the upstream files.
