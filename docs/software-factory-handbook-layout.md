# Native Factory Handbook layout

Reference: [`software-factory-task-desk.html`](mockups/software-factory-task-desk.html), approved HTML blob `fb8bb7fa9bfd6a66e79c723d278239c4c968260b`. The reference is unchanged.

The native Handbook sits in a trailing **Factory settings** pane, beside the current Factory view; narrow windows give settings the remaining workspace. The existing application breadcrumb is the only breadcrumb. A gear, conversation icon, and overflow share the titlebar with the existing Views and notifications icons. The scope badge and separate Factory masthead were removed. Closing the pane restores the underlying Factory page, selection, and draft. Actions in the background are unavailable while the pane is open.

Run rules retains the reference's two cards: review policy and capacity use dropdowns; recovery uses right-aligned switches and a retry-limit dropdown. The narrow layout stacks the fields, and safeguards are collapsed initially. The pane uses Pui's existing icon controls, settings cards and separators, choice styling, and native dropdown/disclosure widgets. Factory's recovery switches use the same settings-row implementation as application settings, with a compact spacing preset. Pui retains its light theme and real saved values rather than adopting the prototype's simulated settings.

The view still uses the same Factory policy fields, setting preview/apply path and confirmation checks. `factory_settings_pane_keeps_one_breadcrumb_and_restores_the_underlying_page` checks the real titlebar and pane at both widths and verifies that a draft survives dismissal. `run_rules_dropdowns_align_and_keep_review_confirmation` exercises the controls and cancellation without a policy mutation. The prototype's `scripts/check-factory-settings.cjs` suite checks the unchanged reference.

To reproduce a native capture, build `pui` and run it against a temporary home and workspace with `--demo-factory=governance --dark --screenshot <file>`. Use a fresh home and `--light` for the light version. This opens a sample only and does not change user settings.
