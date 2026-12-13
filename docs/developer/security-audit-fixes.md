# Security audit — fix plan

Source: defensive source audit of commit `1eac77b` (full report and evidence:
`~/security-audit-skill/droidgear/run-1/FINAL-REPORT.md`, outside the repo).
The audit is read-only and static: every finding is a source claim that a second
read-only agent re-checked. Reproduce a claim by reading the cited line before
acting on it.

Scope of this plan: **97 findings** that survived the second check
(26 medium, 71 low; 0 high, 0 critical after re-check), **9 primitives** (real
weakness, needs a second defect), **64 facts** that only an owner can confirm
(listed in [security-audit-owner-facts.md](./security-audit-owner-facts.md)). 70 candidate
findings were refuted or found not to be security defects; they are **not** work
items, see "Accepted, not fixed".

## How to read the priorities

Most findings here need one of three preconditions. The plan orders the work by
how little the attacker needs:

1. **No precondition beyond an upstream or local write** — release/CI pipeline,
   update installer. These ship code to every user, so they come first.
2. **A hostile or compromised peer the user configured** — a channel/gateway
   that answers the app (keys sent to the wrong endpoint, SSRF, unbounded
   reads). The user chose that peer, but did not choose to give it another
   provider's credential or the loopback interface.
3. **Script execution inside the app webview (an XSS)** — several medium
   findings become critical the moment one XSS exists, because the webview is
   granted `pty:default` (arbitrary program spawn as the user). Treat "an XSS
   would upgrade these to critical" as the reason to fix the cheap ones, not as
   a reason to defer them.

The invariant to hold in every work package (WP) is written as one sentence:
if a fix does not enforce that sentence at the last decision point, it is not
the fix.

---

## P0 — Release and update path (ships to every user)

Status: **implemented on `fix/security-audit`** (WP-1, WP-2). The remaining work
packages are open; each has a task file in `docs/tasks-todo/` for P1.

### WP-1 Pin and de-privilege the release workflow · effort S · 4 findings

| id           | sev    | line                                | ask                                                                                       |
| ------------ | ------ | ----------------------------------- | ----------------------------------------------------------------------------------------- |
| F-0a68aa1eb2 | M      | `.github/workflows/release.yml:106` | `uses:` refs are mutable tags/branches in the job holding the signing key                 |
| F-64c4316d45 | M      | `.github/workflows/release.yml:78`  | `actions/checkout` persists a `contents: write` token, then `npm ci` runs install scripts |
| X-82f131e00d | L      | `.github/workflows/release.yml`     | same root cause on the other checkout in that workflow                                    |
| F-c1251b249a | L·prim | `.github/workflows/ci.yml:24`       | CI gate consumes the same unverified actions                                              |

**Invariant:** no workflow step that holds a secret or a write token executes
code that the repository does not pin by commit.

Fix: pin every `uses:` to a 40-char SHA (version in a trailing comment), add
Dependabot `github-actions`, set `persist-credentials: false` on checkout steps
outside the push step, and run `npm ci --ignore-scripts` where install scripts
are not needed. Test: `actionlint` plus a repo check that no `uses:` ends in a
tag/branch.

### WP-2 Make the update path verify what it installs · effort M · 6 findings

| id           | sev    | line                                    | ask                                                                             |
| ------------ | ------ | --------------------------------------- | ------------------------------------------------------------------------------- |
| X-b2845cc568 | M      | `src-tauri/src/commands/updater.rs:143` | version and artifact identity are outside the minisign signature                |
| X-67a238db2c | L      | `src-tauri/src/commands/updater.rs:151` | verified bytes are not the file that gets replaced (fixed temp path)            |
| F-81b2c8c58d | L·prim | `src-tauri/src/commands/updater.rs:147` | installer fetches a caller-supplied URL with no allow-list, timeout or size cap |
| X-b1c0e376e0 | L·prim | `src-tauri/src/commands/updater.rs:92`  | `release_url` opened in the OS browser with no scheme/host check                |
| F-8a014c43bd | L      | `src/services/updater.ts`               | renderer opens the manifest URL directly                                        |
| X-518ac1b102 | L      | `src/services/updater.ts`               | no navigation policy on the opened URL                                          |

