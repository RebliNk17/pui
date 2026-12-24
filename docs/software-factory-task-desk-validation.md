# Native task desk: visual and interaction exhibit

This is the original native exhibit. See [approved desk fidelity](software-factory-approved-desk.md) for the later layout correction and long-request/conversation fixture.

**Result:** the native desk presents one selected intent, its matching run (if any), and its recorded evidence. Desktop, narrow list/detail, and Factory chat were reviewed from real Pui windows. These captures show **sample data**, not a recovered worker, a passed host check, a provider reply, or a release. This is desk evidence, not sign-off on every row in the [native acceptance ledger](software-factory-native-parity.md).

## Compare the two interrupted-task views

| Approved HTML reference | Native Pui (dark) |
| --- | --- |
| ![Approved reference: interrupt banner, steps, policy and assurance](images/factory-task-workspace/reference-interrupted-dark.png) | ![Native desk: selected sample task, interrupted Evaluate, saved checkpoint action, steps and assurance](images/factory-task-workspace/native-interrupted-dark.png) |

Both have a searchable, grouped task rail with New task, a task breadcrumb, title, objective and policy, an actionable interruption, a steps ledger, a recovery/assurance sidebar and collapsible evidence, brief and history. The native fixture is a keyboard-navigation review on the real seven-stage Feature Delivery blueprint: **Evaluate is 5/7**, and there are **zero passing assurance dimensions**. We did not populate a fake passing scorecard to look like the HTML. The disabled resume and fresh-run controls are intentional in the sample. The native global toolbar, Task tools and Back to chat remain available.

![Native light Factory chat: grounded local status response with selected task still visible](images/factory-task-workspace/native-factory-chat-light.png)

The sample Factory conversation uses the actual local “What’s blocked?” route against the sample store; open-task links identify the gate and interrupted review. It does not contact a worker. Wide mode keeps the task next to the conversation.

| Narrow list | Narrow detail |
| --- | --- |
| ![Native narrow list, showing selected task and phase counts](images/factory-task-workspace/native-narrow-list-light.png) | ![Native narrow detail with Back to task list and disconnected sample review](images/factory-task-workspace/native-narrow-detail-light.png) |

### Capture provenance

- HTML: `docs/mockups/software-factory-task-desk.html`, blob `fb8bb7fa9bfd6a66e79c723d278239c4c968260b`. Opened directly via an isolated Playwright page in offline local Chrome, clicked **Back to tasks**, captured a 1480 × 950 viewport. This is a reference screenshot, not a native window.
- Native: `cargo build --offline --locked --bin pui`. Used the built executable with `--demo-factory=interrupted --dark`, `=chat --light`, `=narrow-list --light`, and `=narrow --light`; each invocation also supplied `--cwd <temporary Git repository> --screenshot <temporary PNG>`. Fresh `HOME`, `CFFIXED_USER_HOME` and `PI_CODING_AGENT_DIR` for each capture; no global session sidebar, production store, external accounts or production task. Narrow capture uses a **510 × 840 logical** window. Use a fresh home for each size: eframe otherwise restores the prior window geometry.
- Files above are the plain window/page images, resized with `sips`, with ancillary PNG metadata removed. No compositing or painted-in results. The fixture is confined to `src/app/factory/demo_desk.rs` under `self.demo`, without worker, host, network or filesystem operations in the fixture itself.

## Native behavior checked

| Control / state | Evidence |
| --- | --- |
| Draft row with no run; selected detail, narrow Back, no unrelated evidence | `native_task_selection_renders_only_the_matching_intent_and_preserves_narrow_list` clicks real painted controls at 1220 dark and 390 light. `rows_keep_drafts_and_reject_cross_task_run_links` rejects a run pointer belonging to another intent. |
| `/`, Escape, Tab, filter typeahead and keyboard commit/cancel; no stale detail after no-match | Same interaction test uses actual egui key/text events: search, clear while retaining field focus, open filter, End + Escape without changing it, then ArrowDown + “dra” + Enter. Filter and selection are checked, not just labels. |
| Distinct state icons, current step, selection and reduced motion | `ui/desk/rail.rs` renders nine labeled states (including two native states, Draft and Failed), a running-only spinner and a static running symbol when the egui style disables animation or macOS Reduce Motion is on. Icons use a distinct pause circle and warning triangle for Interrupted and Review needed. Rows have a focus outline, status tooltip and accessible name including location. Reduced-animation mode was used in interaction tests; no manual VoiceOver or system-preference toggle was exercised. |
| Recovery hold, safe cancel, inspect ledger | `unresolved_worker_requires_confirm_and_prior_receipts_stay_historical` clicks **Review worker exit…**, cancels the shared confirmation with Escape, checks the reservation is unchanged and that **Run again** is absent. **View evidence** opens and scrolls to the current task’s disclosure; archived attempts are separate. The test does not grant exit/resume permission. Ordinary **Run again** is a fresh admission, not resume. |
| Evidence and navigation | `ui/desk/record.rs`: recorded run, branch, candidate, checkpoint/receipt, current-session host state, five dimension statuses and explanations, check outputs, findings, evaluator/security summaries. Current score never reads an archived pack. Earlier runs keep separately labeled records, and the existing conversation routes for prior attempts, genuine children and live worker inspection are preserved. |
| No worker conversation needed to propose a follow-up | `reviewed_follow_up_opens_from_original_without_queuing_or_overwriting_a_draft` clicks **Original request → Create a follow-up task**. The test checks source kind, open-draft protection, copied verified originals, holdouts, source/repository identity, no queued work on click, failure on changed source repo, then an explicitly submitted new task with inert backlink. It uses a temporary store/repo and stubbed client. The new draft can include frozen checks for review; it does not inherit PR consent, an Operate command or launch permission. Chat and desk use the same draft hydration helper. |
| Draft and inspector regressions | `new_intent_keeps_an_open_draft`, `chat_header_and_narrow_keyboard_back_preserve_the_task_and_factories_draft`, and `proposals_keep_repository_verified_originals_rules_and_review_before_fresh_admission` passed. The stored source kind for newly submitted chat intake is preserved without retaining the private session path or raw chat digest. |

The focused desk filter passed **4/4**, and the three named adjacent regression tests passed. Full-suite, recovery/authority and integration results are tracked separately. An earlier selection test exposed `/` being ignored when a row had focus, and the evidence test exposed animated scrolling despite the static test style; both were corrected before recording these results.

## Differences and limits

- Native task titles and phase counts reflect the store rather than HTML sample IDs/counts. To keep long titles legible, native rows put step/total **under** the task title rather than at the far right; the wider native toolbar and row padding are not pixel-identical. At narrow widths policy, links, evidence and history continue vertically below the steps. The step ledger uses native disclosures; it does not synthesize an output button for an unrecorded worker.
- The demo deliberately omits live attachments, a real worker transcript, host evidence and release authority. The status fixture does not exercise the guard for an actual interrupted worker or validate the production liveness of an OS process. An older task without a stored chat-source marker cannot retroactively be identified as originating from chat.
- Rendering and behavior were checked on macOS and with egui. A manual screen-reader pass, cross-platform pixel comparison and live Jira/provider/host/release workflows were not performed. Full restart/launch safety, dependencies and release consent belong to their separate validation records.
