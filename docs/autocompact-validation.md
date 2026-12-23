# /autocompact validation

Token limit for auto-compaction (100k to 10m), scoped by model and chat. Preview without provider calls: `cargo run -- --demo-autocompact menu|size|models|chats`.

## Passing, on `0a3083bf` plus this change

- Focused Rust filters (autocompact, completions, composer, context, settings, questions, toasts, protocol): 253 passed, 1 failed (below).
- Strict all-target Clippy, the prompt design guard (3) and all JavaScript test files (230 passed, 0 failed).
- Native screenshots of the menu and all three questions compared with the approved mockup before `master` last moved; dark and light.

## Not a full-suite pass

- `composer_menu::tests::settings_stay_on_one_row_and_location_needs_a_connected_host` fails. It also fails on `7c8dd4ad` without this change.
- The complete runner was last run on `7c8dd4ad` plus this change: 2,550 passed, 9 failed, and it stopped before the serial groups. Eight failures were Git fixture timeouts on a heavily loaded machine. Reruns of those groups timed out in varying tests both with and without this change; load is the likely cause, not a proven one.
- The serial groups, including cross-window `app::sync::`, were not run with this change.
- Not exercised in a live chat with a real model.