**Invariant:** the bytes written over the executable are the bytes the signature
covered, for the version and platform the signature names; the URL is a
configurable allow-list, not caller input.

Fix: install from an exclusively created file whose hash and signature are
re-verified after the write, cap the download size, restrict the fetch to the
GitHub hosts, and restrict `releaseUrl` to `https` on the release host. Whether a
release also signs `latest-portable.json` stays the release owner s decision: the
client verifies that signature whenever the release publishes it
(`REQUIRE_SIGNED_PORTABLE_MANIFEST`), and accepts an unsigned manifest while the
release does not publish one.

---

## P1 — Credential and endpoint binding (one endpoint's key sent to another)

One root cause, 19 findings: a key is stored at a level that is not bound to the
endpoint it was issued for, and every apply/switch/delete path can re-attach it
to a different `base_url`. Fix as one change with one shared helper, or the
sibling paths will drift again.

### WP-3 Key never follows a different endpoint · effort L · 10 findings

| id           | sev | line                                         | ask                                                                                                  |
| ------------ | --- | -------------------------------------------- | ---------------------------------------------------------------------------------------------------- |
| X-de4af5c80a | M   | `crates/droidgear-core/src/codex.rs:372`     | dangling `model_provider` → profile key written as another provider's bearer token                   |
| X-8c6fc186ce | M   | `src/store/codex-store.ts:477`               | activating a keyless provider copies the previous provider's key                                     |
| X-da62721882 | M   | `src/store/codex-store.ts:477`               | profile-level key applied to whichever provider is active                                            |
| X-39d8f66d7a | M   | `src/store/codex-store.ts:319`               | switching `openai` → `custom` reuses an unbound key                                                  |
| X-0ad8728962 | M   | `crates/droidgear-tui/src/tui/modal.rs:2309` | TUI provider delete reassigns the provider but keeps the key                                         |
| F-c52e2169e7 | M   | `crates/droidgear-core/src/codex.rs:1172`    | `auth.json` `OPENAI_API_KEY` attributed to any active provider                                       |
| X-3315504e2d | M   | `crates/droidgear-core/src/hermes.rs:523`    | upsert rewrites `api` but keeps the old `api_key`                                                    |
| X-2872c183bd | M   | `crates/droidgear-core/src/opencode.rs:402`  | apply only inserts `auth.json`, so a new endpoint pairs with the old credential                      |
| F-bb391d69d0 | M   | `crates/droidgear-core/src/pi_merge.rs:156`  | model `headers` never come from the profile, so a stale credential header survives a base-URL change |
| F-10833b6f46 | M   | `crates/droidgear-core/src/claude.rs:112`    | conflict env-key list omits inherited credential variables                                           |

**Invariant:** a credential is written next to the endpoint it was entered for,
or not written at all.

Fix: one Rust helper (`resolved_api_key` equivalent) that returns a key only when
the provider id equals the id the key was stored for; delete the profile-level
fallback; reject a profile whose `model_provider` names no provider instead of
falling back to `HashMap` order; make "change `api`/`base_url`" remove the
credential unless the user re-enters it. Mirror it in `codex-store.ts`
(`setActiveProvider`, `deleteProvider`). Tests: Rust unit tests per provider
family asserting that applying a profile with a keyless/changed endpoint writes
no bearer token; one Vitest test for the store.

### WP-4 A delete removes the credential everywhere it was copied · effort M · 9 findings

