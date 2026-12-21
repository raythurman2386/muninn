---
id: muninn-ui
paths:
  - "crates/muninn-ui/**"
---
Shared UI serves desktop, Android and web. Preserve desktop pointer chrome, the
48 dp touch-target floor, safe-area/IME layout, and fixed reading widths and
shell geometry. Behavior changes need headless runtime tests in
crates/muninn-ui/tests. Do not treat device-only checks as verified without
evidence.
