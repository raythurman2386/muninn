---
id: muninn-sync
paths:
  - "crates/muninn-sync/**"
---
Credentials and tokens must never appear in logs, errors or settings. Sync
failures must fail closed without deleting local or remote notes.
