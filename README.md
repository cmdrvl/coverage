# coverage

> *Every number is real. Are there enough of them?*

<div align="center">

[![CI](https://github.com/cmdrvl/coverage/actions/workflows/ci.yml/badge.svg)](https://github.com/cmdrvl/coverage/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-yellow.svg)](https://opensource.org/licenses/MIT)

**How much of the claimed population do these records represent, and is that enough for the claim?**

</div>

> **Try `coverage` offline in your browser:** Walk through the interactive 4-step CMBS pari passu, over-coverage, and Kish `n_eff` demo plus a copy-ready Claude Artifact prompt at **[cmdrvl.com/tools/coverage/](https://cmdrvl.com/tools/coverage/)** (zero uploads, works offline) · Browse all 17 interactive CLI demos at **[cmdrvl.com/tools/](https://cmdrvl.com/tools/)**.

---

An answer can be grounded in authentic filings, pass every row rule, add up exactly, and still not support what it says:

- Three trusts hold $310M of pari passu notes. The annex declares a $450M whole loan. The sum is right and it is not the whole loan.
- A "market average DSCR" computed from 3 loans out of 300. Or from 40 loans where one is 84% of the weight. Or from 15 vendor rows that all trace back to 2 filings.
- "47 funds" with no record of which roster said 47, whether a second roster agrees, or that 2 names never resolved.

`verify` and `decoding` check that the observed rows are right. Nothing checked that there were enough of them, or that they were the right population. **coverage measures that, deterministically, and emits bands that [`assess`](https://github.com/cmdrvl/assess) routes on.**

### What it does

- **Counts against a denominator you bind**: a roster of entities, a declared total, or both. With neither, the universe is `UNKNOWN_UNIVERSE`. It never assumes 100%.
- **Names what is missing**: matched, missing and extra entities per roster, with the missing keys listed.
- **Catches double counting**: observed mass above the declared total is `OVER_COVERAGE`.
- **Measures the sample, not just its size**: `n`, effective sample size from the weights (`n_eff`), and independent origins (`n_indep`).
- **Carries canon's uncertainty forward**: unresolved records turn coverage into an interval, `[confirmed, upper bound]`.
- **Exact arithmetic**: masses are decimals, not floats. Row order never changes a result.
- **Refuses instead of guessing**: a repeated key, a negative weight or an unreadable file gets a typed refusal, never a number.

---

## Quick Example

```bash
$ coverage observed_notes.csv --spec pari_passu_whole_loan.coverage.yaml --declared-total 450000000
```

```text
COVERAGE

PARTIAL

Spec: cmbs.pari_passu.whole_loan.v1 (exact_sum)
Observed: observed_notes.csv (3 rows)

Universe: PARTIAL_KNOWN_MISSING
  mass: 310000000 of 450000000 declared (68.89%)
  unexplained gap: 140000000
Universe agreement: NOT_APPLICABLE
Field completeness: NOT_APPLICABLE
Sample adequacy: NOT_APPLICABLE
  n=3, n_eff=2.88, top-1 share=40.32%
Stratum balance: NOT_EVALUATED
Identity resolution: NOT_EVALUATED
```

The three notes are real and sum to $310M. The report says that is 68.89% of the declared loan and $140M is unaccounted for. A policy can let that through as a known partial; it cannot mistake it for the whole loan.

Both files are in [`tests/fixtures`](./tests/fixtures).

## The Outcomes

Every run ends in exactly one outcome.

| Outcome | Exit | Meaning |
| :--- | :--- | :--- |
| `ADEQUATE` | `0` | No evaluated band is below standard. |
| `PARTIAL` | `1` | Usable with a stated gap: known-missing population, a thin sample, skewed strata or unresolved identities. |
| `INADEQUATE` | `1` | Insufficient or over-covered universe, unknown universe (unless the spec allows it), conflicting rosters, sparse field, insufficient or concentrated sample, or a stratum with no coverage. |
| `REFUSAL` | `2` | No verdict. The output names a typed `E_` code and what to do next. |

Exit `1` is a finding, not an error. In a `set -e` script guard the call: `coverage obs.csv --spec s.yaml --json > report.json || [ $? -eq 1 ]`. Refusals still exit `2`.

The outcome is a summary. Policies should match on the bands.

## The Bands

`policy_signals` in the report carries six bands:

| Band | Values |
| :--- | :--- |
| `universe_band` | `COMPLETE`, `PARTIAL_KNOWN_MISSING`, `INSUFFICIENT`, `OVER_COVERAGE`, `UNKNOWN_UNIVERSE` |
| `universe_agreement_band` | `AGREED`, `CONFLICTED`, `SINGLE_UNIVERSE`, `NOT_APPLICABLE` |
| `field_completeness_band` | `COMPLETE`, `PARTIAL`, `SPARSE`, `NOT_APPLICABLE` |
| `sample_adequacy_band` | `ADEQUATE`, `THIN_SAMPLE`, `CONCENTRATED`, `INSUFFICIENT`, `NOT_APPLICABLE` |
| `stratum_balance_band` | `BALANCED`, `SKEWED`, `STRATUM_MISSING`, `NOT_EVALUATED` |
| `identity_resolution_band` | `CLEAN`, `UNRESOLVED_PRESENT`, `NOT_EVALUATED` |

`NOT_APPLICABLE` and `NOT_EVALUATED` mean the spec has no thresholds for that band, or the run had nothing to evaluate it on. They are not passes. Gate on the band you need.

An `assess` policy routes on them directly:

```yaml
rules:
  - name: insufficient_sample_blocks_market_claim
    when:
      coverage:
        signals:
          sample_adequacy_band: INSUFFICIENT
    then:
      decision_band: BLOCK
      risk_code: INSUFFICIENT_STATISTICAL_BASIS
```

A complete policy is in [`tests/fixtures/market_claim.assess.yaml`](./tests/fixtures/market_claim.assess.yaml).

## How It Works

**Inputs.** One observed file with one row per entity, and a spec naming the columns and thresholds. CSV, TSV, JSONL, Parquet or XLSX (`FILE.xlsx#Sheet`).

**Denominators.** Bind every one you have.

| Flag | Gives |
| :--- | :--- |
| `--universe NAME=PATH` (repeatable) | Matched / claimed entities, named missing and extra keys. With several rosters, each is reported, pairwise agreement (Jaccard) is measured, and the roster with the lowest confirmed coverage governs the headline. |
| `--declared-total N` or `--declared FILE` | Observed weight over the declared total, the unexplained gap, over-coverage. |
| neither | `UNKNOWN_UNIVERSE`. |

**Sample shape.** `n` is the number of entities carrying the value. `n_eff` is the Kish effective sample size, `(Σw)² / Σw²`: forty loans where one is 84% of the balance have an `n_eff` of 1.4. `n_indep` counts independent origins: rows that share any origin id are one observation, and rows with no origin at all are counted together as one.

**Unresolved identities.** With `--canon-status-col`, only `resolved` records are matched to a roster. The interval's upper bound assumes every `unresolved` or `ambiguous` record is one of the missing entities.

**Strata.** With `--stratify-by` and a roster that carries the same column, each stratum's coverage is reported. A stratum the roster has and the observed records lack is `STRATUM_MISSING`, however high overall coverage is.

Add repeatable `--stratum <VALUE>` flags to scope the denominator to exact
values in each bound roster. The input hash and Pack ID still identify the
original file. With a stratum column in the observed table, any row outside
scope returns `E_BAD_CELL`. Without that column, observed keys outside the
scoped roster are reported as extra entities. Every bound roster must
contain at least one matching row. A roster with no matches returns `E_EMPTY_INPUT`.

## The Spec File

```yaml
schema_version: 1
spec_id: cmbs.market_weighted_avg.v1
claim_type: weighted_average   # exact_sum | weighted_average | market_estimate | inventory_list

columns:
  key: [canon_loan_id]
  value: dscr
  weight: current_balance
  canon_status: canon_resolution_status
  origin: origin_filing_ids
  stratify_by: property_type

thresholds:
  universe:
    complete_min: 0.98          # >= 0.98 -> COMPLETE
    partial_min: 0.70           # [0.70, 0.98) -> PARTIAL_KNOWN_MISSING; below -> INSUFFICIENT
    over_coverage_max: 1.005    # above -> OVER_COVERAGE
    universe_agreement_min: 0.95
    allow_unknown_universe: false
  field_completeness:
    complete_min: 0.95
    partial_min: 0.75
  sample_adequacy:
    min_n_adequate: 30
    min_n_thin: 10
    min_n_eff_adequate: 15.0
    min_n_eff_thin: 5.0
    min_n_indep_adequate: 10
    min_n_indep_thin: 3
    max_top_1_share: 0.25
  stratum_balance:
    min_stratum_coverage: 0.50
```

Every `thresholds` section is optional; a band with no section is not evaluated. Unknown fields are refused, so a typo cannot silently turn a check off. `coverage --input-schema` prints the JSON Schema.

## Installation

```bash
brew install cmdrvl/tap/coverage
```

Or use [`scripts/install.sh`](./scripts/install.sh), or build from source:

```bash
git clone https://github.com/cmdrvl/coverage && cd coverage
cargo build --release
./target/release/coverage --version
```

## CLI Reference

```text
coverage <OBSERVED> --spec <SPEC> [OPTIONS]
```

| Flag | Meaning |
| :--- | :--- |
| `--spec <PATH>` | The `coverage.spec.v0` YAML. Required. |
| `--key <COL[,COL...]>` | Entity key column(s). Overrides the spec. |
| `--value <COL>` | The column the claim is about. |
| `--weight <COL>` | Weight or balance column, for mass coverage and `n_eff`. |
| `--universe <NAME=PATH>` | A roster. Repeatable. |
| `--universe-key <[NAME=]COL[,COL...]>` | One fallback key list or a key list for a named roster. Repeat for several rosters. Default: the observed key names. |
| `--declared-total <DECIMAL>` | Declared aggregate total. |
| `--declared <PATH>` | File or Pack member carrying the declared total. Defaults to the `declared_total` field in a JSON object or single-row table. |
| `--declared-field <FIELD>` | JSON key, JSON Pointer, or table column for the declared total. |
| `--declared-row <COL=VALUE>` | Select exactly one row in a declared table by its cell value. |
| `--origin-col <COL>` | Origin source ids, for `n_indep`. A JSON array of strings, or ids separated by `\|` or `;`. |
| `--canon-status-col <COL>` | `resolved`, `unresolved` or `ambiguous`. |
| `--stratify-by <COL>` | Stratum column. |
| `--stratum <VALUE>` | Scope the universe to an exact stratum. Repeat to include more. Overrides `columns.stratum_filter`. |
| `--lock <LOCKFILE>` | Require a `lock.v0` pin for each loose file and enforce any matching Pack member pins. Repeatable. |
| `--delimiter <DELIM>` | Force a CSV delimiter: `comma`, `tab`, `semicolon`, `pipe`, `caret`, `0xNN` or one character. |
| `--json` | One JSON object on one line. |
| `--out <PATH>` | Write the report to a file instead of stdout. |
| `--sample-missing <N>` | Most keys named in each sample list. Default 25. Counts are always complete. |
| `--no-witness` | Do not record the run in the witness ledger. |
| `--describe`, `--schema`, `--input-schema`, `--version` | Print the operator contract, the report schema, the spec-file schema, the version. |

With schema version 1, set `columns.sum` or `--sum-column COL` to reconcile
a signed amount against `--declared-total`. A separate `columns.weight`
still supplies non-negative weights for completeness and concentration.
Null, non-finite, and malformed sum cells refuse.

Subcommands, all read-only: `capabilities --json`, `robot-docs guide`, `doctor [health|triage|capabilities|robot-docs] [--json]`, `witness <query|last|count>`.

### Verified Pack inputs

Use a quoted `PACK_DIR#MEMBER` for the observed table, any roster, or the declared total. For an Excel sheet, use `PACK_DIR#file.xlsx#Sheet`.

```bash
coverage 'observations#deals.csv' --spec coverage.yaml \
  --universe 'sec=reference#filings.csv' --universe-key sec=accession \
  --declared 'reference#summary.json' --declared-field '/metrics/total_balance' \
  --json
```

Coverage recomputes the manifest's Pack ID and checks the selected member's bytes before parsing. The report records the Pack ID, member path, and content hash. Run `pack verify` for whole-Pack verification and any signature policy you rely on.

### In-memory evaluation

Rust callers can use `coverage::evaluate_csv_bytes` with named byte slices for the YAML spec, observed CSV, and optional roster CSVs. It returns the same `coverage.report.v0` format, including typed refusals. Disable default features to build the library without the CLI, including for `wasm32-unknown-unknown`.

## Agent / CI Integration

```bash
coverage --describe          # the operator contract: flags, exits, refusals, bands
coverage robot-docs guide    # a short guide written for agents
coverage doctor triage --json
```

A full chain:

```bash
# loans_canon.csv: keys resolved by canon. evidence.lock.json: written by lock.
coverage loans_canon.csv --spec market.coverage.yaml \
  --universe market=all_300_loans.csv --lock evidence.lock.json \
  --json > coverage.report.json || [ $? -eq 1 ]
assess verify.report.json coverage.report.json --policy market_claim.yaml --json
```

Evaluation runs append one record to `~/.cmdrvl/state/witness/witness.jsonl` (or `$EPISTEMIC_WITNESS`). A ledger failure is reported on stderr and never changes the output or the exit code.

## Refusal Codes

| Code | When |
| :--- | :--- |
| `E_IO` | A file cannot be read, or a lockfile cannot be parsed. |
| `E_UNREADABLE_TABLE` | A file is not a table the reader understands. `detail.reader_code` says why. |
| `E_EMPTY_INPUT` | The observed file or a roster has no rows. |
| `E_BAD_SPEC` | The spec is malformed, or lacks what the bound inputs need. |
| `E_MISSING_COLUMN` | A named column is absent, or its name appears twice. |
| `E_DUPLICATE_KEY` | A key repeats. Twelve monthly rows for one loan are not twelve loans. |
| `E_BAD_CELL` | A null key or weight, a number that is not a plain decimal, an unknown canon status, a malformed origin list. |
| `E_NEGATIVE_WEIGHT` | A weight below zero. |
| `E_ZERO_TOTAL_WEIGHT` | The weights sum to zero. A value column that is empty on every row is not this: it reports `SPARSE` and `n` 0. |
| `E_NON_FINITE_VALUE` | `NaN` or infinity. |
| `E_AMBIGUOUS_DENOMINATOR` | Both `--declared-total` and `--declared`. |
| `E_BAD_DENOMINATOR` | The declared total is not a positive decimal. |
| `E_INPUT_DRIFT` | `--lock`: a bound file's bytes differ from the lock. |
| `E_INPUT_NOT_LOCKED` | `--lock`: a bound file is not a member of any given lock. |

`refusal.detail.hint` says what to do next.

## Limitations

- **One row per entity.** Panels (loan by month) must be reduced to one period first.
- **Keys are compared byte for byte.** `LN-001` and `ln-001` are different entities. Run `canon` first.
- **Numbers are plain decimals.** `1,000`, `$5` and `(100)` are refused, not parsed.
- **No ancestry from `decoding` reports yet.** `--decoding` is not implemented; pass origin ids in a column with `--origin-col`.
- **No estimates.** coverage reports what is covered. It does not extrapolate to what is missing or compute confidence intervals.
- **Files are read into memory.**

## Spec

[`docs/PLAN_COVERAGE.md`](./docs/PLAN_COVERAGE.md) is the design. Its Part III lists what v0 implements and the decisions made where the design was silent.

## Development

```bash
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

See [`AGENTS.md`](./AGENTS.md).

## License

MIT. See [LICENSE](./LICENSE).

---

## Part of the CMD+RVL Open-Source Suite

- **Interactive offline demo & Claude Artifact prompt: [cmdrvl.com/tools/coverage/](https://cmdrvl.com/tools/coverage/)**
- **`canon`** ([demo](https://cmdrvl.com/tools/canon/) · [GitHub](https://github.com/cmdrvl/canon)) — resolve messy identifiers and entities against versioned local registries
- **`verify`** ([live WASM demo](https://cmdrvl.com/tools/verify/) · [GitHub](https://github.com/cmdrvl/verify)) — evaluate declared constraints and ground quotes against pinned sources
- **`assess`** ([demo](https://cmdrvl.com/tools/assess/) · [GitHub](https://github.com/cmdrvl/assess)) — classify an evidence bundle into `PROCEED`, `PROCEED_WITH_RISK`, `ESCALATE`, or `BLOCK`
- **`decoding`** ([demo](https://cmdrvl.com/tools/decoding/) · [GitHub](https://github.com/cmdrvl/decoding)) — settle conflicting multi-source claims with source-ancestry deduplication
- **`pack`** ([live WASM demo](https://cmdrvl.com/tools/pack/) · [GitHub](https://github.com/cmdrvl/pack)) — seal locks, coverage reports, and assessments into an offline-verifiable evidence pack

**Pairing with hosted data & MCPs:** `coverage` scores local sample completeness against a declared universe. For public-market and CRE reference populations with explicit missingness, pair it with [**Reveal MCP**](https://cmdrvl.com/tools/reveal/) + [**Data MCP**](https://cmdrvl.com/tools/data/) (keyed warehouse datasets), [**News MCP**](https://cmdrvl.com/tools/news/) (keyed retained CRE & data-center coverage), and [**Evidence MCP**](https://cmdrvl.com/tools/evidence/) (keyed upstream lineage).

Browse all 17 interactive CLI demos at **[cmdrvl.com/tools/](https://cmdrvl.com/tools/)**, embed browser verification with **[`@cmdrvl/web`](https://github.com/cmdrvl/web)**, or inspect the full open-source suite at **[github.com/cmdrvl](https://github.com/cmdrvl)**.
