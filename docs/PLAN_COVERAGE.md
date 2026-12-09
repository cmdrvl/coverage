# coverage — Population Coverage & Statistical Adequacy

## One-line promise

**Deterministic evaluation of population coverage (`k / N`, `$obs / $declared`), field completeness, and statistical adequacy (`n`, `n_eff`, `n_indep`, stratum balance) over canonicalized observations — emitting versioned `policy_signals` bands straight into `assess`.**

---

## Problem

Every upstream tool in the CMD+RVL spine answers a distinct factual question:

- `canon`: which messy identifiers refer to the same canonical entity?
- `shape`: can two snapshots be structurally compared?
- `rvl`: what materially changed between them?
- `verify`: do declared row/aggregate constraints and source-byte citations hold?
- `decoding`: do multiple claims independently corroborate each other, or share an upstream origin / conflict?
- `assess`: given a complete bundle of tool reports, should we `PROCEED`, `PROCEED_WITH_RISK`, `ESCALATE`, or `BLOCK`?

Even when every single one of those tools passes, a critical epistemic failure mode remains unguarded: **population and statistical insufficiency**.

Two concrete examples:

1. **Partial-universe summation (CMBS pari passu whole-loan reconstruction):** Three trust filings in the corpus report notes totaling `$310M`. Every note balance is 100% grounded in authentic SEC filings (`verify ground: PASS`), and the arithmetic is exact. Yet the prospectus annex declares a `$450M` whole loan — `$140M` sits outside the observed trusts. Summing the observed records does not establish the whole loan.
2. **Statistically inadequate aggregates (weighted market average from `3` of `300`):** Three loans carry grounded DSCR figures and exact weighted-average arithmetic. Even if every single value is authentic, `n = 3` out of a `300`-loan universe (or `n = 40` where one trophy asset represents `82%` of total balance, or `12` records descending from only `2` independent upstream filings) cannot support a market-level conclusion.

`assess` is intentionally a pure exact-equality policy router (`policy.v0` does not compute ratios, set differences, Kish effective sample sizes, or numeric threshold comparisons). `verify` checks declared pass/fail constraints and emits `severity_band`, not multi-source coverage manifests or statistical power diagnostics.

`coverage` fills this exact gap upstream of `assess` — keeping `assess` narrow and pure while making population sufficiency deterministic, versioned, and auditable.

### Core principle

**Coverage is a claim, not an assumption. Grounding and arithmetic establish that observed numbers are authentic; `coverage` establishes whether the observed population actually supports the claim being made.**

---

## Non-negotiables (engineering contract)

These are not aspirations. They are the contract. If any are violated, `coverage` is not `coverage` yet.

1. **Deterministic** — Same bound inputs + same spec = byte-for-byte identical report output. No randomness, no ambient network calls, no timestamps in decision fields.
2. **No `HashMap` in JSON output** — All serialized maps use `BTreeMap` or insertion-ordered structures (`spine-rules` golden rule `no-hashmap-in-output.yml`).
3. **Spec is content-hashed** — Output carries `spec_hash` equal to the SHA-256 of the raw `coverage.spec.v0` file bytes.
4. **Input locks honored (`lock.v0`)** — Optional repeatable `--lock <LOCKFILE>` validates bound observed/universe files before evaluation and refuses with `E_INPUT_DRIFT` or `E_INPUT_NOT_LOCKED` on mismatch.
5. **Exact mass arithmetic** — Mass/weight totals and coverage ratios use exact decimal arithmetic where representable (never order-dependent floating-point summation drift); non-finite values (`NaN`, `Inf`) refuse immediately with `E_NON_FINITE_VALUE`.
6. **Honest denominators (never invent 100%)** — When no universe roster or declared total is bound, `coverage` emits `universe_band: UNKNOWN_UNIVERSE`. Missing a denominator never silently passes a completeness requirement.
7. **Grain safety first** — Duplicate entity keys on `--key` refuse with `E_DUPLICATE_KEY` so 12 monthly observations of 1 loan are never silently counted as `n = 12`.
8. **`#![forbid(unsafe_code)]`** — No unsafe blocks anywhere in the crate.

---

## Where `coverage` fits in the CMD+RVL spine

```text
                ┌───────────────────┐
                │       canon       │  Identity resolution: canonical entity IDs
                │  (identity spine) │  + explicit unresolved/ambiguous status
                └─────────┬─────────┘
                          │ canonicalized observations & rosters
        ┌─────────────────┼─────────────────┐
        ▼                 ▼                 ▼
┌───────────────┐ ┌───────────────┐ ┌───────────────┐
│    verify     │ │   decoding    │ │   coverage    │
│ constraints & │ │ corroboration │ │ universe k/N, │
│ byte grounding│ │  & ancestry   │ │ $obs/$decl,   │
│               │ │(origin_ids)   │ │ n_eff, n_indep│
└───────┬───────┘ └───────┬───────┘ └───────┬───────┘
        │                 │                 │
        │   verify.report │  decoding.v0    │  coverage.report.v0
        │  policy_signals │  policy_signals │   policy_signals
        └─────────────────┼─────────────────┘
                          ▼
                ┌───────────────────┐
                │      assess       │  Pure exact-match policy gate:
                │  (policy router)  │  PROCEED | PROCEED_WITH_RISK | ESCALATE | BLOCK
                └─────────┬─────────┘
                          ▼
                ┌───────────────────┐
                │       pack        │  Content-addressed sealed evidence bundle
                └───────────────────┘
```

