# Session details cost recovery

Pi still records request tokens and returns `get_session_stats`. In recent LiteLLM sessions, the stored USD totals were zero despite nonzero usage. Pui's custom endpoint editor saved zero for every token price, including models with published rates. LiteLLM's model-group metadata supplies USD per token; Pi's model configuration expects USD per million tokens.

- Discovery imports published prices for matching model IDs only. Authenticated model-group metadata is preferred, with the existing public-hub fallback. Missing or invalid rates do not overwrite a saved rate when rediscovering the same endpoint, and existing model overrides remain in force.
- With the updated app, edit the existing endpoint in **Settings → Providers**, choose **Discover Models**, then **Save Endpoint**. The existing provider reload refreshes the rates used for new requests. Missing cache rates are not guessed; the resulting Pi total is not a billing statement.
- Old zero-dollar usage records are not repriced. Session details shows **Unavailable** for recorded usage with a zero total, and **< $ 0.01** for positive sub-cent totals.

Validation: all eight mocked discovery tests passed (`node --test tests/discover-models.test.mjs`). The gateway's public metadata was checked without credentials: it published nonzero input and output rates for the affected model aliases. The installed Pi runtime also computed and aggregated a nonzero session total from fixture usage and those price units. No billed request, live configuration change, or in-place session history edit was made.
