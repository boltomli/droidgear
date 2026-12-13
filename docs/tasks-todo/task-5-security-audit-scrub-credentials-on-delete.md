# A delete removes the credential everywhere the app copied it

Part of the fix plan in [security-audit-fixes.md](../developer/security-audit-fixes.md)
(WP-4). Findings: `X-2bfb62e005`, `X-4f9f78089e`, `X-6b0675d343`,
`X-29a45a97a0` (primitive), `X-1fedc85643`, `X-e07682e435`, `X-31b0996d20`,
`X-88ca3be11c`, `X-2739b41802` (2026-12 audit of `1eac77b`).

## Why

The app copies a credential into files it does not own: `~/.codex/config.toml`,
`~/.claude/settings.json`, `auth.json`, the playground task records, the model
list and the channel export templates. Deleting the profile, channel or provider
removes the record and leaves the copies live, which turns "delete" into an
ineffective revocation and re-binds old secrets to new endpoints.

Two related defects ride along: the TUI Factory screen writes the **global**
`~/.factory/settings.json` instead of the active profile file Droid launches
with, so a rotated key stays in the file that is read; and the auth-profile
switch commits its active marker while downgrading a failed `config.toml` apply
to a log warning.

The invariant: a deleted or overwritten record leaves no live copy of its secret
in any file the app wrote, and a write that reports success is the write the
applied profile needs.

## Work

- Implement delete as: remove from the store, scrub every derived file
  (`config.toml` table, `settings.json` env block, `auth.json` entry, model and
  export records, task records), then read back and verify.
- Route the TUI Factory screen through the active settings path
  (`droid_settings_files::get_active_settings_path_for_home`) for read, delete
  and rotate.
- Make the auth-profile switch fail atomically: apply first, commit the marker
  last, and restore the previous state on error.
- Keep the two-account case apart: a switch must not overwrite the snapshot the
  marker names.
- Playground tasks: re-attach a custom secret only when the recorded
  `source.base_url` still matches the current model entry.

## Done when

- Tests assert that after delete, `grep` of each derived file finds neither the
  key nor the provider id, and that a failed apply leaves the previous active
  profile intact.
- The TUI Factory rotate test targets the active settings file, not the global
  one.
