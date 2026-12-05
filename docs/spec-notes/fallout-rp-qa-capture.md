# FALLOUT RP QA capture

[observed] On 2026-12-05, the Windows MCP rectangle capture returned the foreground browser while the target NVForever client was behind it. This can make scenario evidence show an unrelated window.

[documented] The engine's renderer screenshot path already captures the rendered primary window. See `engine/nvforever/src/dialogue_capture.rs` and `benchmark/runtime.rs`. Use it on the opt-in RP development channel and acknowledge the request after the image is saved.
