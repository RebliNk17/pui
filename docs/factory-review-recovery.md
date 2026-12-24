# Resolving a blocked Factory review

A failed review is not a release approval. The task desk shows the failing step, recorded reason, findings when available, and saved worker output together. An empty findings list does not establish that an external source was checked.

- **Pre-build Secure:** confirm the requested source and scope. If a page needs sign-in, sign in yourself in Pui’s Browser, return to the approved URL, and retry Secure with a note explaining what changed. This step passes only when there is adequate evidence for Build, not when the repository already has no issues.
- **Post-build Secure or Evaluate:** use **Retry** for missing inputs. If the implementation needs changes, enter a note and use **Send revision to Build**. Existing candidate and release checks still apply.
- **No live run:** an interrupted run is not replayed automatically. Review the saved report and use the task’s recovery actions after fixing the blocker. An unresolved worker still requires the existing worker-exit review.

Pui does not import Chrome sign-in credentials. Use a normal sign-in in Pui or provide an approved export of the evidence if the site cannot be reached. Bookmark import is separate from authentication.

## Validation

The 103 focused Factory tests cover retrying the same step without approval, refusing to skip intake via revision, carrying intake findings to Build, preserving the final audit, and rendering the recovery card in light and dark themes. Strict Clippy and the full Rust runner passed (2,696 passed, 2 ignored) in the feature worktree.