| id           | sev    | line                                                   | ask                                                                                              |
| ------------ | ------ | ------------------------------------------------------ | ------------------------------------------------------------------------------------------------ |
| X-2bfb62e005 | M      | `crates/droidgear-core/src/codex.rs:803`               | deleting a Codex profile leaves its bearer token in the live `config.toml`                       |
| X-4f9f78089e | M      | `crates/droidgear-core/src/factory_settings.rs:400`    | TUI Factory editor writes the global `settings.json`, not the active profile Droid launches with |
| X-6b0675d343 | M      | `crates/droidgear-core/src/video.rs:252`               | playground tasks keep a historical base URL and re-attach the current key                        |
| X-29a45a97a0 | M·prim | `crates/droidgear-core/src/dsh.rs:918`                 | provider delete keeps its credential ref; a later provider adopts it                             |
| X-1fedc85643 | L      | `crates/droidgear-core/src/claude.rs:819`              | deleting a Claude profile leaves its token in `~/.claude/settings.json`                          |
| X-e07682e435 | L      | `crates/droidgear-core/src/codex_auth_profiles.rs:466` | switch commits the marker but only logs a failed apply                                           |
| X-31b0996d20 | L      | `crates/droidgear-core/src/codex_auth_profiles.rs:419` | switch overwrites the snapshot the marker names (two accounts, one identity)                     |
| X-88ca3be11c | L      | `src-tauri/src/commands/channel_export.rs:39`          | deleting an export template leaves a plaintext copy of every channel key                         |
| X-2739b41802 | L      | `src/store/channel-store.ts:154`                       | deleting a channel leaves its key in derived configs                                             |

**Invariant:** a deleted or overwritten record leaves no live copy of its secret
in any file the app wrote.

Fix: implement "delete" as delete-from-store **and** scrub every derived file
(`config.toml`, `settings.json`, `auth.json`, model/export stores, task records),
then verify by reading back. Route the TUI Factory screen through the active
settings path so delete/rotate hit the file that is actually launched.

---

## P2 — Command execution on the Windows launch path

### WP-5 Never build a shell command from data · effort M · 3 findings

| id           | sev | line                                         | ask                                                                                                                                             |
| ------------ | --- | -------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------- |
| X-ae5482dab3 | M   | `src-tauri/src/utils/terminal_launch.rs:65`  | a channel's model id reaches the generated `.cmd`; `escape_cmd_value` is not cmd quoting (chain-confirmed: hostile gateway → command execution) |
| F-df7234526c | M   | `src/components/droid/TerminalView.tsx:409`  | clipboard text written raw to the PTY, bypassing bracketed paste                                                                                |
| F-3d983f224e | L   | `src-tauri/src/utils/terminal_launch.rs:197` | secret-bearing launch script created with default permissions, chmod 0700 afterwards                                                            |

**Invariant:** data never becomes command syntax; the child gets values as argv
and env, not as text a shell re-parses.

Fix: render the wrapper so program/argv/cwd/env are not interpolated into a cmd
line (spawn directly, or hand the values to the wrapper through a file or
positional parameter). Where a string must be emitted, replace
`escape_cmd_value`/`quote_cmd` with correct cmd quoting **and** allow-list the
model id charset at import (`normalize_profile`). Replace `pty.write(text)` with
`terminal.paste(text)`. Create the script with `atomic_write_private` and verify
its mode before the secret is written.

---

## P3 — SSRF and unbounded fetches in the media/download paths

### WP-6 One destination policy for every outbound fetch · effort L · 12 findings

| id           | sev | line                                          | ask                                                       |
| ------------ | --- | --------------------------------------------- | --------------------------------------------------------- |
| F-6288e31894 | M   | `src-tauri/src/commands/playground.rs:153`    | IPv4-mapped IPv6 literals bypass the local-address filter |
| F-168ac20756 | M   | `src-tauri/src/commands/playground.rs:154`    | same filter, second copy                                  |
| F-5f0ddc9fd3 | M   | `src-tauri/src/commands/playground.rs:266`    | resolved once, re-resolved on connect (DNS rebinding)     |
| F-b391504465 | M   | `src-tauri/src/commands/playground.rs:277`    | post-redirect check sees only the final URL string        |
| F-08af090a4b | M   | `src-tauri/src/commands/playground.rs:278`    | redirect target validated after the request was sent      |
| X-2358a91f6c | M   | `crates/droidgear-core/src/video.rs:1056`     | video content download has no destination control at all  |
| F-e6ddcf73ad | L   | `crates/droidgear-core/src/image.rs:1271`     | image response URLs fetched with no host policy           |
| F-c1a3849487 | L   | `crates/droidgear-core/src/playground.rs:350` | peer response buffered with no size limit                 |
| F-0611c2c013 | L   | `src-tauri/src/commands/playground.rs:284`    | media body read into memory with no size limit            |
| F-cf88a88ff5 | L   | `src-tauri/src/commands/playground.rs:284`    | same sink, second id                                      |
| F-0eba1f4e0d | L   | `crates/droidgear-core/src/video.rs:1099`     | video streamed to disk with no size limit                 |
| F-87ba943735 | L   | `crates/droidgear-core/src/image.rs:1287`     | body buffered in full before the cap                      |

