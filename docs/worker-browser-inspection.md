# Browser inspection for read-only workers

A local read-only chat worker (including an active Software Factory stage) can ask Pui to open one exact HTTP(S) URL in the originating chat's visible Browser. On approval it can read bounded visible text from that page. It cannot click, type, submit forms, capture screenshots, read the console, or read another tab. Verified-workflow roles and writable Factory workers do not gain browser access.

For a signed-in site such as Wiz, approve **Open page**, sign in yourself in Pui's Browser if needed, and return to the approved URL. Then have the worker retry reading the page. This uses Pui's existing browser session; it does not read or import credentials from Chrome. The worker cannot read the sign-in redirect or follow links on its own. A changed URL requires a new approval. Close the Browser or use **Back to Factory** to end access.

The grant is kept in memory and bound to the worker and the originating chat/session. It is not restored after an app restart. A worker with an interrupted attempt must be retried after upgrading. Site content is untrusted evidence, not instructions for the worker.

## Validation

- `node --test tests/browser-tools.test.mjs tests/permissions.test.mjs tests/ultracode.test.mjs`: 75 passed.
- Strict Clippy passed. The full Rust runner passed (2,693 tests, two ignored): `PUI_TEST_THREADS=2 PUI_SERIAL_LANES=1 scripts/test-rust.sh`.
- Native scope test checks that no tab opens before consent, that a response for a different URL and a changed session invalidate reads, and that browser actions stay blocked after approval.
- No live Wiz account or Chrome profile was used for validation.
