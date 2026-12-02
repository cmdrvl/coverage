# AGENTS.md - coverage

> Repo-specific guidelines. Inherits shared rules from [`../AGENTS.md`](../AGENTS.md).

---

## Quick Reference

```bash
# Find and claim work
br ready --limit 0 --json
br show <id> --json
br update <id> --status in_progress --json

# Verify changes
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test

# Agent discovery surfaces
coverage capabilities --json
coverage robot-docs guide
coverage doctor triage --json
coverage doctor --fix  # exits 2 with read-only alternatives
```

Do not bump `Cargo.toml` for normal work. A push to `main` that changes `Cargo.toml` triggers the release and Homebrew tap workflow; releases are cut only when the operator asks. Any dependency change touches `Cargo.toml` too, so say so before pushing one. Keep `operator.json` `tool_version` equal to the Cargo version (a test enforces it).

---

## coverage - What This Project Does

`coverage` reports how much of a claimed population a set of observed records represents, and whether that is enough for the claim being made. `verify` can pass every row and `decoding` can corroborate every claim while the answer still rests on 3 loans out of 300. `coverage` measures that and emits bands for `assess`.

Position in the stack:

```text
canon (identity) -> lock (pin bytes) -> verify / decoding (are the rows right?)
                                              |
                                              v
                    coverage (are there enough rows, of the right population?)
                                              |
                                              v
                                 assess (policy gate) -> pack (seal)
```

### What coverage Owns

- Roster coverage: matched, missing and extra entities against each bound universe, with a confirmed-to-upper-bound interval when canon left records unresolved.
- Agreement between several universes (pairwise Jaccard).
- Mass coverage: observed weight against a declared total, the gap, and over-coverage.
- Field completeness by count and by mass.
- Sample shape: `n`, Kish `n_eff`, `n_indep` (origin connected components), top-1 and top-3 weight share.
- Stratum coverage against a roster.
- The `coverage.report.v0` report and its six `policy_signals` bands.
- Typed refusals, witness records for its own runs, and the read-only agent discovery surfaces.

### What coverage Does Not Own

- Identity. Keys are compared byte for byte; `canon` resolves them first.
- Row rules and source grounding (`verify`), corroboration (`decoding`), the decision (`assess`).
- Imputation, extrapolation, confidence intervals or any estimate of the missing part.
- Fetching. No network access, no model calls.

### Source of Truth

- **Spec:** [`docs/PLAN_COVERAGE.md`](./docs/PLAN_COVERAGE.md). Parts I and II are the design. Part III lists what v0 implements, what it does not, and the decisions that settle points the design left open.
- **Report schema:** [`docs/coverage.report.v0.schema.json`](./docs/coverage.report.v0.schema.json), compiled into `--schema`. Tests validate real output against it.
- **Spec-file schema:** [`docs/coverage.spec.v0.schema.json`](./docs/coverage.spec.v0.schema.json), compiled into `--input-schema`.
- **Machine contract:** [`operator.json`](./operator.json), compiled into `--describe`.
- **User docs:** [`README.md`](./README.md).

Do not invent behavior that is not in the spec. Where the spec is silent or contradicts itself, file a bead and get a ruling, then change the spec (Part III) and the code in the same unit of work. Do not edit the spec to match an implementation shortcut.

---

## Core Behavior

- Every run emits exactly one outcome: `ADEQUATE` (exit 0), `PARTIAL` or `INADEQUATE` (exit 1), or `REFUSAL` (exit 2).
- Same input bytes and flags produce byte-identical output. No clocks, randomness, hash-map iteration order or locale in the report. Row order never changes a metric.
- No denominator means `UNKNOWN_UNIVERSE`. Never assume 100%.
- Masses and thresholds are exact decimals. Bands are decided on exact ratios; only the printed ratio is rounded. No floats on a decision path.
- One row per entity. A repeated key refuses; it is not deduplicated.
- Refuse with a typed `E_UPPERCASE` code and a hint instead of skipping rows, imputing or guessing.
- A band with nothing to evaluate is `NOT_APPLICABLE` or `NOT_EVALUATED`, never the passing value.
- Band names, field names and field order are the public contract `assess` policies match on. Renaming one is a breaking change.

### Output routing

- **Human (default):** verdicts go to stdout; `REFUSAL` goes to stderr.
- **`--json`:** exactly one JSON object on one line on stdout for all outcomes; stderr is for process-level failures only.
- **`--out PATH`:** the report goes to the file and stdout stays empty.
- Discovery and doctor surfaces are read-only. They must not read data files, write the ledger or touch the network. `doctor` exits 0 or 1, never 2.

---

## Project Structure

| Path | Purpose |
|------|---------|
| `src/lib.rs` | Library root and re-exports |
| `src/spec.rs` | `coverage.spec.v0` parsing and validation |
| `src/decimal.rs` | Number parsing, exact `Ratio`, Kish `n_eff` and top-k shares |
| `src/engine.rs` | `evaluate`: keys, rosters, mass, completeness, sample, strata, bands, outcome |
| `src/report.rs` | `coverage.report.v0` types and the band vocabularies |
| `src/refusal.rs` | Refusal codes. The only file that may hold `"E_..."` code literals |
| `src/cli/input.rs` | Reading tables, the declared total, lockfile checks |
| `src/cli/` | Args, dispatch, human output, witness, doctor, the robot-docs guide |
| `src/main.rs` | Entry point |
| `tests/cli.rs` | Binary tests, each in a scratch `HOME` and ledger. The first tests are the spec's worked examples |
| `tests/invariants.rs` | Property tests on generated tables |
| `tests/golden_rules.rs` | The shared spine-rules suite |
| `tests/fixtures/` | Example specs, a small observed file, and an `assess` policy that routes on the bands |
| `rules/`, `sgconfig.yml` | ast-grep rules shared with the other spine tools |
| `operator.json` | Machine-readable operator contract |