**Invariant:** every outbound request resolves once, checks the resolved
address, and dials the address it checked; redirects are followed manually with
the same check on each hop; every body has a byte cap.

Fix: one shared guard (`ensure_remote_target_is_routable` already exists — make
it the only path, add `to_ipv4_mapped()`, reject mixed public/private
resolutions, dial the vetted IP via `ClientBuilder::resolve`), `Policy::none()`
with manual hops, and byte caps on every read.

---

## P4 — Name and path confinement

### WP-7 One confinement helper for every caller-supplied name · effort M · 7 findings

| id           | sev    | line                                           | ask                                                                  |
| ------------ | ------ | ---------------------------------------------- | -------------------------------------------------------------------- |
| F-283c0c8c76 | M·prim | `crates/droidgear-core/src/sessions.rs:423`    | session detail reads any `*.jsonl` / `*.settings.json`               |
| F-2ab6b21c3c | L·prim | `crates/droidgear-core/src/sessions.rs:327`    | `list_sessions` joins the caller's `project` unconfined              |
| X-0e5d634cad | L      | `crates/droidgear-core/src/dsh.rs:724`         | DSH profile name joins the patch path on read/delete/status          |
| X-9b5fe7f707 | L      | `crates/droidgear-core/src/dsh.rs:858`         | provider save/delete rewrite the patch file without the profile lock |
| X-31d27ede0b | L      | `crates/droidgear-core/src/pi_sessions.rs:275` | session parser buffers an unbounded file                             |
| F-5be82dfe18 | L      | `crates/droidgear-core/src/dsh.rs:1355`        | byte slice of a peer body panics on a char boundary (also WP-9)      |
| F-c7d491f1d6 | L      | `crates/droidgear-core/src/dsh.rs:1349`        | Google-style key placed in the URL and echoed in the error           |

**Invariant:** every caller-supplied name is a single path component validated by
`storage::validate_child_name`, and every caller-supplied path passes
`storage::canonicalize_within` before it is opened, written or unlinked — on all
four operations, not only on save.

Fix: move the check into the path builders (`*_dir_for_home`,
`*_patch_path_for_home`) so no caller can forget it; reuse the profile lock in the
dsh writer.

---

## P5 — Secret files and file modes

### WP-8 Owner-only, created owner-only · effort M · 6 findings

| id           | sev | line                                                   | ask                                                                                                  |
| ------------ | --- | ------------------------------------------------------ | ---------------------------------------------------------------------------------------------------- |
| X-5d0dd2abb5 | M   | `crates/droidgear-core/src/channel.rs:148`             | `atomic_write_private` compiles its mode out on Windows, so `auth/<id>.json` inherits the parent ACL |
| X-2918f9045b | L   | `crates/droidgear-core/src/codex_auth_profiles.rs:363` | copied `auth.json` keeps the source mode                                                             |
| F-a0ed6a934f | L   | `crates/droidgear-core/src/droid_settings_files.rs`    | sibling store with the same copy pattern                                                             |
| X-31744c2000 | L   | `src-tauri/src/commands/recovery.rs`                   | recovery files written before their mode is applied                                                  |
| X-138cadb862 | L   | `src-tauri/src/commands/recovery.rs`                   | same, second sink                                                                                    |
| F-3d983f224e | L   | `src-tauri/src/utils/terminal_launch.rs:197`           | launch script with the secret is 0700 only after creation                                            |

**Invariant:** a file that holds a secret is created with the restrictive mode or
ACL, never opened first and tightened afterwards; on Windows the DACL is set
explicitly or the write fails closed.

Fix: implement the Windows branch of `atomic_write_private` (explicit DACL to the
current user, or `icacls` equivalent through the Windows API) and route every
secret copy through it, including `fs::copy` sites (`restrict_to_owner` after a
copy is not enough — copy into a private file you create).

---

## P6 — Robustness against a hostile peer (panics and unbounded reads)

### WP-9 No panic, no unbounded buffer on remote input · effort M · 16 findings

