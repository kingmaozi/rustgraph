---
name: empirical-research
description: Evidence-chain research with the code graph and contrast profiles - architecture levers before details, full unfiltered samples, line-by-line source verification. Use for root-cause work, option selection, and impact assessment.
---

# empirical-research · Evidence-chain empirical work

## Tool order: levers first, details second

1. Start with the code graph: context packs for orientation, then
   callers, callees, impact and blast-radius queries for the exact
   chain. Direct file reads alone are for single-file micro changes.
2. Wide intent hunts and multi-file blueprints go to a read-only
   exploration pass first; every claim is then re-checked against
   the opened source text before it counts as a finding.
3. A search hit is only a lead. Nothing is a conclusion until the
   implementation or test text was opened and read line by line;
   unread areas are reported as unverified, never filled in.

## Contrast template (four cells, no closure without all four)

| Cell | Content |
|---|---|
| Hypothesis | One falsifiable statement: changing X moves metric Y from a to b |
| Contrast | At least two candidates (baseline plus variant), same data, same method |
| Evidence | `file:line`, command output, counts or test names, numbered |
| Judgement | Which candidate wins, why, and what surprised us |

Compare architecture levers first (layering, boundaries, budget
caps, migration surface). Until the lever question is settled,
detail-level tuning and line-by-line contests are out of scope.

## Fixed budget box and read-only evaluation set

- Fix the box before opening: time and round limits, how many
  parallel explorations, which query surfaces are in play. Over the
  box means stop and report the gap, not spend until it passes.
- Freeze the evaluation set read-only at the start. Never edit it
  mid-study, never delete failing cases to buy a pass; a changed set
  is a new study with the difference recorded.
- State the boundary of every conclusion: repository, version, and
  fixture class. Single-point evidence stays labelled single-point.

## Against local optima and overfitting

- Pair every proxy metric with a counter-metric in the same table
  (for example speed beside memory, or savings beside precision), so
  a proxy win cannot hide a real loss.
- Tune parameters only on historical incidents and existing gates,
  freeze them, then run the evaluation set once. Changing a
  threshold mid-run restarts the whole run and leaves a trace.
- Keep the rejected candidates' evidence rows. On review, answer per
  numbered item (confirmed with `file:line`, or refuted with
  `file:line`); never silently drop inconvenient rows.

## Closure

- Order conclusions by evidence number, judgement first, then the
  chain. Length serves the question; tool output is not padded.
- A finding that produces a new constraint is landed through the
  `design-principles` skill as a machine rule; prose alone is not
  a landing.
