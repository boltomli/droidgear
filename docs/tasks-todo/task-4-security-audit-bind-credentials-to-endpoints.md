# Bind every stored credential to the endpoint it was issued for

Part of the fix plan in [security-audit-fixes.md](../developer/security-audit-fixes.md)
(WP-3). Findings: `X-de4af5c80a`, `X-8c6fc186ce`, `X-da62721882`,
`X-39d8f66d7a`, `X-0ad8728962`, `F-c52e2169e7`, `X-3315504e2d`,
`X-2872c183bd`, `F-bb391d69d0`, `F-10833b6f46` (2026-12 audit of `1eac77b`).

## Why

One root cause, eleven call sites: a key is stored at a level that is not bound
to the endpoint it was entered for, and each apply/switch/delete/import path can
re-attach it to a different `base_url`. The largest family in the audit — a
provider the user deletes, disables or switches away from keeps receiving that
key at its own endpoint, and the UI shows it as "no API key".

Examples: `resolved_api_key` falls back to `profile.api_key` for any provider
without a key (`codex.rs:406`), `setActiveProvider` copies the previous
provider's key (`codex-store.ts:477`), `auth.json`'s `OPENAI_API_KEY` is
attributed to whichever provider is active (`codex.rs:1172`), Hermes/OpenCode/Pi
apply paths rewrite the endpoint but keep the old credential.

The invariant: a credential is written next to the endpoint it was entered for,
or not written at all.

## Work

- One helper per family (`resolved_api_key` in `codex.rs`, the equivalents in
  `hermes.rs`, `opencode.rs`, `pi_merge.rs`, `claude.rs`) that returns a key only
  when the provider id matches the id the key was stored for; delete the
  profile-level fallback.
- Reject a profile whose `model_provider` names no provider instead of falling
  back to `HashMap` order (`codex.rs:372`), in save **and** apply.
- Changing `api`/`base_url`/`model_provider` removes the credential unless the
  user re-enters it in the same action (`hermes.rs:523`, `pi_merge.rs:156`).
- Mirror the rule in the stores: `setActiveProvider` must not inherit a key
  (`codex-store.ts:477`), `deleteProvider` must clear `modelProvider`/`apiKey`
  (`codex-store.ts:443`), and the TUI delete handler must do the same
  (`modal.rs:2309`).
- Add the credential-carrying Claude env keys to `CLAUDE_CONFLICT_ENV_KEYS`
  (`claude.rs:112`).

## Done when

- Rust tests per family: applying a profile with a keyless or changed endpoint
  writes no `experimental_bearer_token` / `api_key` for that provider, and the
  key of the provider it was entered for is still written.
- One Vitest test for the Codex store: activating a keyless provider leaves the
  profile key empty.
- The 64 owner facts of the audit that touch provider resolution are read first;
  several of them decide whether a specific path is live.
