# coverage

> *How much of the claimed target population do these observed records actually represent — and is that population adequate for the claim being made?*

**Deterministic population coverage and statistical adequacy evaluation for the CMD+RVL epistemic spine.**

Status: **design specification (pre-v0)** — see [docs/PLAN_COVERAGE.md](./docs/PLAN_COVERAGE.md) for the complete architecture, math, CLI contract, `coverage.spec.v0` schema, `coverage.report.v0` output contract, and end-to-end worked examples.

---

## Why `coverage` exists

An answer can be 100% grounded in authentic source documents (`verify ground`), pass every row constraint (`verify run`), have exact arithmetic, and still be **epistemically indefensible**:

- Summing `$310M` of observed pari passu CMBS notes across three trusts does not establish a whole-loan balance when the prospectus annex declares a `$450M` whole loan (known missing non-trust pieces).
- Computing a weighted market average DSCR from `3` observed loans out of `300` — or `40` loans where one trophy asset is `82%` of the weight, or `12` rows that trace back to `2` upstream filings — does not support a market-level conclusion.
- Observing `47` funds without recording whether `"47"` came from one vendor roster, reconciled across multiple registries, or left `3` un-canonicalized records unresolved hides the boundary of what is actually known.

`coverage` turns population completeness and statistical sufficiency into a **deterministic, inspectable, content-addressed spine artifact** that emits discrete `policy_signals` bands directly into [`assess`](https://github.com/cmdrvl/assess).

---

## Where `coverage` fits in the CMD+RVL spine

Each spine primitive answers one narrow, non-overlapping question:

```text
canon     -> Identity         (which records refer to the same entity?)
verify    -> Grounding/Rules  (do declared constraints and source citations hold?)
decoding  -> Corroboration    (do agreeing sources have independent ancestry?)
coverage  -> Sufficiency      (k/N, $obs/$declared, n_eff, n_indep, stratum balance?)
assess    -> Policy Gate      (PROCEED / PROCEED_WITH_RISK / ESCALATE / BLOCK)
pack      -> Sealed Receipt   (tamper-evident bundle of the full chain)
```

- Upstream: [`canon`](https://github.com/cmdrvl/canon) normalizes entity keys and explicitly marks unresolved identities so `coverage` can compute exact overlap plus honest coverage intervals (`[confirmed, upper_bound]`) rather than collapsing on alias mismatches. [`decoding`](https://github.com/cmdrvl/decoding) supplies claim ancestry (`origin_source_ids`) so `coverage` computes ancestry-adjusted independent sample size (`n_indep`).
- Downstream: [`assess`](https://github.com/cmdrvl/assess) stays a pure exact-equality policy router — it consumes `coverage`'s categorical `policy_signals` bands alongside `verify` and `decoding` without embedding SQL or statistical math in policy files.

---

## Documentation

- [Design Specification (`docs/PLAN_COVERAGE.md`)](./docs/PLAN_COVERAGE.md) — core doctrine, denominator modes (roster, mass/aggregate, unknown universe), statistical adequacy metrics, CLI surface, `coverage.spec.v0` & `coverage.report.v0` contracts, refusal taxonomy, and worked examples (CMBS pari passu, thin market average, concentrated/shared-origin sample, and multi-source plural universe with `canon`).

## License

MIT — see [LICENSE](./LICENSE).
