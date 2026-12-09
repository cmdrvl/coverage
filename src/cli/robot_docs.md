# coverage robot-docs guide

coverage reports how much of a claimed population a set of observed records represents, and whether that is enough for the claim being made. It is deterministic: same bytes and flags in, same bytes out. It makes no network or model calls.

A passing `verify` report says the observed numbers are authentic. It does not say there are enough of them. coverage answers that, and emits bands for `assess` to route on.

coverage's agent discovery surface is read-only. The discovery commands never read data files, write witness ledgers or touch the network.

Commands:
- coverage <observed> --spec <spec> [--universe NAME=PATH]... [--declared-total N] --json
- coverage capabilities --json
- coverage robot-docs guide
- coverage doctor [--json]
- coverage doctor capabilities --json
- coverage doctor triage --json
- coverage doctor robot-docs
- coverage doctor --fix
- coverage witness <query|last|count> [--json]
- coverage --describe | --schema | --input-schema | --version

Aliases (same cmdrvl.doctor.v1 output):
- coverage --robot-triage  ->  coverage doctor triage --json
- coverage doctor --robot-triage  ->  coverage doctor triage --json
- coverage doctor health [--json]  ->  coverage doctor [--json]

Exit codes:
- 0: ADEQUATE (doctor: healthy)
- 1: PARTIAL or INADEQUATE, a real finding and not an error (doctor: unhealthy)
- 2: refusal or command-line usage error. No verdict was produced. Never treat it as a pass.

set -e safety:
- Guard the call: `coverage obs.csv --spec s.yaml --json > report.json || [ $? -eq 1 ]`.

Inputs:
- <observed>: one row per entity. CSV, TSV, JSONL, Parquet, or XLSX as FILE.xlsx#Sheet. A repeated key refuses (E_DUPLICATE_KEY): twelve monthly rows for one loan are not n = 12.
- --spec: coverage.spec.v0 YAML naming the columns and thresholds. `coverage --input-schema` prints its schema. Column flags (--key, --value, --weight, --origin-col, --canon-status-col, --stratify-by) override the spec.
- Keys are compared byte for byte. Run canon first.
- CSV delimiters are detected per file; a one-column file is read as one column. `--delimiter` (comma, tab, semicolon, pipe, caret, 0xNN or one character) forces it for every bound file.

Denominators (bind every one you have):
- Roster: `--universe NAME=PATH`, repeatable. Gives matched / claimed entities, named missing and extra keys, and, with several rosters, how far they agree with each other.
- Mass: `--declared-total 450000000` or `--declared FILE`. Gives observed weight over the declared total, the unexplained gap, and OVER_COVERAGE when the observed weights exceed it (a sign of double counting).
- Neither: `universe_band` is UNKNOWN_UNIVERSE and the outcome is INADEQUATE unless the spec sets `allow_unknown_universe: true`. coverage never assumes 100%.

Consuming Pack inputs

- Bind a verified member as `PACK_DIR#MEMBER` for the observed dataset, a roster, or the declared total. Append `#Sheet` to a workbook member to select its sheet.
- For different roster headers, repeat `--universe-key NAME=COL[,COL...]`. A bare column list sets the fallback and defaults to the observed key.
- Pair `--stratify-by COL` with repeatable `--stratum VALUE` to use only exact matches in each verified roster. The report records the selected strata alongside the original member hashes and Pack IDs.
- Select a declared total with `--declared-field FIELD`. Use a JSON key, JSON Pointer, or table column. Use `--declared-row COL=VALUE` to select a unique table row.
- Reports and witness entries identify the Pack and member. Use `pack verify` for whole-Pack and signature verification.

Reading the report (coverage.report.v0, one JSON object on one line):
- `outcome`: ADEQUATE, PARTIAL, INADEQUATE or REFUSAL.
- `policy_signals`: six bands. These are what assess matches on.
  - universe_band: COMPLETE | PARTIAL_KNOWN_MISSING | INSUFFICIENT | OVER_COVERAGE | UNKNOWN_UNIVERSE
  - universe_agreement_band: AGREED | CONFLICTED | SINGLE_UNIVERSE | NOT_APPLICABLE
  - field_completeness_band: COMPLETE | PARTIAL | SPARSE | NOT_APPLICABLE
  - sample_adequacy_band: ADEQUATE | THIN_SAMPLE | CONCENTRATED | INSUFFICIENT | NOT_APPLICABLE
  - stratum_balance_band: BALANCED | SKEWED | STRATUM_MISSING | NOT_EVALUATED
  - identity_resolution_band: CLEAN | UNRESOLVED_PRESENT | NOT_EVALUATED
- `metrics.universe`: the headline figures. With several rosters these are the figures of `governing_universe`, the roster with the lowest confirmed coverage; `metrics.rosters` has every roster.
- `metrics.sample_adequacy`: `n` (entities carrying the value), `n_eff` (Kish effective sample size from the weights), `n_indep` (independent origins: entities sharing an origin id count once, and entities with no origin count as one group).
- `entity_coverage_interval`: [confirmed, upper bound]. They differ when canon left records unresolved: the upper bound assumes each unresolved record is one of the missing entities.
- `missing_sample`: up to --sample-missing keys the governing roster claims and the observed records lack. The counts are always complete.
- Masses are exact decimal strings. Ratios are numbers rounded half-up to 6 places; bands are decided on the exact values, not the rounded ones.
- A value column that is empty on every row is a finding, not a refusal: field completeness 0 (SPARSE), `n` 0, sample band INSUFFICIENT.
- `require_ancestry: true` makes the sample band INSUFFICIENT when any value-bearing row has no origin id (`origin_missing_entities` > 0).
- A band is NOT_APPLICABLE or NOT_EVALUATED when the spec has no thresholds section for it or the run has nothing to evaluate it on. That is not a pass: gate on the band you need.

Refusals (`outcome: REFUSAL`, exit 2, `refusal.code`):
- E_IO, E_UNREADABLE_TABLE, E_EMPTY_INPUT: a file could not be read as a table with rows.
- E_BAD_SPEC: the spec is malformed, or lacks what the bound inputs need (`refusal.detail.problem` says what).
- E_MISSING_COLUMN, E_DUPLICATE_KEY, E_BAD_CELL, E_NEGATIVE_WEIGHT, E_ZERO_TOTAL_WEIGHT, E_NON_FINITE_VALUE: the data cannot be counted honestly as given. coverage does not impute or skip rows.
- E_AMBIGUOUS_DENOMINATOR, E_BAD_DENOMINATOR: the declared total.
- E_INPUT_DRIFT: a Pack manifest or member fails its hash check, or a lock pin disagrees with the bytes.
- E_INPUT_NOT_LOCKED: a Pack member is not listed in its manifest, or a loose file has no matching pin in the supplied locks.
`refusal.detail.hint` says what to do next.

Composition:
- canon -> coverage: canonical ids in the key column, canon's status in --canon-status-col.
- lock -> coverage: `--lock evidence.lock.json` requires pins for loose files and checks explicitly pinned Pack members.
- coverage -> assess: `assess verify.report.json coverage.report.json --policy p.yaml`. Match on `coverage: { signals: { sample_adequacy_band: INSUFFICIENT } }`.
- Evaluation runs append one record to the witness ledger unless --no-witness.

Use `--decoding claims.jsonl --decoding-claim-col COL` to join observed rows to Decoding `claim.v0` ancestry by exact claim ID. Missing or unknown ancestry contributes zero independent corroboration. Use either this join or `--origin-col`.
