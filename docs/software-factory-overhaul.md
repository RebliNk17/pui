# Software Factory overhaul

## Secure gate
The failing runs had several causes: a second tool guard rejected the browser tools, the Plan-mode prompt told read-only workers they had no network access, a read failed as soon as a site redirected or rewrote its URL, and nobody could accept evidence that was already good enough.

- A worker asks to open a page. The user signs in and chooses **Share this page**; the read waits (up to 15 minutes) and covers only that exact address. If the address changes, Pui asks for it to be shared again.
- **Use this evidence** records the user's decision and starts Build. It is not a pass: the audit after Build still has to succeed.
- A failed review before Build survives an app restart.

## Lifecycle
- A chat that owns a run is not released while idle. A changed model or mode pauses the run instead of failing it.
- A retry after Build starts at Build, because the worktree belongs to the old run. User decisions carry over.
- Worker questions can be answered on the task and in the worker pane.
- Check output is read to the end and its tail is kept. The limit is 20 minutes, and a timeout stops the process group.
- With hidden checks, repairs receive only the section the evaluator wrote for Build. Reviewers receive the changed files and patch. A missing verdict asks for a new review.
- A failed push retries only the push. A missing commit or `origin` is reported before Build.
- Jira watching uses a chosen repository and ignores tickets that were already in a trigger status.

## Interface
- New task is its own page: notes first, then a review of the drafted fields, with the actions always visible.
- The queue is one list with Jira on a separate tab. Task titles use at most two lines.
- Decisions sit in the same box as the note they use. Other actions are icons with names on hover and for assistive technology.

Preview with `--demo-factory=new-task`, `new-task-review`, `queue` or `failed-review`.

## Not tested
No live Wiz sign-in, Jira account, remote push or real provider run was used. The browser path was exercised with the real bundled Pi and a local fake model.