---

## Architecture Constraints

- `engine::evaluate` takes in-memory tables and has no filesystem, clock or environment access. Anything that touches files, env vars or time belongs in `src/cli/`.
- `#![forbid(unsafe_code)]`. No network, no LLM.
- Shared behavior comes from the shared crates. Do not reimplement it here:
  - `cmdrvl-core`: hashing, `lock.v0` parsing and member verification, the refusal envelope, sorted compact JSON, `ExactDecimal`.
  - `cmdrvl-tabular`: every table read (CSV, TSV, JSONL, Parquet, XLSX).
- No `HashMap` on an output path. Use `BTreeMap`, structs and vectors.

---

## Toolchain

- **Language:** Rust, stable
- **Package manager:** Cargo only
- **Edition:** Rust 2024
- **Unsafe code:** forbidden

| Crate | Purpose |
|-------|---------|
| `cmdrvl-core` | Hashing, lockfiles, refusal envelope, canonical JSON, exact decimals |
| `cmdrvl-tabular` | Table readers |
| `num-bigint` | Exact ratios and the Kish sum of squares |
| `serde` / `serde_json` / `serde_yaml` | Report, witness and spec |
| `clap` | CLI parsing |
| `proptest`, `jsonschema`, `spine-rules`, `tempfile` | Tests only |

The git dependencies are pinned by `rev`. Release profile, matching the other spine tools: `opt-level = "z"`, `lto = true`, `codegen-units = 1`, `panic = "abort"`, `strip = true`.

---

## Tests

The worked examples in Part II of the spec are the acceptance bar. Each is a test in `tests/cli.rs` whose expected figures were worked out by hand.

| Change area | Useful command |
|-------------|----------------|
| Number handling, spec parsing | `cargo test --lib` |
| Metrics, bands, outcome | `cargo test --test cli` and `cargo test --test invariants` |
| CLI flags, exits, output routing, witness, locks | `cargo test --test cli` |
| Operator contract, doctor shape, refusal codes | `cargo test --test golden_rules` |

Rules:

- Tests must not touch the real `~/.cmdrvl`. Use the `Sandbox` helper in `tests/cli.rs`, and always pass `--no-witness` when running the binary by hand. `tests/golden_rules.rs` leaves `fixture_success_args` unset for this reason; do not set it.
- Expected figures are computed by hand from the inputs, with the arithmetic in a comment. Never paste them from the tool's output.
- A test that has never failed proves little. When you add a rule, break the code on purpose once and confirm a test catches it.
- Expected values change only when the spec changes, never to turn a failing run green.
- A new refusal code needs a case in `every_refusal_code_is_reachable_and_typed`, an entry in `operator.json` and a line in `src/cli/robot_docs.md`; tests fail until all three agree.

Before committing changed code, run UBS on the changed files.

---

## CI and Release

| Workflow | Trigger | Purpose |
|----------|---------|---------|
| `.github/workflows/ci.yml` | PR, push to `main`, published release | fmt, clippy, test; a three-OS release build on published releases only |
| `.github/workflows/release.yml` | Manual dispatch or push to `main` affecting `Cargo.toml` | Builds archives for five targets, signs checksums, publishes the release, updates the Homebrew tap |

Release constraints:

- Do not change the `Cargo.toml` version unless the operator asks. Bump `operator.json` `tool_version` in the same commit.
- `Cargo.lock` is committed; release builds use `--locked`.
- The Homebrew job needs the repo secret `HOMEBREW_TAP_TOKEN`.

---

## Beads Workflow

Beads is the source of truth for task state. It never runs git commands.

```bash
br ready --limit 0 --json
br show <id> --json
br update <id> --status in_progress --json
br comments add <id> "status or evidence note"
br close <id> --reason "Completed: <tests/evidence>"
br sync --flush-only
```

Rules:

- Run `br` from inside this repo. Do not point `--db` at it from another directory.
- Use JSON output for agent-readable commands. `--limit 0` avoids silent truncation at 20 items.
- Claim a bead with `--status in_progress` before editing.
- Close with cited evidence: test names and commit SHA.
- After `br sync --flush-only`, stage `.beads/` yourself.

Use `bv` only with robot flags (`bv --robot-next`, `bv --robot-triage`, `bv --robot-plan`). Bare `bv` opens a TUI.

---

## Agent Coordination

For multi-agent sessions in this repo:

- Register in Agent Mail for this repository.
- Reserve only the exact files you will edit.
- Use the bead ID as the Mail `thread_id`, subject prefix and reservation reason.
- Release reservations when done.

Never stash, revert, delete or overwrite another agent's work. Treat unexpected changes as concurrent work and leave unrelated dirty files alone.

---

## Session Completion

1. Confirm the work matches `docs/PLAN_COVERAGE.md`, and that Part III is current.
2. Run the quality gate (fmt, clippy, test).
3. Run `ubs` on changed files.
4. Close finished beads with evidence, or leave them open with a comment saying what remains.
5. `br sync --flush-only`.
6. Commit and push:
   ```bash
   git add .beads/ <changed-files>
   git commit -m "<type>: <summary> (<bead-id>)"
   git pull --rebase
   git push origin main
   ```
7. Confirm `git status` is up to date with `origin/main`.

This repo has `main` only. There is no `master` mirror.
