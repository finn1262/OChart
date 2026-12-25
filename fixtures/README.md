# Fixtures

Deterministic test fixtures live here. Adapter tests use synthetic provider-shaped payloads and local mock servers; real venue responses and market data are never committed (ADR 0004). Generated files belong under `fixtures/generated/`, which is gitignored. The M0 fixture generator (10k/100k/1M synthetic OHLCV sets with fixed seeds) is tracked in issue #6; the placeholder adapter generates its data in code and needs no fixture file.
