# Composer redesign and send-to-cloud: validation

Based on `df1bd09`. Covers the one-card composer, `+` menu, settings row, readable model names, remembered branch, and sending a local chat to a connected cloud host.

## Passing

- `cargo clippy --offline --locked --all-targets -- -D warnings`.
- All serial, contention-sensitive groups from `scripts/test-rust.sh` (193 tests).
- Integration tests: `panel_keyboard`, `panel_vertical_keyboard`, `prompt_design` (10 tests).
- Cloud daemon: `npm test` in `daemon/` (5 tests), including a handoff against a real temporary Git repository.
- Native demo screenshots inspected in light and dark, from wide down to a 250-point composer.

## Bulk Rust phase: not one clean run

The last run, one test at a time, had 2,486 passes, 2 failures and 2 ignored. The Mac was under heavy unrelated load. Both failures were timeouts in code this change does not touch, and each then passed 3 of 3 isolated runs:

- `app::changes::git_files::ui_tests::narrow_zoom_loading_failure_and_stale_labels_fit_and_settle_without_repeated_git`
- `workspace::history::tests::real_existing_local_history_detached_unborn_and_cancel_never_change_head_index_or_status`

Earlier runs timed out in other Git and Jira tests, which passed in this run. No time limit or assertion was relaxed. The panel drag test now sends one pointer press per drag instead of two.

## Not validated

- Sending a chat to a real cloud host. The desktop request, the daemon import and the dialog were tested separately. A host must run this version to receive chats.
- `tsc` for the daemon: TypeScript is not installed locally.
