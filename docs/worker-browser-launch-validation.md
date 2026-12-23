# Read-only browser tools at Pi startup

The extension registered read-only browser tools, but Pi's native `--tools` launch allowlist filtered them out. The read-only worker launcher now lists `pui_browser_navigate` and `pui_browser_read`. Click/type, screenshot and console remain unavailable. The page approval and exact-URL check are unchanged.

The Rust launcher regression asserts the exact browser subset and verifies that the `--no-mcp` and `--no-extensions` restrictions remain. A real bundled Pi subprocess in RPC mode, with the same allowlist and Pui's adapter, reported both browser tools active and no other browser tools. That probe used a temporary profile and made no model request or live site visit. Strict Clippy and `PUI_TEST_THREADS=2 PUI_SERIAL_LANES=1 scripts/test-rust.sh` passed (2,714 tests passed, 2 ignored).
