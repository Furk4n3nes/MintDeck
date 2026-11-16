# MintDeck – Phase 6.1 Audit Remediation Report

**Scope:** Strictly resolving the three Phase 6.1 audit findings in `src-tauri/src/database/repositories/monitoring_history_repository.rs`.
**Out of Scope (Untouched):** Migration `v3` schema, Phase 5, Phase 6.2 (`MonitoringHistoryService`, `SampleQuality`, `monitoring_enabled`), REST/IPC/WS endpoints, frontend, and Phase 0 reports.

---

## 1. Remediated Findings

### Finding 1 (`MEDIUM`): `query_split_history` Data Gap on Delayed Roll-up
- **Previous State:** `query_split_history` queried `recorded_at < cutoff_24h_ms` exclusively from `bucket_secs = 60`, which could hide `10`-second records older than 24 hours that had not yet been rolled up.
- **Implemented Solution:** Added `query_unrolled_10s_range` with a parameterized `NOT EXISTS` subquery against `idx_monitoring_unique_bucket` checking `(metric_key, source, bucket_secs = 60, (recorded_at / 60000) * 60000)` independently per `(metric_key, source)` series. Rolled-up minutes return only `60s` summaries (zero duplicates); unrolled minutes return `10s` records (zero gaps). Aligned `cutoff_24h_ms` to 60s boundaries (`div_euclid(60_000) * 60_000`).

### Finding 2 (`LOW`): `run_retention_cleanup` `batch_limit == 0` Infinite Loop Risk
- **Previous State:** Passing `batch_limit = 0` caused `0 < 0` (`false`) to loop indefinitely.
- **Implemented Solution:** Added an early return in `run_retention_cleanup` returning `RetentionReport { rows_deleted: 0, batches_executed: 0, cancelled: false }` when `batch_limit == 0`.

### Finding 3 (`LOW`): Missing Roll-up Rollback & 5,000-Row Batch Tests
- **Previous State:** Transaction rollback on roll-up error and the `RETENTION_BATCH_SIZE = 5000` boundary lacked dedicated unit tests.
- **Implemented Solution:** Added three real-SQLite tests:
  - `split_query_handles_delayed_rollup_per_source_and_empty_ranges`
  - `rollup_failure_rolls_back_and_preserves_10s_source_rows` (using a temporary SQLite `BEFORE INSERT ... RAISE(ABORT, ...)` trigger)
  - `retention_zero_batch_limit_and_5000_row_multi_batch_boundary` (5,250 expired + 50 fresh rows with cancellation and multi-batch completion)

---

## 2. Verification Results

- All tests execute against real temporary-file SQLite databases (`WAL`, `foreign_keys = ON`, `synchronous = FULL`, `busy_timeout = 5000`).
- **Previous test count:** 57 (48 unit + 9 integration)
- **New remediation tests added:** +3 unit tests (`monitoring_history_repository::tests`)
- **Total after remediation:** **60/60 passed** (51 unit + 9 integration)

| Command | Result |
|---|---|
| `cargo fmt --all -- --check` | **PASS** |
| `cargo clippy --all-targets --all-features -- -D warnings` | **PASS** |
| `cargo test --locked --offline` | **PASS** (60/60) |
| `cargo build --locked --offline` | **PASS** |
| `git diff --check` | **PASS** |

### Phase 0 SHA-256 Hash Verification
- `docs/PHASE_0_AUDIT_REPORT.md`: `4ff6db5e09ccd0e4b2fc3c17f656358ed6c94f6bd32709f0fe71851153537629` (unchanged)
- `docs/PHASE_0_DOCUMENTATION_CHANGE_REPORT.md`: `a5d3e010510e0c79f5f34b6f1fb61c3b9f00a4538cbca06bd954ba5e3f6c5cf9` (unchanged)

---

## 3. Remaining Risks & Next Step

- **Remaining Risk:** None blocking Phase 6.2. Live 10s buffering, periodic roll-up/retention scheduling, `SampleQuality`, and `monitoring_enabled` remain scoped for Phase 6.2+.
- **Commit:** `fix: faz 6.1 izleme geçmişi denetim bulgularını gider` (created after verification).