### How `canon` and `decoding` plug directly into `coverage`

1. **`canon` -> `coverage` (entity identity & honest coverage intervals):**
   Comparing raw strings (`"One Vanderbilt"` vs. `"1 Vanderbilt Ave"` vs. CUSIP) causes false missing keys, false extra keys, and inflated `n`. Running `canon` first produces canonical IDs plus an explicit resolution status (`resolved`, `unresolved`, `ambiguous`). When `coverage` receives `--canon-status-col`, it computes:
   - **Confirmed coverage lower bound:** resolved observed entities matching the universe.
   - **Upper bound:** assuming unresolved observed entities map into currently uncovered universe entities.
   - Example: `42/50` confirmed (`84.0%`) with `3` unresolved records -> reported coverage interval `[0.84, 0.90]` and `identity_resolution_band: UNRESOLVED_PRESENT`, instead of pretending exactness.

2. **`decoding` -> `coverage` (ancestry-adjusted `n_indep`):**
   If `12` observed records trace back to `2` underlying filings, treating `n = 12` as 12 independent statistical observations is false corroboration. Passing `--origin-col` (or `--decoding <FILE>` with `origin_source_ids`) lets `coverage` collapse connected origin components—using the exact same connected-component semantics as `decoding`—to compute **`n_indep`** (effective independent observations) alongside raw `n` and weight-adjusted `n_eff`.

---

## Scope boundary

### In scope (v0)

- Evaluate one `--observed` relation (CSV, Parquet, JSONL, or XLSX via `cmdrvl-tabular`) against a versioned `coverage.spec.v0` YAML spec
- Three explicit denominator modes:
  1. **Plural roster denominator(s):** zero, one, or multiple `--universe <NAME=PATH>` bindings (set overlap, named missing/extra keys, and cross-universe divergence reconciliation)
  2. **Mass / aggregate denominator:** `--declared-total <DECIMAL>` or `--declared <PATH>` (`mass_coverage_ratio`, `unexplained_gap`, and `> 1.0` over-coverage detection)
  3. **Unknown universe:** explicit `UNKNOWN_UNIVERSE` state with statistical adequacy evaluation only
- Target-field completeness by **count** and by **weight/mass**
- Statistical adequacy metrics: distinct entity `n`, ancestry-adjusted `n_indep`, Kish effective sample size `n_eff`, top-1 / top-k weight concentration, optional stratum coverage & dropout detection, and partial-coverage bounds
- `canon` unresolved-identity interval propagation (`--canon-status-col`)
- Deterministic `coverage.report.v0` JSON output with exact `policy_signals` directly consumable by `assess`
- Human-readable summary renderer, `lock.v0` verification, witness ledger (`coverage witness`), read-only `doctor`/`capabilities`/`robot-docs` surface, `operator.json`

### Excluded (not `coverage`'s job)

