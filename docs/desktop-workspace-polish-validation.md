# Desktop workspace UI validation

The desktop simplification pass is based on `64d4d4d8`. It groups Session details, Pull request, and Background tasks under **Panels** (or **Views** in a compact window) and keeps Files, Browser, Changes, and Terminal directly accessible in the wide toolbar. Settings keeps search fixed above a scrollable, grouped list of 14 pages. No preference migration is needed.

## Evidence

- The final `./scripts/test-rust.sh` run completed all 25 result groups: 2,590 passed, zero failed, and two existing opt-in local benchmarks ignored. No failed tests were retried. Strict all-target Clippy (`--offline --locked -- -D warnings`), `cargo fmt --all -- --check`, `git diff --check`, and the debug build also passed.
- The panel test clicks the actual menu entries in wide and compact layouts, in both themes, and checks that the active chat and unsent draft survive switching. Settings tests cover zero-result search recovery, keyboard focus, reaching the last page at a short height, and layout across all pages. All three shared prompt-design guards passed.
- Native screenshots were compared for Chat, Settings, Scheduled tasks, Agents board, Pull requests, and Files. The baseline used `64d4d4d8` in light mode; the changed UI used light and dark mode. The final Files previews were recaptured after simplifying the hint to **Choose a workspace file to preview it.** A focused pointer test verifies that the preview and hint sit to the left of the file list and that a busy chat keeps its draft while a file is selected.

These are demo captures and local fixture results, not a production provider, remote pull request, or installation test.
