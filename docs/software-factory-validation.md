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
- The release-integrity follow-up below supersedes the original warning about unbound release contents. Automatic PR creation is intentionally not part of the verified release.
- Default budgets and change-size limits are displayed but cannot be edited on the Governance screen. The per-intent budget is editable before submission.

The independent audits of cloud transport, pull requests, hooks, teleport, connector installation and cross-window ownership are separate from this change. Passing these checks does not close those findings.

## Candidate-bound release follow-up (based on `64d4d4d8`)

Evaluate captures the run's linked worktree, branch and original HEAD, the workflow source fingerprint, index entries, and an immutable Git tree. The diff and scanner use the immutable tree (including new files). Check consent names the candidate; the host verifies it before checks, after each check and when the independent reviewer settles. Release requires a matching passed Evaluate stage; an assurance override or saved report cannot substitute. Partially staged, conflicted, sparse, opaque or over-limit inputs fail closed. Ignored files are outside Git evidence, not release contents; the live check process is not a sandbox.

Before release consent, a private index and unattached Git object establish the exact commit SHA. Preparation does not publish refs or stage files in the user's index. Consent shows the commit, parent, tree, message, paths, branch and optional push endpoint/ref. Publication locks the lane index, revalidates, and compares-and-swaps the local branch. Push uses Pui's single exact-OID push rather than resolving a mutable branch. Since GitHub creates PRs against branch names without an expected-head precondition, opening a PR and enabling Auto-fix are manual, separate actions. Existing non-Factory PR tools are unchanged.

Focused offline checks: `cargo test --offline --locked --bin pui factory:: -- --test-threads=2` (54 passed, including seven new release tests), `cargo clippy --offline --locked --all-targets -- -D warnings`, and `cargo fmt --all -- --check`. New fixtures use real local Git worktrees, staging and local commit objects/refs. Push-target preparation and refusal are local only: no push, remote PR, provider, installation or deployment was exercised. Full `scripts/test-rust.sh` remains an integration check, not evidence from this scoped run.
