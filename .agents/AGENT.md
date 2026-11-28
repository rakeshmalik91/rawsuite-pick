# RawSuite: Pick — Agent Instructions

## Build & Verification Policy

Always run workspace tests, target checks, and a release build **before**:
- Every commit
- Completing any large change or feature
- Completing any set of bugfixes

```powershell
cargo test --workspace
cargo check --workspace --all-targets
cargo build --release --workspace
```

Do not commit or consider a code change complete if any test, check, or release build fails.