- Entity resolution or fuzzy matching (that's `canon`)
- Row-level validation rules, foreign keys, or source-byte citation grounding (that's `verify`)
- Claim value conflict adjudication across competing sources (that's `decoding`)
- Proceeding, escalating, or blocking decisions (that's `assess`)
- Pairwise schema/delta diffing between two period snapshots (that's `shape` and `rvl`)
- Statistical modeling, imputation, regression, or ML-based inference

### Deferred (v1+)

- Multi-period panel coverage matrices (period × entity completeness grids)
- Native triple-store / RDF named-graph coverage manifest export
- Bootstrap resampling confidence intervals (v0 uses deterministic analytic/closed-form SE and worst-case missing-mass bounds so output stays 100% deterministic with zero RNG state)

---

# Part I — Design Specification

---

## The three denominator modes

Real-world datasets rarely give you a single authoritative `universe.csv`. `coverage` handles all three real patterns explicitly:

| Mode | CLI input | What is known | Key metrics | Primary failure modes caught |
| --- | --- | --- | --- | --- |
| **1. Roster (`k / N`)** | `--universe <NAME=PATH>` (repeatable) | Named entities claimed to exist in target population | `entity_coverage_ratio`, `missing_keys`, `extra_keys`, `universe_agreement` (Jaccard / symmetric diff across multiple universes) | Silent omissions, unmapped extras, disagreeing vendor/filing universes |
| **2. Mass (`$obs / $decl`)** | `--declared-total <DEC>` or `--declared <PATH>` | Total aggregate magnitude (e.g., `$450M` whole loan, `$340B` BDC market) without IDs for missing pieces | `mass_coverage_ratio`, `unexplained_gap`, `over_coverage_delta` | Partial-universe summation (`PARTIAL_KNOWN_MISSING`), double-counted duplicates (`OVER_COVERAGE`) |
| **3. Unknown universe** | Neither provided | Only the observed sample itself | `n`, `n_indep`, `n_eff`, top-k concentration, field completeness | Thin samples (`n = 3`), weight domination (`n_eff = 1.2`), shared-origin echo (`n_indep = 1`) |

Roster and mass denominators can be supplied **together** (e.g., a roster of 47 BDCs *plus* an industry aggregate total of `$340B`) — both layers are evaluated and reported independently.

---

## Core deterministic metrics

Let the observed relation contain distinct entities $i \in \{1, \dots, n\}$ (after verifying uniqueness on `--key` and filtering out rows with null target `--value` for the value-bearing subset $S \subseteq \{1, \dots, n\}$ with $|S| = n_{\text{obs}}$):

1. **Entity coverage (Roster mode):**
   - For each bound universe $U_m$:
     $$\text{entity\_coverage}_m = \frac{|O \cap U_m|}{|U_m|}$$
     with explicit sorted lists of `missing_keys` ($U_m \setminus O$, capped in summary with full count) and `extra_keys` ($O \setminus U_m$).
   - When multiple universes $U_1, \dots, U_M$ are bound, `coverage` computes pairwise agreement (Jaccard index and union-vs-intersection gap) and flags `universe_agreement_band: CONFLICTED` if claimed universes diverge beyond declared tolerance.
   - When `--canon-status-col` identifies $u$ unresolved observed rows, the coverage interval is:
     $$\left[\frac{|O_{\text{res}} \cap U|}{|U|},\; \min\left(1,\; \frac{|O_{\text{res}} \cap U| + u}{|U|}\right)\right]$$

2. **Mass coverage (Mass mode):**
   - Given non-negative entity weights/amounts $w_i$ and declared total $W_{\text{decl}} > 0$:
     $$\text{mass\_coverage} = \frac{\sum_{i \in O} w_i}{W_{\text{decl}}}, \qquad \text{unexplained\_gap} = W_{\text{decl}} - \sum_{i \in O} w_i$$
   - If $\sum w_i > W_{\text{decl}} \cdot (1 + \tau_{\text{over}})$, `universe_band` becomes `OVER_COVERAGE` (catching duplicate note representations or cross-grain double counting).

3. **Field completeness (Count & Mass):**
   $$\text{field\_completeness\_count} = \frac{n_{\text{obs}}}{n}, \qquad \text{field\_completeness\_mass} = \frac{\sum_{i \in S} w_i}{\sum_{i \in O} w_i}$$
   Both are evaluated; the band reflects the stricter (worse) of count and mass completeness unless the spec explicitly configures otherwise.

4. **Statistical adequacy (`n`, `n_indep`, `n_eff`, concentration):**
   - **Distinct sample size:** $n_{\text{obs}} = |S|$ (distinct entities with non-null target value).
   - **Ancestry-adjusted independent sample size ($n_{\text{indep}}$):** Number of connected components over `origin_source_ids` among value-bearing entities $S$. Two entities sharing an upstream filing/origin collapse into one independent component. If no origin data is supplied, `n_indep` is reported as `null` (not silently assumed equal to $n_{\text{obs}}$ when `require_ancestry: true`).
   - **Kish effective sample size ($n_{\text{eff}}$):** For weighted claims with positive weights $w_i$ on $i \in S$:
     $$n_{\text{eff}} = \frac{\left(\sum_{i \in S} w_i\right)^2}{\sum_{i \in S} w_i^2}$$
     Notice $1 \le n_{\text{eff}} \le n_{\text{obs}}$. Equal weights give $n_{\text{eff}} = n_{\text{obs}}$; one entity holding $85\%$ of total weight collapses $n_{\text{eff}}$ toward $\approx 1.38$.
   - **Concentration ratios:** `top_1_weight_share` and `top_3_weight_share`.
   - **Stratum balance (optional `--stratify-by <COL>`):** Per-stratum entity/mass coverage ratios and `zero_coverage_strata` count, catching selection bias where overall coverage is high (`90%`) while an entire vintage, property type, or servicer is `0%`.
   - **Stratum scope:** Repeatable `--stratum <VALUE>` (overrides `columns.stratum_filter`) requires a stratum column and at least one universe. Each roster is evaluated only over rows whose stratum matches a selected value byte-for-byte. The input receipt keeps the original member hash and Pack ID, and `inputs.stratum_filter` lists the active values in sorted order. A bound roster with zero matching rows returns `E_EMPTY_INPUT`. If the observed table contains the stratum column, an out-of-scope or null stratum returns `E_BAD_CELL`. If the column is absent, compare every observed key with the scoped roster and keep unmatched keys as extra entities.

---

## CLI

```text
coverage <OBSERVED> --spec <SPEC> [OPTIONS]
coverage witness <query|last|count> [OPTIONS]
coverage doctor [triage|health|capabilities|robot-docs] [--json]
coverage capabilities --json
coverage robot-docs guide
coverage --describe
coverage --schema
coverage --input-schema
coverage --version

Arguments:
  <OBSERVED>                      Observed dataset (CSV, Parquet, JSONL, XLSX#Sheet)

Required options:
  --spec <PATH>                   Coverage specification file (coverage.spec.v0 YAML)

Data & denominator options:
  --key <COL[,COL...]>            Entity grain key column(s) (overrides spec default)
  --value <COL>                   Target metric column being aggregated/evaluated
  --weight <COL>                  Weight / balance column for mass coverage and n_eff
  --universe <NAME=PATH>          Claimed universe roster (repeatable for plural coverage)
  --universe-key <COL[,COL...]>   Key column(s) in universe file(s) (defaults to --key)
  --declared-total <DECIMAL>      Declared aggregate denominator (e.g. whole-loan amount)
  --declared <PATH>               JSON/CSV file carrying declared aggregate denominator
  --origin-col <COL>              Column holding origin_source_id(s) for n_indep
  --decoding <PATH>               decoding output supplying claim ancestry for n_indep
  --canon-status-col <COL>        Column holding canon status (resolved|unresolved|ambiguous)
  --stratify-by <COL>             Optional stratum column for dropout/skew analysis
  --stratum <VALUE>              Scope roster rows to an exact stratum. Repeat to include more.
  --lock <LOCKFILE>               Verify bound input bytes against lock.v0 (repeatable)

Output & ledger options:
  --json                          Emit coverage.report.v0 JSON to stdout
  --out <PATH>                    Write report to file instead of stdout
  --sample-missing <N>            Include up to N named missing keys in output (default: 25)
  --no-witness                    Suppress witness ledger recording
```

### Exit codes

Aligned with CMD+RVL family conventions (`spine-rules`):

| Exit | Outcome | Meaning |
| --- | --- | --- |
| `0` | `ADEQUATE` | All declared coverage, completeness, and adequacy bands pass clean |
| `1` | `PARTIAL` | Bounded, disclosed deficiencies (e.g. `PARTIAL_KNOWN_MISSING` or `THIN_SAMPLE`) |
| `1` | `INADEQUATE` | Hard sufficiency failure (`INSUFFICIENT`, `OVER_COVERAGE`, `CONCENTRATED`, `STRATUM_MISSING`) |
| `2` | `REFUSAL` | Could not evaluate safely (bad input, grain violation, lock drift, bad spec) or usage error |

---

## Specification schema (`coverage.spec.v0`)

Specs are declarative, versioned YAML files — humans review the standard, not ad-hoc agent prose.

```yaml
schema_version: 1
spec_id: cmbs.market_weighted_avg.v1
claim_type: weighted_average   # exact_sum | weighted_average | market_estimate | inventory_list
description: Sufficiency standard for CMBS weighted-average market metrics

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
    partial_min: 0.70           # [0.70, 0.98) -> PARTIAL_KNOWN_MISSING; < 0.70 -> INSUFFICIENT
    over_coverage_max: 1.005    # > 1.005 -> OVER_COVERAGE
    universe_agreement_min: 0.95
    allow_unknown_universe: false

  field_completeness:
    complete_min: 0.95          # >= 0.95 -> COMPLETE
    partial_min: 0.75           # [0.75, 0.95) -> PARTIAL; < 0.75 -> SPARSE

  sample_adequacy:
    min_n_adequate: 30
    min_n_thin: 10
    min_n_eff_adequate: 15.0
    min_n_eff_thin: 5.0
    min_n_indep_adequate: 10
    min_n_indep_thin: 3
    max_top_1_share: 0.25       # > 0.25 -> CONCENTRATED

  stratum_balance:
    min_stratum_coverage: 0.50  # any stratum == 0 -> STRATUM_MISSING; < 0.50 -> SKEWED
```

---

## Report contract (`coverage.report.v0`)

Designed so `assess` ingests it natively with zero adapter glue (`tool`, `version`, `outcome`, `policy_signals`, `refusal`):

```json
{
  "tool": "coverage",
  "version": "coverage.report.v0",
  "outcome": "INADEQUATE",
  "spec": {
    "id": "cmbs.market_weighted_avg.v1",
    "claim_type": "weighted_average",
    "sha256": "sha256:..."
  },
  "inputs": {
    "observed": { "source": "observed_dscr.csv", "content_hash": "sha256:...", "rows": 3 },
    "universes": [
      { "name": "market", "source": "all_300_loans.csv", "content_hash": "sha256:...", "rows": 300 }
    ],
    "declared_total": null
  },
  "metrics": {
    "universe": {
      "basis": "roster",
      "observed_entities": 3,
      "claimed_universe_entities": 300,
      "matched_entities": 3,
      "missing_entities": 297,
      "extra_entities": 0,
      "entity_coverage_ratio": 0.01,
      "entity_coverage_interval": [0.01, 0.01],
      "observed_mass": "48200000.00",
      "declared_mass": null,
      "mass_coverage_ratio": null,
      "unexplained_gap": null,
      "universe_agreement_jaccard": null
    },
    "field_completeness": {
      "value_column": "dscr",
      "non_null_count": 3,
      "count_ratio": 1.0,
      "mass_ratio": 1.0
    },
    "sample_adequacy": {
      "n": 3,
      "n_indep": 3,
      "n_eff": 2.41,
      "top_1_weight_share": 0.54,
      "top_3_weight_share": 1.0
    },
    "identity_resolution": {
      "resolved_entities": 3,
      "unresolved_entities": 0,
      "ambiguous_entities": 0
    },
    "stratum_balance": null
  },
  "missing_sample": ["LN-0004", "LN-0005", "..."],
  "policy_signals": {
    "universe_band": "INSUFFICIENT",
    "universe_agreement_band": "SINGLE_UNIVERSE",
    "field_completeness_band": "COMPLETE",
    "sample_adequacy_band": "INSUFFICIENT",
    "stratum_balance_band": "NOT_EVALUATED",
    "identity_resolution_band": "CLEAN"
  },
  "refusal": null
}
```

### Canonical `policy_signals` band vocabularies (for `assess`)

| Signal key | Possible exact values |
| --- | --- |
| `universe_band` | `COMPLETE`, `PARTIAL_KNOWN_MISSING`, `INSUFFICIENT`, `OVER_COVERAGE`, `UNKNOWN_UNIVERSE` |
| `universe_agreement_band` | `AGREED`, `CONFLICTED`, `SINGLE_UNIVERSE`, `NOT_APPLICABLE` |
| `field_completeness_band` | `COMPLETE`, `PARTIAL`, `SPARSE`, `NOT_APPLICABLE` |
| `sample_adequacy_band` | `ADEQUATE`, `THIN_SAMPLE`, `CONCENTRATED`, `INSUFFICIENT`, `NOT_APPLICABLE` |
| `stratum_balance_band` | `BALANCED`, `SKEWED`, `STRATUM_MISSING`, `NOT_EVALUATED` |
| `identity_resolution_band` | `CLEAN`, `UNRESOLVED_PRESENT`, `NOT_EVALUATED` |

---

## Refusal taxonomy (`exit 2`, `outcome: null`)

| Refusal code | Condition |
| --- | --- |
| `E_DUPLICATE_KEY` | Observed or universe input contains duplicate `--key` tuples (grain violation) |
| `E_MISSING_COLUMN` | Declared `key`, `value`, `weight`, `origin`, `canon_status`, or `stratify_by` column missing |
| `E_NEGATIVE_WEIGHT` | Negative weight/balance encountered where non-negative mass is required |
| `E_ZERO_TOTAL_WEIGHT` | Sum of weights on value-bearing rows is `0` when `weight` is required |
| `E_NON_FINITE_VALUE` | `NaN` or `±Infinity` in value or weight column |
| `E_EMPTY_INPUT` | Observed or bound universe file contains zero rows |
| `E_BAD_SPEC` | Malformed or contradictory `coverage.spec.v0` YAML |
| `E_AMBIGUOUS_DENOMINATOR` | Both `--declared-total` and `--declared` supplied simultaneously |
| `E_INPUT_DRIFT` | Bound file hash disagrees with `--lock` manifest |
| `E_INPUT_NOT_LOCKED` | `--lock` supplied, but a bound input is absent from the lock manifest |

---

# Part II — End-to-End Worked Examples

---

## Example 1: CMBS pari passu whole-loan reconstruction (`exact_sum`, mass denominator)

**Scenario:** An agent investigates a CMBS whole loan distributed across trusts. The prospectus annex declares a `$450,000,000` whole loan. Only three trusts are observed in the corpus, holding notes totaling `$310,000,000`.

**Spec (`pari_passu_whole_loan.coverage.yaml`):**
```yaml
schema_version: 1
spec_id: cmbs.pari_passu.whole_loan.v1
claim_type: exact_sum

columns:
  key: [canon_note_id]
  weight: cut_off_balance

thresholds:
  universe:
    complete_min: 0.995          # within 0.5% of declared whole loan
    partial_min: 0.01            # known partial universe (never claim whole)
    over_coverage_max: 1.005     # > 100.5% catches duplicate note counting
    allow_unknown_universe: false
```

**Command:**
```bash
coverage observed_notes.csv \
  --spec pari_passu_whole_loan.coverage.yaml \
  --declared-total 450000000 \
  --lock evidence.lock.json \
  --json > coverage.report.json
```

**Three outcomes handled identically:**
- **Partial corpus (`$310M / $450M`):** `mass_coverage_ratio = 0.6889`, `unexplained_gap = $140,000,000` -> `universe_band: PARTIAL_KNOWN_MISSING`. Downstream `assess` routes to `PROCEED_WITH_RISK` (with `risk_code: PARTIAL_WHOLE_LOAN_CORPUS`) or `BLOCK` if the caller asked for an unqualified whole-loan total.
- **Duplicate representation (`$620M / $450M`):** Same note pulled from two tables under different local keys -> `mass_coverage_ratio = 1.3778` -> `universe_band: OVER_COVERAGE`. `assess` immediately routes to `BLOCK` (`risk_code: POSSIBLE_DOUBLE_COUNT`).
- **Complete reconstruction (`$450M / $450M`):** `mass_coverage_ratio = 1.0000`, `unexplained_gap = 0` -> `universe_band: COMPLETE`. Combined with `verify: PASS` and `decoding: CONVERGED`, `assess` emits `PROCEED`.

---

## Example 2: Weighted market average from `3` of `300` loans (`weighted_average`)

**Scenario:** An agent computes a weighted average DSCR of `1.42x` across `3` loans. All 3 citations pass `verify ground` (`3/3 PASS`), and the weighted average math is exact. The target market roster contains `300` loans.

**Command:**
```bash
coverage observed_dscr.csv \
  --spec cmbs.market_weighted_avg.v1.yaml \
  --universe market=all_300_loans.csv \
  --json > coverage.report.json

assess verify.report.json decoding.report.json coverage.report.json \
  --policy market_claim.assess.yaml --json
```

**Result:**
- `coverage` reports `entity_coverage_ratio: 0.01`, `n: 3`, `n_eff: 2.41`, `universe_band: INSUFFICIENT`, `sample_adequacy_band: INSUFFICIENT`.
- `assess` matches:
  ```yaml
  - name: insufficient_sample_blocks_market_claim
    when:
      coverage:
        signals:
          sample_adequacy_band: INSUFFICIENT
    then:
      decision_band: BLOCK
      risk_code: INSUFFICIENT_STATISTICAL_BASIS
  ```
- Output: **`BLOCK`** (`exit 2`), despite `verify` passing `100%`.

---

## Example 3: Concentrated or shared-origin sample (`n = 40`, `n_eff = 1.4` or `n_indep = 2`)

**Scenario:** Two subtle traps where raw `n` looks healthy (`n = 40`):
- **Weight domination:** One `$850M` trophy loan sits alongside 39 `$4M` loans (`top_1_weight_share = 0.845`, `n_eff = 1.39`). `coverage` emits `sample_adequacy_band: CONCENTRATED` -> `assess` routes to `PROCEED_WITH_RISK` or `ESCALATE` (`risk_code: WEIGHT_CONCENTRATION`).
- **Shared-origin echo (`decoding` + `coverage` synergy):** `15` vendor rows all descend from only `2` original SEC filings (`origin_source_ids` collapses to `2` connected components -> `n_indep = 2` against `min_n_indep_thin: 3`). `coverage` emits `sample_adequacy_band: INSUFFICIENT` -> `assess` routes to `ESCALATE` / `BLOCK` (`risk_code: SHARED_ORIGIN_SAMPLE_INFLATION`).

---

## Example 4: Plural universe reconciliation + `canon` unresolved interval (BDC coverage)

**Scenario:** Mirroring `coverage-doctrine.md` for quarterly BDC look-through holdings: two independent universe rosters exist (`edgar_bdcs.csv` listing 47 funds, `dira_bdcs.csv` listing 48 funds). `canon` resolves 44 observed filings cleanly and tags 2 observed names as `unresolved`.

**Command:**
```bash
coverage bdc_observed_canon.csv \
  --spec bdc_lookthrough.coverage.yaml \
  --key canon_fund_id \
  --canon-status-col canon_status \
  --universe edgar=edgar_bdcs_canon.csv \
  --universe dira=dira_bdcs_canon.csv \
  --declared-total 340000000000 \
  --json > coverage.report.json
```

**What `coverage` produces in one deterministic artifact:**
- Roster coverage vs. `edgar`: confirmed `44/47` (`93.6%`), interval `[0.936, 0.979]` given `2` unresolved identities; named missing list (`3` funds).
- Roster coverage vs. `dira`: confirmed `44/48` (`91.7%`), interval `[0.917, 0.958]`.
- Cross-universe reconciliation: `edgar` vs. `dira` Jaccard `0.979` (`1` fund present in `dira` not in `edgar`, named in report) -> `universe_agreement_band: AGREED`.
- Mass reconciliation vs. `$340B` industry aggregate -> `mass_coverage_ratio: 0.962` (`PARTIAL_KNOWN_MISSING`, gap `$12.9B`).
- `identity_resolution_band: UNRESOLVED_PRESENT` (`2` unresolved funds surfaced explicitly for review).
- Downstream `assess` emits `PROCEED_WITH_RISK` with exact risk factors and the full coverage paragraph ready for `pack seal`.

---

## Implementation roadmap

1. **Phase 0 (Design & Prototype):** Validate `coverage.report.v0` and `policy_signals` against real `assess` policies using a lightweight prototype on CMBS pari passu and market-average test cases.
2. **Phase 1 (Rust CLI v0):** Build `coverage` in Rust (`#![forbid(unsafe_code)]`, `cmdrvl-tabular` reader, exact decimal mass arithmetic, `lock.v0`, `BTreeMap` output, `witness`, `doctor`, `capabilities`, `operator.json`, golden tests, `assess` integration fixtures).
3. **Phase 2 (Spine Integration):** Publish Homebrew formula (`cmdrvl/tap/coverage`), add `coverage` fixtures to `assess` and `pack`, and wire into `spine-rules` CI.

---

# Part III — v0 implementation status and decisions

Parts I and II are the design. This part records what the v0 code does, where it departs from the text above, and how it settles points the design left open. Where this part and an earlier section disagree, this part describes the code.

## Status

Implemented (Phase 1): roster, mass and unknown-universe denominators; plural universes and their agreement; the canon unresolved interval; field completeness by count and mass; `n`, `n_eff`, `n_indep`, top-1 and top-3 share; stratum coverage; the six bands; `--lock`; witness, doctor, capabilities, `operator.json`, `--schema`, `--input-schema`.

Not implemented:

- **`--decoding`.** The flag is not accepted. A decoding report carries ancestry per claim, and the design does not say how a claim maps to an observed row. Origin ids come from a column (`--origin-col`) only. Tracked as a bead.
- **Phase 0** (a prototype before the Rust build) was skipped. The band vocabulary was instead checked by running real v0 reports through the released `assess` with the policy in `tests/fixtures/market_claim.assess.yaml`.
- **Phase 2**: v0.1.0 is released with a Homebrew formula. There are no fixtures in `assess` or `pack` yet.

## Departures from Parts I and II

1. **A refusal's `outcome` is `"REFUSAL"`, not `null`.** This is the family convention (`cmdrvl-core`'s refusal envelope, and what `assess` and the spine-rules suite expect). On a refusal `metrics` and `inputs` are `null` and `policy_signals` is `{}`.
2. **Four more refusal codes**: `E_IO` (a file cannot be read; a lockfile cannot be parsed), `E_UNREADABLE_TABLE` (not a table the reader understands), `E_BAD_CELL` (a null key or weight, a number that is not a plain decimal, an unknown canon status, a malformed origin list), `E_BAD_DENOMINATOR` (a declared total that is not a positive decimal).
3. **Refusal guidance is in `refusal.detail.hint`.** `next_command` is always `null`: coverage cannot write a command that repairs a data file.
4. **Example 1's report prints `"observed_mass": "310000000"`**, not `"310000000.00"`. Masses are printed in canonical decimal form (no trailing zeros), so the same quantity always prints the same way.
5. **Example 4's stratum and field bands** are `NOT_EVALUATED` / `NOT_APPLICABLE`, since its spec has no such sections.

## Decisions on open points

Schema version 1 accepts optional `columns.sum` (CLI override
`--sum-column`). It holds exact signed decimals and refuses nulls.
The weight role still supplies non-negative weights. When both roles are
present, the report retains `observed_mass` and reconciles `observed_sum`
against `declared_sum`. The `signed_delta` is observed minus declared.
For a nonzero declared sum, the coverage ratio is observed divided by
declared. A negative ratio is insufficient. Gap and excess are absolute
residuals assigned according to whether the ratio is below or above one.
For a zero declared sum, the ratio is null. Equality gives a complete
mass band and zero gap and excess. A nonzero observed sum gives an
insufficient mass band, an absolute gap, and zero excess.

**Which bands are evaluated.** Each `thresholds` section present in the spec is evaluated; an absent section gives `NOT_APPLICABLE` (or `NOT_EVALUATED` for strata and identity). `claim_type` is recorded in the report and does not change the evaluation.

**What a spec must contain for the inputs bound.** These refuse with `E_BAD_SPEC`: a denominator bound with no `thresholds.universe`; a declared total with no weight column or no `over_coverage_max`; two or more rosters with no `universe_agreement_min`; a threshold that needs a value, weight, origin or stratum column that is not named. The spec parser rejects unknown fields.

**Outcome.**

- `INADEQUATE`: `universe_band` is `INSUFFICIENT` or `OVER_COVERAGE`, or `UNKNOWN_UNIVERSE` without `allow_unknown_universe: true`; agreement `CONFLICTED`; field `SPARSE`; sample `INSUFFICIENT` or `CONCENTRATED`; `STRATUM_MISSING`.
- `PARTIAL`: otherwise, if any of `PARTIAL_KNOWN_MISSING`, field `PARTIAL`, `THIN_SAMPLE`, `SKEWED`, `UNRESOLVED_PRESENT`.
- `ADEQUATE`: otherwise. `UNKNOWN_UNIVERSE` with `allow_unknown_universe: true` does not lower the outcome; the band still says `UNKNOWN_UNIVERSE`.

**Sample band order.** `INSUFFICIENT` if `n` is 0, if `require_ancestry` is set and a value-bearing entity has no origin, or if `n`, `n_eff` or `n_indep` is below its thin floor; else `CONCENTRATED` if the top-1 share exceeds `max_top_1_share`; else `THIN_SAMPLE` if any is below its adequate floor; else `ADEQUATE`. Only the floors the spec names are applied.

**Thresholds are inclusive at the floor**: a ratio equal to `complete_min` is `COMPLETE`. `over_coverage_max` and `max_top_1_share` are exclusive: a ratio equal to the maximum passes.

**Universe band with both denominators.** The roster band and the mass band are computed separately and `universe_band` is the worse. Over-coverage applies to mass only; observed records absent from a roster are reported as `extra_entities` and do not raise coverage.

**Plural universes.** `metrics.rosters[]` has every roster's figures and its own band. `metrics.universe` shows the governing roster: the one with the lowest confirmed coverage, the first bound on a tie. `metrics.universe_agreement[]` has each pair; the headline Jaccard is the lowest, and that is what `universe_agreement_min` is compared to.

**Roster keys.** `--universe-key NAME=COL[,COL...]` sets the named roster's ordered key columns. One bare list sets the fallback, which defaults to the observed key columns. Every list must have the same arity as the observed key. The report stores the fallback in `inputs.columns.universe_key` and includes `inputs.universes[].key_columns` when a roster uses different columns.

**Unresolved identities.** A row whose canon status is `unresolved` or `ambiguous` is never matched to a roster, even if its key appears there, and its key may be null. It still counts in `n` and in mass. The interval is `[matched / N, min(1, (matched + u) / N)]` with `u` the number of such rows. Bands use the lower bound. Statuses are exactly `resolved`, `unresolved`, `ambiguous`.

**Independence.** Two entities are linked if they share any origin id; `n_indep` is the number of connected components among value-bearing entities. Entities with no origin are all placed in one shared component: unknown ancestry is not evidence of independence. The origin cell is a JSON array of strings, or ids separated by `|` or `;`.

**`n`.** With a value column, the entities whose value is non-null; without one, all entities. `n_eff` and the top shares use the weights of the same entities.

**Field completeness** is the lower of the count ratio and, when there is a weight column, the mass ratio.

**No row carries the value (bd-2kh).** This is a finding, not a refusal: `non_null_count` 0, `count_ratio` 0, `mass_ratio` 0, `n` 0, `n_eff` and the top shares null, `n_indep` 0. With a `sample_adequacy` section the band is `INSUFFICIENT` whichever floors are named. `E_ZERO_TOTAL_WEIGHT` is kept for weights that cannot be used: all observed weights sum to zero, or value-bearing rows exist and their weights sum to zero. This narrows the table in Part II, which refused whenever the value-bearing weights summed to zero.

**`require_ancestry` (bd-w93).** When true, an origin column must be named, and every value-bearing entity must carry at least one origin id. If any does not (`origin_missing_entities` > 0) the sample band is `INSUFFICIENT`. `require_ancestry: true` counts as a threshold on its own, so a `sample_adequacy` section may hold nothing else.

**Strata.** A stratum band needs a roster that carries the stratum column (`E_MISSING_COLUMN` if a bound roster lacks it). Coverage per stratum is matched over claimed, using the roster's stratum for each entity. With no roster the band is `NOT_EVALUATED` and only observed counts per stratum are listed.

**Numbers.** Weights, values and the declared total follow the JSON number grammar: digits, an optional fraction and exponent, an optional leading `-`. No `+`, thousands separators, currency signs or surrounding spaces. A null weight refuses. `--declared` JSON must carry the total as a string or an integer; a fractional JSON number is refused because its exact decimal text is not preserved by every writer.

**Declared sources.** By default a JSON object or single-row table supplies `declared_total`. `--declared-field` selects a JSON key, RFC 6901 JSON Pointer, or table column. `--declared-row COL=VALUE` requires one exact match against normalized table cells. The report includes any explicit field and row selector under `inputs.declared_source`. The same rules apply to loose files and verified members.

**Ratios** are computed exactly and printed as numbers rounded half-up to 6 places. Bands are decided before rounding.

**Hashes.** Input and spec hashes in the report are `sha256:` (as in Part I). Witness record hashes are `blake3:`, as in the other tools.

**Pack binding.** `PACK_DIR#MEMBER` binds a member listed in an extracted `pack.v0` manifest. Append `#Sheet` for a workbook sheet. A literal existing file path has precedence over selector syntax. Coverage checks the canonical Pack ID and member hash, then evaluates those same bytes. It reports `pack: { pack_id, member }` for each Pack input and includes the manifest and member digests in the witness ledger. Whole-Pack closure and signature verification are performed with `pack verify`.

**Locks.** When `--lock` is supplied, every loose data file must be pinned by at least one lock. Pack members carry their own pin. If a lock explicitly names the same Pack address, physical path, or exact manifest member path, every matching lock pin must agree with the bytes. The spec has its own report hash.

**Portable API.** The default Cargo features build the CLI. `--no-default-features` builds the library for native Rust and `wasm32-unknown-unknown`. `evaluate_csv_bytes` checks the spec and parses named CSV byte slices with the same reader and exact evaluator as the CLI. Use identical source labels and options to obtain identical JSON for equivalent CSV inputs.

**One-column tables.** The shared reader does not name a delimiter for a file that no delimiter splits into two columns. coverage reads such a file as a single column, since a roster is often exactly that. A file that two delimiters split equally well is still refused; `--delimiter` settles it.

**Keys** are compared as raw bytes after the reader's own cell handling. A composite key is the tuple of its cells and is printed as a JSON array.
