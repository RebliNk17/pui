# Software Factory: runtime and five-tab validation

This pass addresses two reported failures: a Factory worker could stay queued despite an available slot, and inspecting a worker could switch to an unrelated chat. The scheduler now treats Factory workers as runnable without requiring a chat completion report. The inspector resolves the worker against its owning stage or refiner; Back preserves the active chat and Factory draft.

## Checks and evidence

| Check | Result and scope |
| --- | --- |
| `./scripts/test-rust.sh` | 2,587 passed, 0 failed in 5m 31s, with no retries. The two existing ignored tests are opt-in local benchmarks for history preview and transcript layout. All contention-sensitive groups ran. |
| Focused `factory::` and `prompt_design` tests | 47 Factory tests and 3 shared prompt-design checks passed. Coverage includes slot admission, owner/model pinning, missing host results, stale worker IDs, verdict handling, loading context, and confirmation cancellation. These tests are included in the complete Rust run, not additional to its total. |
| `cargo clippy --offline --locked --all-targets -- -D warnings`; `cargo fmt --all -- --check` | Passed. |
| JavaScript and Python fixtures | 215 JavaScript tests passed with the installed Pi SDK and optional local status-line extension supplied; 47 Python packaging/release fixture tests passed. |
| Native views | Reviewed all five tabs in light and dark with `--demo-factory`, a temporary home and a fixture workspace. The floor board scrolls horizontally; List is an alternative. The egui fixtures also render at 620 and 1280 logical pixels and exercise selected controls with pointer and keyboard input. |

The runtime tests use the real Pui scheduler with stub Pi clients. The captures show synthetic data. Neither is a live provider, Jira, GitHub or production release test. No active Factory run had to be restarted or replayed for validation.

## Remaining limits

- The inspector shows a worker's input or permission request but cannot answer it. Inspecting is not approval.
- Cancelling prevents further stages; a host command already dispatched may finish. Review the worktree if its result is unknown.
- Release is not bound to the exact files evaluated earlier. Review current worktree contents before authorizing a release.
- Default budgets and change-size limits are displayed but cannot be edited on the Governance screen. The per-intent budget is editable before submission.

The independent audits of cloud transport, pull requests, hooks, teleport, connector installation and cross-window ownership are separate from this change. Passing these checks does not close those findings.
