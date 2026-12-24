# Software Factory: approved desk fidelity

The approved task desk is the unchanged [`software-factory-task-desk.html`](mockups/software-factory-task-desk.html), blob `fb8bb7fa9bfd6a66e79c723d278239c4c968260b`. This pass uses that prototype, not the follow-up concept gallery. The previous native exhibit used a short sample objective and missed the long-request + chat case.

| Approved screen | Native behavior |
| --- | --- |
| Compact factory masthead, purple primary chat action, right-aligned settings | Full-width masthead beneath Pui’s app toolbar. Legacy board, intake and exit actions live in the quiet overflow. |
| Full-height 340-point task rail, grouped counts, trailing step metadata, purple selected edge | Independently scrolling, keyboard-resizable rail with search, state filter and fixed footer; long row titles wrap. |
| Short objective, step/policy metadata, tinted status callout, ledger + recovery/assurance | Two-line overview; the exact original request remains selectable in its disclosure. Compact indexed ledger with status/output columns, current-row tint and expandable real attempt records. Checks, original request, and history use matching full-width disclosure rows. |
| Conversation beside the desk on wide screens, over it at medium width, full-width at narrow width | The **Orchestrator** is the only message composer; it handles addressed worker questions and drafts follow-up work. Worker views are read-only, with styled Markdown and the regular transcript’s collapsed activity disclosure using only retained names and outcomes. Command-Enter sends a nonempty orchestrator draft; plain Enter adds a newline. Keyboard close restores the task and keeps the orchestrator draft. |

The task heading omits pasted URLs and offers **Read full request** when the preview differs from the original. Secure/Evaluate review distinguishes a failed verdict, missing verdict, multiple verdicts and invalid format without accepting any additional results or retrying work. Review note and rationale fields are collapsed until requested.

The browser fixture simulates workers, checkpoint/release controls and replies. Native Pui uses recorded state and preserves the existing admission, evidence and consent checks. Worker prompt shortcuts prepare editable text without sending a model request. Native Pui also retains its app toolbar, light theme and platform font rendering; this is not a claim of byte-identical browser pixels or a redo of Handbook settings.

## Reproduce the important case

Build with `cargo build --offline --locked --bin pui`. Launch the resulting executable with `--demo-factory=long-request --dark` to see a synthetic long request and conversation, or `--demo-factory=interrupted --dark`, `--demo-factory=chat --dark`, and `--demo-factory=narrow --light` for the other comparison states. For screenshots, use a fresh temporary `HOME`, `CFFIXED_USER_HOME`, and `PI_CODING_AGENT_DIR`, a temporary `--cwd`, and `--screenshot <path>`. The sample uses an `example.invalid` URL and never contacts a provider or creates a worker.

`approved_desk_keeps_long_request_behind_a_disclosure_and_preserves_geometry_in_chat` exercises the real pointer-driven native desk at the overlay breakpoint: run steps remain above the fold, opening chat leaves the title in place, the prompt shortcut prepares editable text with the cursor at the end, Command-Enter sends and clears the draft, Escape returns to the same selection, and the full exact text remains available under Original request. Existing tests cover right-sized/narrow task selection, filter keyboard behavior, confirmations and worker routing. `expanded_steps_keep_independent_saved_output_disclosures` opens two run steps at once with widget ID diagnostics enabled, then opens and closes their **Saved stage output** disclosures independently. The reference browser checks are `scripts/check-factory-task-desk.cjs` and `scripts/check-factory-settings.cjs`.
