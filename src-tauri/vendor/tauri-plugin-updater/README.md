# Vendored: tauri-plugin-updater 3.0.0-alpha.3

This directory is a copy of the published crate
[`tauri-plugin-updater 3.0.0-alpha.3`](https://crates.io/crates/tauri-plugin-updater/3.0.0-alpha.3)
(MIT / Apache-2.0), referenced from the workspace root through `[patch.crates-io]`.

## Why

The published alpha depends on `zip = "4"` on Windows, and `zip 4.6.1` carries the
archive-extraction advisories

| Advisory | Issue |
| -------- | ----- |
| RUSTSEC-2026-0367 | SUID/SGID bits preserved during extraction |
| RUSTSEC-2026-0368 | symlinks whose targets escape the destination directory |
| RUSTSEC-2026-0369 | Unix permissions applied through symlinks |
| RUSTSEC-2026-0429 | process abort on a symlink entry with a large declared size |
| RUSTSEC-2026-0545 | AES entries accepted without checking the authentication code |
| RUSTSEC-2026-0548 | extracted entries use local-header names that differ from the central directory |

All six are fixed in `zip >= 9`. Upstream's `v3` branch still requires `zip = "4"`,
so there is no plugin release to upgrade to yet.

Reachability from DroidGear: the plugin only unpacks a `.zip` updater bundle on
Windows (`ZipArchive::extract` into a temp dir) — and it does so **after**
verifying the minisign signature, so exploiting these requires a validly signed
malicious archive, i.e. a compromised update signing key. The patch is therefore
hygiene, not an exploited path — but it removes a dependency advisory from the
audit gate and costs two lines.

## What changed

Two independent patches.

### 1. `zip` 4 → 9 (advisory fix), `Cargo.toml` + `Cargo.toml.orig`

```diff
 [target.'cfg(target_os = "windows")'.dependencies.zip]
-version = "4"
+version = "9"
 optional = true
 default-features = false
+features = ["deflate-flate2-zlib-rs"]
```

`deflate-flate2-zlib-rs` keeps deflate-compressed bundles readable with a pure
Rust backend (the crate defaults are disabled upstream).

### 2. rustls crypto provider: ring → aws-lc-rs

`rustls 0.23.48` deprecated `rustls::crypto::ring::default_provider()`
("no support for post-quantum algorithms"), which made the whole build emit a
`#[warn(deprecated)]` on `src/updater.rs:583`. Upstream still pins the `ring`
provider.

```diff
 # Cargo.toml / Cargo.toml.orig
-rustls = { version = "0.23", default-features = false, features = ["ring"], ... }
+rustls = { version = "0.23", default-features = false, features = ["aws_lc_rs"], ... }
```

```diff
 # src/updater.rs (check_for_update)
-let _ = rustls::crypto::ring::default_provider().install_default();
+let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
```

No extra build cost: reqwest's `default-tls` (`aws-lc-rs`) already compiles
`aws-lc-rs` for the rest of the app, so this only makes the updater install the
*same* process-wide provider instead of a second one. Without this the updater's
ring provider would win the one-time `install_default()` race and downgrade every
other HTTPS client in the process.

`src/` is otherwise byte-identical to the published crate (only the three lines
above differ).

## How to remove

Once a published `tauri-plugin-updater` depends on `zip >= 9` **and** no longer
installs the deprecated `ring` provider:

1. delete this directory,
2. delete the `[patch.crates-io]` block in `src-tauri/Cargo.toml`,
3. `cd src-tauri && cargo update -p tauri-plugin-updater`,
4. `cd src-tauri && cargo audit` — it must stay clean.

Refresh after any upstream change:

```bash
CARGO_HOME=~/.cargo cargo vendor --versioned-dirs  # or re-copy from the registry cache
diff -ru <registry>/tauri-plugin-updater-3.0.0-alpha.3/src \
        src-tauri/vendor/tauri-plugin-updater/src
```
