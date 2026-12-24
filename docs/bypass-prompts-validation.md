# Bypass: no privacy-guard blocks or Agent Harbor prompts

The macOS privacy guard ran before the permission mode was considered and labelled its blocks "Auto". It now runs after Bypass, and only Auto mode uses the Auto label. `~` inside an `awk` program is no longer read as the home folder. In Bypass, Pui answers the Agent Harbor extension's own confirmation; other modes, other extensions and read-only workers still ask. The unmanaged-agent guard is unchanged and applies in every mode.

## Passing

- Strict clippy; `tests/permissions.test.mjs` (51), and the browser, PR, turn-UX and Ultracode extension tests.
- All serial Rust groups (193) and integration tests (10).

## Bulk Rust phase: one timeout

2,488 passed, 1 failed, 2 ignored. `app::changes::identity_setup::tests::local_identity_confirmation_escape_themes_zoom_never_writes` hit its Git deadline under load, in code this change does not touch, and passed 5 of 5 isolated runs. No limit was relaxed.

## Not validated

- A real Agent Harbor upload in Bypass. The response is covered by a test at the RPC boundary.
