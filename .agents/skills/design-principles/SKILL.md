---
name: design-principles
description: Translate spoken rules into the machine-checkable trio .t3/principles.md, .t3/arch-rules.toml and .t3-risk.json, with regression guards for every failure. Use when adding a redline, a layering constraint, or a size limit.
---

# design-principles · Principles into machine checks

## Goal

A spoken rule is not a rule. Every principle here must land as
"one sentence in prose, one machine-checkable rule, one runnable
assertion", otherwise the next change silently drifts away from it.
The trio has a fixed division of labour; do not mix the roles.

## Division of labour

| File | Holds | Never holds |
|---|---|---|
| `.t3/principles.md` | Non-negotiable laws, read by humans | Globs, thresholds, commands |
| `.t3/arch-rules.toml` | Layering and dependency rules in the real `ArchRuleSet` schema | Redline handling, gate commands |
| `.t3-risk.json` | Redline paths, acceptance tests, gate wiring | Architecture rationale |

Change one rule and update every file that mirrors it in the same
change; prose only, with no machine-check update, counts as unfinished.

## Translation flow (spoken rule to check)

1. Verify against the true source first: workspace manifests, crate
   sources and toolchain file. On conflict, current source wins and
   the prose gives way.
2. Rewrite the rule as a decidable statement: subject, must or
   must-not, threshold or allowlist, and where work stops on violation.
   "Keep it fast" is not decidable; "P95 at or below 7.5 ms" is.
3. Land the machine check: dependency and layering rules go to
   `.t3/arch-rules.toml`; high-risk paths go to `.t3-risk.json`;
   numeric limits go to `.t3/goals.json` with their baseline.
4. Attach an assertion: a test, a counter, or a command whose output
   line proves the rule. No assertion means the rule is decoration.
5. Guard against quiet relaxation: raising a limit or deleting a
   redline needs explicit approval, a baseline update, and a recorded
   reason in the same change. Reviewers scan diffs for silent raises.

## Failure feedback becomes a permanent guard

- Every incident or rejected review is classified exactly once:
  rule missing, rule not machine-checkable, or check not run.
- Closure means one new machine rule plus one regression assertion.
  A postmortem alone does not close the item.
- Guards only grow. Relaxing one follows step 5 above and keeps the
  old value visible in the change description.
- Write guards at class level (a path class, a dependency class, a
  size class), not as a narrow entry matching only this incident's
  file name. The point is preventing recurrence of the class.

## Redlines

- Never write private paths, personal addresses, secrets, or chat
  transcripts into any rule file; examples use minimal fictions.
- Never invent a limit and present it as pre-existing. New rules cite
  their source; sourceless numbers go back for a decision first.
- Redline paths named in `.t3-risk.json` change only behind their
  acceptance tests, never by auto-merge or silent edit.
