# Pin and de-privilege the release workflow

Part of the fix plan in [security-audit-fixes.md](../developer/security-audit-fixes.md)
(WP-1). Findings: `F-0a68aa1eb2`, `F-64c4316d45`, `X-82f131e00d`,
`F-c1251b249a` (from the 2026-12 audit of `1eac77b`).

## Why

`release.yml` publishes the signed updater artifact. It consumes third-party
actions by mutable tag or branch (`tauri-apps/tauri-action@v0`,
`dtolnay/rust-toolchain@stable`, `swatinem/rust-cache@v2`,
`softprops/action-gh-release@v2`, `actions/checkout@v6`), so the upstream owner
of any of them can replace the code that runs in the job holding
`TAURI_SIGNING_PRIVATE_KEY` and `contents: write` — with no change visible in
this repository. The same workflow lets `actions/checkout` persist that
write-scoped token into the workspace git config and then runs `npm ci`
(dependency install scripts) in the same job.

The invariant: a step that holds a secret or a write token never executes code
this repository does not pin by commit.

## Work

- Pin every `uses:` in `.github/workflows/release.yml` and
  `.github/workflows/ci.yml` to a full 40-character commit SHA, keeping the
  human-readable version in a trailing comment.
- Set `persist-credentials: false` on every checkout except the one whose push
  step needs git credentials (none today: uploads use `gh` with `GH_TOKEN`).
- Add `.github/dependabot.yml` with a `github-actions` updater (weekly, one
  grouped pull request) so the pinned SHAs, not tags, are what gets bumped.
  `cargo`/`npm` version updates are intentionally absent: `cargo audit` and
  `npm audit fix` already cover advisories, and every crate bump is a Rust
  review.
- Keep `permissions:` at the job that needs it; drop `contents: write` from
  jobs that only build.

## Status

Implemented on `fix/security-audit`: every `uses:` is pinned to a commit SHA
with the version in a comment, `persist-credentials: false` is set on the
checkout steps, and `.github/dependabot.yml` keeps the SHAs moving. A tagged dry
run is still to do.

## Done when

- `grep -E "uses:.*@(v[0-9]|stable|main|master)$" .github/workflows/*.yml`
  returns nothing.
- `actionlint` is clean on both workflows.
- A tagged dry run reaches `publish-tauri` with the signing key still read from
  `secrets`, and the release assets are unchanged.
