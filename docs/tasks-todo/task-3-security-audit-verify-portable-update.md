# Make the portable update verify what it installs

Part of the fix plan in [security-audit-fixes.md](../developer/security-audit-fixes.md)
(WP-2). Findings: `X-b2845cc568`, `X-67a238db2c`, `F-81b2c8c58d`,
`X-b1c0e376e0`, `F-8a014c43bd`, `X-518ac1b102` (2026-12 audit of `1eac77b`).

## Why

`install_portable_update` (`src-tauri/src/commands/updater.rs`) verifies the hash
and the minisign signature of the downloaded bytes, but:

- the **version** and the artifact **identity** (`url`, `sha256`,
  `release_url`) come from `latest-portable.json`, which nothing signs — the
  client trusts the feed for exactly the fields the signature does not cover;
- the verified bytes are written to a **fixed** temp path
  (`%TEMP%\droidgear-portable-update.exe`) with `fs::write`, which follows a
  pre-planted file or symlink and never re-checks that the file it installs is
  the file it verified;
- the download has no byte cap and no destination policy: the URL is whatever
  the renderer passes (`update.url`), redirects are followed automatically.

The invariant: the bytes written over the executable are the bytes the signature
covered, for the version and platform the signature names; the fetch target is a
pinned host, not caller input.

## Work

- Sign the manifest in the release job: after writing `latest-portable.json`,
  run `tauri signer sign latest-portable.json` and upload
  `latest-portable.json.sig` beside it.
- Verify that manifest signature in the client with the embedded updater public
  key whenever the release publishes it, and take `version`, `url`, `sha256`,
  `signature` and `release_url` from that document only. `check_portable_update`
  shows that data; `install_portable_update` re-fetches and re-verifies instead
  of trusting the `PortableUpdateInfo` the renderer passes.
- Whether a release publishes the signature is the release owner s decision, so
  the client keeps it optional behind `REQUIRE_SIGNED_PORTABLE_MANIFEST`
  (default `false` in the first change). Turning it on is a one-line change once
  the release job has signed a few releases.
- Enforce the scheme and host allow-list on the manifest URL and on every
  redirect hop (`https` + the GitHub hosts), cap the download size, and stream
  into the cap instead of buffering an unbounded body.
- Write the artifact with `OpenOptions::new().create_new(true)` under a unique
  name, `sync_all`, then read the bytes back **through the same handle** and
  re-verify the SHA-256 before `self_replace`; delete the file on every error
  path.
- Restrict `release_url` in the renderer (`src/services/updater.ts`) to `https`
  on the release host before opening it.

## Status

Implemented on `fix/security-audit`: the release job signs
`latest-portable.json` and the client verifies it, the download is host- and
size-bounded, the artifact is created exclusively and re-verified from disk, and
the renderer restricts `releaseUrl`. Tests added for the URL policy, the
manifest signature, the sha256 check and the exclusive write. A signed release
dry run is still to do.

## Done when

- Unit tests cover the URL policy (accepts the real asset URL, rejects `http`,
  foreign hosts, `github.com.evil.tld`, userinfo), the size cap, and the
  exclusive create (an existing file at the target name is never reused).
- A release dry run produces `latest-portable.json` and `latest-portable.json.sig`,
  and a client older than the release still receives a clear error instead of
  installing unverified data.
- `cargo test -p droidgear` and `npm run check:all` pass.

## Note

The release job signs `latest-portable.json` from this change on, so every new
release carries `.sig`. The client accepts an unsigned manifest until the owner
flips `REQUIRE_SIGNED_PORTABLE_MANIFEST`, which is the point where the feed stops
being trusted for the fields the artifact signature does not cover.