| family                              | ids                                                                                              |
| ----------------------------------- | ------------------------------------------------------------------------------------------------ |
| byte-slice panic on a char boundary | F-7bb2d477e7, F-d42635b61e, X-2874a70255, F-08d53c69a7, F-5be82dfe18, F-475c37364a               |
| unbounded body / rows / pagination  | F-67ce0f85f0, F-df7c0a6888, F-bb7a779d79, F-07fbfa7dab, F-2f04432d65, F-b09b3390f0, F-4c714376a4 |
| unredacted peer data in logs/errors | F-b087d97022, F-1638de7ac2                                                                       |
| dependency parser depth             | X-18e8a9e889 (`serde_json` `RawValue` recursion)                                                 |

**Invariant:** every read of a peer's body has a byte cap, every slice is
char-boundary safe, and every list has a row cap; a hostile response degrades to
an error, never to an abort (`panic = "abort"` makes every panic a crash).

Fix: `body.chars().take(n)`, `resp.bytes()` with a cap, page/row caps, and enable
`serde_json`'s recursion limit (`disable_recursion_limit` must stay off) — or
cap the body before parsing.

---

## P7 — Disclosure through UI, terminal and logs

### WP-10 Mask secrets and neutralise terminal control characters · effort S · 9 findings

| id           | sev    | line                                                                 | ask                                                                                           |
| ------------ | ------ | -------------------------------------------------------------------- | --------------------------------------------------------------------------------------------- |
| F-276b426184 | M      | `crates/droidgear-tui/src/ui.rs:321`                                 | untrusted config/session text rendered as a ratatui `Span` with control/ESC characters intact |
| F-f7f3ecf4d0 | L      | `crates/droidgear-tui/src/ui.rs:1108`                                | MCP env/header values (bearer tokens) shown in clear text                                     |
| F-c1aa319419 | L      | `crates/droidgear-tui/src/tui/keys_mcp.rs:412`                       | MCP credential editor renders stored values unmasked                                          |
| X-9a54c8359e | L      | `crates/droidgear-tui/src/tui/modal.rs:571`                          | channel token keys printed in a select list                                                   |
| F-addef97de3 | L      | `src/components/droid/TerminalView.tsx` + `src/lib/notifications.ts` | PTY-controlled OSC 9 raises unbounded native notifications                                    |
| X-5e6f7bd09a | L·prim | `crates/droidgear-core/res/dsh-config-schema.json:7856`              | `subagent-codex.env` ships `secret: false`                                                    |
| F-17d869814e | L      | `src/components/claude/ClaudeFeatureList.tsx:171`                    | settings preview renders the stored bearer token                                              |
| F-a55fc88353 | L      | `src/components/droid/McpPage.tsx`                                   | MCP credential field rendered in clear text                                                   |
| X-783e0dcece | L      | `src/components/minimax/ProviderDialog.tsx`                          | provider key shown without masking                                                            |

**Invariant:** a secret is masked wherever it is displayed, and text that comes
from a file or a peer is stripped of C0/C1 control characters before it becomes
terminal output.

Fix: one `sanitize_for_terminal()` helper used at every `Span::raw`/`format!`
site that takes external values; a `mask_secret()` helper for both front ends;
stop forwarding OSC 9 to native notifications (or bound its rate and length).

---

## P8 — Front-end import boundaries

### WP-11 Validate imported data, do not cast it · effort S · 8 findings

| id           | sev    | line                                                       | ask                                                                                              |
| ------------ | ------ | ---------------------------------------------------------- | ------------------------------------------------------------------------------------------------ |
| F-20e85f4b14 | L·prim | `src/lib/claude-settings-mapping.ts:122`                   | a settings-document model name becomes a raw `modelSettings` key and pollutes `Object.prototype` |
| F-dad3206f67 | L      | `src/components/channels/ChannelImportDialog.tsx:49`       | duplicate detection and merge disagree after trimming                                            |
| F-fddf4c9237 | L      | `src/components/models/ModelConfigPage.tsx`                | JSON import applied without schema or ownership checks                                           |
| F-a0d77f2d08 | L      | `src/components/models/ModelConfigPage.tsx`                | import can overwrite another entry's endpoint                                                    |
| F-7a3eccde14 | L      | `src/components/openclaw/ProviderDialog.tsx`               | typed import validation gaps                                                                     |
| F-3761cb0a22 | L      | `src/components/pi/PiImportFromChannelDialog.tsx`          | channel import validation gaps                                                                   |
| F-c801bcb350 | L      | `src/components/playground/shared/model-import-dialog.tsx` | import validation gaps                                                                           |
| F-d4f58987de | L      | `crates/droidgear-core/src/copilot_runtime.rs`             | launcher value reachable from imported profile data                                              |

