---
name: project-goals
description: Maintain .t3/goals.json with three tiers of quantified dimensions and milestones, verified only by raw reproducible measurements. Use when setting targets, refreshing baselines, or judging whether a round may pass.
---

# project-goals · Quantified goals and honest verification

## Structure of .t3/goals.json

- Frozen shape: `schemaVersion: 1`, `project`, `phase`,
  `baselineVersion`, `fixtures`, `readonlyBaseline`, `dimensions`,
  `milestones`. Adding a field is a reviewed decision, never silent.
- Every dimension carries `id`, `tier`, `direction`, `debtEligible`,
  plus `baseline`, `target`, `unit` and a public note. Efficiency
  dimensions also carry `maxDebtPct`.
- Three tiers, three tolerances:
  - `hard_redline` (`debtEligible: false`): zero tolerance. Exact
    locks stay exact; any regression fails the round outright.
  - `intelligence_core` (`debtEligible: false`): accuracy and token
    saving; no debt instrument exists for these dimensions.
  - `efficiency` (`debtEligible: true`, `maxDebtPct: 3`): latency and
    size where a bounded, explicitly opened debt may be recorded.
- Public fixtures only: `small_rust`, `large_linked_wt`,
  `large_polyglot`. Results are always reported per fixture.

## Baseline discipline

- `readonlyBaseline` holds only read-only quantities that one
  reproducible command can re-derive (version locks, tool count,
  ratios). Unmeasurable numbers are recorded as gaps, never estimated.
- Changing a baseline is a three-step change in one unit: capture the
  measurement command and its raw output, update `goals.json`, then
  sync the matching limit in `.t3/principles.md` or
  `.t3/arch-rules.toml`. Updating one place alone is rejected.
- Milestone `passes` starts `false` and flips only with the real
  output of its own `verify` command attached. No bulk ticking, no
  ticking from memory.

## Honest measurement rules

- Report full unfiltered samples: `n`, P50, P95 by nearest-rank,
  min, max, plus the exact command. Slow samples are evidence, not
  waste to be trimmed.
- Wall-clock latency includes the operating-system process launch
  floor. Never subtract that constant to claim a lower number, and
  never move write-path cost into a read-only first query.
- A unit test or a mock run never stands in for a benchmark result.
  If the real fixture was not run, the dimension is reported as not
  measured, not as passed.

## Judging a round

- Hard redline or intelligence dimension regressed: round failed,
  regardless of efficiency wins. No averaging across tiers.
- Efficiency debt opens only explicitly, only within `maxDebtPct`,
  and blocks release until repaid; consecutive debt rounds are refused.
- Publish the dimension-by-dimension table with the raw commands so
  any reader can re-run the same judgement independently.