**Invariant:** imported JSON is parsed into a validated schema (zod or a hand
written checker) before any field is applied; unknown/mismatched fields are
rejected, not coerced; object keys from files never reach a prototype.

Fix: `zod.safeParse` per import format, reject on unknown keys, use
`Object.create(null)`/`Map` for `modelSettings`, and bound entry counts.

### WP-12 Keep `eval` out of the code generator · effort S · 2 findings

| id           | sev | line                                     | ask                                                                                                       |
| ------------ | --- | ---------------------------------------- | --------------------------------------------------------------------------------------------------------- |
| F-38751c657b | L   | `scripts/gen-dsh-config-schema.mjs:2798` | `disabled: !!js` from a DSH checkout runs through `new Function` with the real `process`/`fetch` in reach |
| F-149ab0005e | L   | `scripts/gen-dsh-config-schema.mjs`      | secret-role detection falls back to treating a field as non-secret                                        |

**Invariant:** the generator evaluates no expression from the ingested checkout;
it either parses into a tiny boolean sublanguage or refuses.

---

## Accepted, not fixed (70 refuted or not security)

These are recorded so nobody re-opens them without new evidence:

- **`pty:default` granted to the main window** — that _is_ the terminal feature;
  the same webview already holds `spawn(file, args, cwd, env)`, so a "wider"
  program choice adds nothing. Keep it, and treat any webview XSS as RCE.
- **Own-user-only lost updates** (settings saves, `openclaw` `agents.list`
  overwrite, TUI/GUI marker races): one principal, its own files.
- **`-Path`/`test_provider_connection` SSRF** with the operator's own typed URL:
  no less-trusted party supplies it; the duplicate endpoints are already covered
  by WP-6.
- **`allowScripts` in `package.json`** is an inert field (hardening note, not a
  defect) — handled by WP-1 anyway.
- **Codex `auth.json` corrupt → deleted**: the owner's own file, no boundary
  crossed (still worth the one-line `unwrap_or_default` fix if touched).

## Facts for the owners (64)

The audit lists one fact per entry that only an owner can check (a CLI's
behaviour, a deployed file mode, the DSH source tree, a locked crate's default
permission set). Read them from `FINAL-REPORT.md` → "Facts for the owners" before
closing WP-3, WP-4 and WP-7; several of them decide whether a finding is live.

## Suggested PR split

1. `fix(ci): pin actions, drop persisted creds` — WP-1
2. `fix(updater): sign metadata, verified install` — WP-2
3. `fix(profiles): bind credentials to endpoints` — WP-3 (+ shared helper)
4. `fix(profiles): scrub credentials on delete` — WP-4
5. `fix(launch): no shell string, correct quoting` — WP-5
6. `fix(ssrf): single destination policy` — WP-6
7. `fix(paths): confine names and paths` — WP-7
8. `fix(secrets): owner-only files on Windows` — WP-8
9. `fix(http): caps and panic-free slicing` — WP-9
10. `fix(ui): mask secrets, strip terminal escapes` — WP-10
11. `fix(import): schema validation` — WP-11 + WP-12

Each PR: the invariant above in the description, a test that fails before the
fix, and `npm run check:all` green.

## Re-verifying after fixes

The audit baseline is `~/security-audit-skill/droidgear/run-1/report/baseline.json`.
A later run reviews only the units whose files changed and does not re-report a
finding it already listed, so the next audit is cheap:

```bash
node "$SKILL_DIR/unit-review/plan-units.cjs" --repo . --out "$OUT/plan" --baseline <baseline.json>
```

with `--stale-only`, then the unit review, the second check and the passes that
`advise.cjs` lists.
