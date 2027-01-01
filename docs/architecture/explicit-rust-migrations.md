# Keeping Explicit Rust fixes fixed

Research proposal, 1 January 2027. This describes changes to consider. The
[current commands](../../tools/explicit-rust/migration-collector/BATCHES.md)
and [writing guide](../../tools/explicit-rust/README.md#writing-explicit-rust)
remain in effect.

**Make it impossible for one removed warning to pay for a new one.**
Then organize cleanup around decisions that have an owner and an observable
result. An agent should be able to finish one such change without inheriting
the whole package's backlog.

## What the repository shows

Cargo reported 567 root workspace members in this checkout. Saved local
reports illustrate three separate problems. They cover different scopes and
rule versions and do not estimate the current workspace total.

| Observation | Consequence |
| --- | --- |
| In 4 of 20 comparable steps the total fell while at least one rule count rose. One step went from 87,231 to 87,040 while EXPLICIT075 rose from 393 to 397. | A lower total can hide new work. Even per-rule totals miss a violation removed in one function and introduced in another. |
| Two compositor reports gave the same test a complexity of 9. Its source fingerprint changed. The current comparison treats it as new. | Applying the existing comparison blindly to every batch would reject useful edits. |
| A two-package compositor audit found 3,055 sites, 139 marked automatic. EXPLICIT007 and 019 accounted for 2,341 sites. One generic EXPLICIT019 help message covered 1,606 of them. A separate 459-package audit found 5,366 EXPLICIT113 sites among 5,671 findings. | Choose work by subsystem and decision. The most useful intervention differs sharply across these samples. |

For the first row, follow adjacent **accepted** entries in each saved
`target/explicit-batch/run-*/progress.json` and compare their numbered
`batch-*/coverage.json` reports. Require complete captures and matching
package lists and rule sets. This excludes the first batch of each run.
It measures changes in diagnostics, not the cause, author or defect rate.
The example is run `1797624111462618982-468681`, batches 1 and 2. The
compositor reports are `1798810573625741932-15` and
`1798810601834101127-15`. The test is
`short_second_read_invalidates_the_partial_frame_until_full_recovery`.
The 459-package run is `1798481078125040070-19`. These local caches can
expire. Preserve small synthetic examples of the failures as runner tests.

## 1. Use one acceptance decision everywhere

The [batch runner](../../tools/explicit-rust/migration-collector/src/bin/batch.rs)
already compiles, recaptures, restores and subdivides unsuccessful batches.
It accepts a verified batch when the total falls. Its separate audit path
uses [site matching](../../tools/explicit-rust/migration-collector/src/batch.rs)
based on rule, file, message and trimmed source lines. The `fix-all` action
can succeed with manual findings outstanding and skips final tests and Clippy
by default. Keep that status distinct from a change ready to integrate.

Give the fixer, the agent and the integration check the same Rust comparison
function. Return added, worsened, unchanged, improved, resolved and ambiguous
sites, plus missing coverage. Show the actionable differences first.

* **Ordinary changes** must introduce no new or worse findings and pass
  their required tests and boundary checks. A clean package stays clean.
  New packages start with zero inherited findings.
* **Cleanup** must also resolve a named target or improve its measured
  excess. Compare automatic batches to their immediate parent. Compare
  the final candidate to the latest integrated base again. An intermediate
  edit can be incomplete inside an isolated change. Validate related edits
  together before accepting them. Split a failed automatic batch using the
  existing retry logic. Set aside persistent conflicts with their evidence.
* **Policy changes** need a separate review. Compare old and proposed
  rules on the same base to expose added coverage and lost diagnostics.
  Then measure base and candidate with identical proposed rules. Track the
  newly discovered backlog separately. Keep positive and negative compiler
  fixtures, including ones for interactions with other rules.

### Recognize a finding across edits

Keep the current occurrence counts. Add the enclosing Rust item, including
its module and implementing type or trait, and a stable diagnostic kind.
For local expressions, match within that item using the source anchor and
diff mapping. Treat ambiguous moves as needing review. Never transfer an
allowance just because two functions contain the same expression.

For [EXPLICIT113](../../tools/explicit-rust/explicit113_function_size/src/lib.rs),
record complexity and parameter count as separate numeric observations
on the item. Keep the score out of its identity. For example, 9 to 8 is
progress, 9 to 9 is unchanged, 9 to 10 is worse, and 6 to 7 is new.
Extracting a helper with complexity 8 creates a new finding even if the
original function now passes. A lower score still needs a meaningful
abstraction. A helper named after a line range offers little evidence.

Record which package, target and feature profile observed each site before
deduplicating it for display. Verify expected coverage separately from
diagnostic counts. Reject incomplete builds, stale inputs and silent scope
reductions. Keep the rules, toolchain, configuration and source revision
with each report. A missing target cannot look like a fixed target.

## 2. Make the fast check the normal way to work

The [CI description](../../tools/explicit-rust/README.md#ci) still refers to
the Rust checks workflow removed in commit `7599c4f0`. The checked-in
[release workflow](../../.github/workflows/console-release.yml) handles tags
and manual dispatch. The [comparison driver](../../crates/console-development-tasks/examples/explicit-ci.rs)
still exists. It discovers changes between a base commit and HEAD, so an
agent using it before committing can miss its entire edit.

1. **During editing**, include staged, unstaged, deleted and new untracked
   inputs. Start from the agent's actual starting snapshot, keeping unrelated
   local changes distinct. Give immediate feedback on the owning packages.
   Cancel obsolete runs and label the result with the snapshot it checked.
2. **Before integration**, enforce the check independently on the combined
   tree. Reuse [dependency reachability](../../crates/console-development-tasks/src/reached.rs)
   from `cargo x ready` for affected callers, tests and repository readers.
   Preserve the audit driver's handling of generated sources and owned forks.
   Use both dependency graphs for removals. Expand to the full relevant
   matrix for shared policy changes or uncertain impact. This can run on a
   local integration machine if hosted CI was deliberately retired. A hook
   gives fast feedback. The integration step decides what can land.
3. **Check coverage periodically** against the full [audit matrix](../../tools/explicit-rust/migration-collector/BATCHES.md#merge-audit)
   and separately provision shipped standalone workspaces. Reconcile misses
   with the focused selection and add a selection test for each gap. Cache
   reviewed base reports by revision and build inputs. Rerun affected checks
   when the candidate changes. Never refresh the reference from a failing patch.

Until that exists, use `just explicit-gate --package PACKAGE` before editing,
retain its completed `remaining.json`, then use the same scope with
`--baseline PATH/TO/remaining.json`. Repeat `--package` for affected callers.
Exit 2 on the initial inventory means findings remain. Exit 1 means the run
failed. Inspect apparent changes to whole-function findings manually.
Run affected tests and Clippy separately. A selected-rule preview is useful
for diagnosis and insufficient for acceptance.

## 3. Give an agent a decision it can verify

Extend the existing [review patterns and similar-functions collector](../../tools/explicit-rust/migration-collector/BATCHES.md#find-repeated-functions-and-decisions)
to group by owner, operation, caller and relevant rules. Use similarity to
find candidates. Confirm shared semantics before extracting any common code.
For example, separate a predicate required by a library callback, a keyed
lookup, and a policy decision that discards state. A generic instruction
to introduce an enum gives poor guidance for all three.

For each group, show one short task with the entry point, owner, callers,
applicable rule interactions, an approved example, a counterexample and
the tests that distinguish them. Link to [runnable solutions](../../crates/console-development-tasks/src/solutions.rs)
and [decision guidance](../../tools/explicit-rust/README.md#reviewing-a-decision).
Keep AGENTS.md as an index. Generate facts from code and manifests. Write
down only the decisions that cannot be recovered from them.

Use the same material **before writing new code**. For a service handler,
surface the existing machine, allowed effects and a tested cancellation
example as soon as the agent selects the package. For a new translation,
surface the owning vocabulary and schema. When several callers repeatedly
make the same mistake, give the owner a typed operation that performs the
decision once. Each caller then has less policy to get wrong.

### Worked example from the compositor

The reported closure in [SparePixels::take](../../crates/console-compositor-buffers/src/lib.rs)
triggers EXPLICIT007 and 019. [attached_pixels](../../crates/console-compositor-wayland-desktop/src/desktop.rs)
uses its answer to decide whether to reuse or copy a frame.

| Starting state and request | Result and state after the call |
| --- | --- |
| No spare | Return no frame and keep the slot empty. |
| Different device, inode, size or format | Return no frame and retain the original spare and its pin. |
| Matching sealed source | Transfer the original frame exactly once and empty the slot. |

Keep identity and layout eligibility with the sealed source and the transfer
with the slot owner. Preserve the public result if the caller only needs a
frame or absence. An unconditional take followed by filtering can discard
the spare on a miss. A wrapper around a boolean hides the same decision.
The existing test `only_the_same_immutable_pixels_and_layout_can_reuse_a_snapshot`
already checks misses followed by reuse of the original allocation. Add a
second take after the hit to check single consumption. Verify a deliberately
wrong consume-on-miss implementation fails the test in isolation.

An agent task for this case could read as follows.

> Resolve EXPLICIT007 and 019 in `SparePixels::take`. Trace the caller
> `attached_pixels` first. Preserve the three rows above and the existing
> allocation. Add the repeat-hit assertion before the refactor. Keep the
> public API and host grants unchanged. Run the buffer test and audit both
> compositor packages against their starting inventory with all rules.
> Report the resolved sites, any new or worsened sites, and the test that
> would catch loss of the spare on a miss. If the contract cannot be kept,
> identify the conflicting requirement and the smallest decision needed.

For an [EXPLICIT105](../../tools/explicit-rust/README.md#state-machines-and-effects)
blocking call, the evidence is different. Identify who owns the request,
what capacity it reserves and when the driver can act. Exercise refusal,
cancellation, expiry, revocation, provider failure, recovery and a late reply
after replacement. Assert state, emitted effects and outstanding charges.
Moving the wait to an unbounded worker can silence the warning and violate
the [service guarantees](../../os_contracts.md#guarantees-for-every-transition).

## 4. Keep one design across many crates

* **Enforce the choices already made.** Use [package responsibilities](../../crates/console-development-architecture/tests/dependencies/homes.json),
  [facade and ownership tests](../../crates/console-development-architecture/tests/dependencies/responsibilities.rs),
  [host declarations](../../crates/console-development-architecture/HOST_SERVICES.md)
  and [effect contracts](effect-contracts.md). Generate a concise view of
  changed dependencies, public types, capabilities and providers. Run shared
  contract tests against each applicable provider. Give new crates a template
  with a declared responsibility, minimal host access and the right test entry points.
* **Review changes to the rules of the system.** A new privileged dependency,
  changed failure policy, new shared abstraction, widened grant or exception
  needs an explicit decision from the responsible maintainer. Record the
  alternatives, deciding invariant and executable example once. Flag added
  suppressions, disabled targets, weaker tests and baseline edits independently.
  Keep legitimate exceptions narrow, justified and checked for staleness.
  Apply the [kernel laws](../../os_design.md#kernel-security-laws) throughout.
* **Migrate one family at a time.** Fix the shared API or generator first.
  Review a representative change and a case where that solution would be
  wrong. Then distribute independent callers, with one writer per shared
  owner. Check EXPLICIT007, 019, 110 and 113 together while shaping the
  decision, then run all rules. Stop repeated retries when the same conflict
  returns. Resolve the ownership question or improve the rule before scaling.

## 5. Pilot and measure

First replay the saved counterexamples and synthetic cases in report-only
mode. Include equal totals with a moved violation, duplicate expressions,
an unchanged score after a body edit, a missing feature build, a weakened
test and a new `allow`. Promote reliable comparisons to blocking checks.
Keep unresolved matches visible for review.

Apply the same discipline to each new lint. Test a valid case, a violation
and its preferred repair against the full suite. Require the repair to pass
without new diagnostics. If a valid repair is repeatedly rejected by another
rule, review the pair together and publish one passing example. This catches
conflicting guidance before hundreds of callers inherit it.

Next pilot the compositor example and one delayed effect. Compare the
current workflow with the focused task on the same starting revisions.
Repeat across agent runs. Hold back independent tests and include tasks
where the correct response is to leave a valid boundary intact. Measure
first-pass acceptance, new findings by rule pair, time to feedback, review
minutes per accepted change, exceptions and follow-up corrections. Track
the fraction of expected builds completed. Promote a pattern only when it
saves review effort without losing behavior or coverage.

## Reusing Orbit OS

The shortest integration runs Orbit's comparison on Console's existing
reports. It needs no second build of the code being checked. For ongoing
use, keep Console's compiler measurements and integration decision available
from Rust alone. Orbit can run the same command and test the same examples.

### What worked on the saved runs

I loaded the sibling checkout's existing development builds directly, with
no Mix task or baseline writes. Grouping each report by rule and file and
calling `OrbitQuality.Baseline.grown/2` found growth in **5 of the 20**
comparisons above. The fifth case was run `1797632391940810876-741199`,
batches 1 and 2. EXPLICIT013 fell from 891 to 29 across the selection.
All 29 remaining findings appeared in three files that had zero before.
This is the extra information lost even by a separate total for every rule.

For the compositor test I supplied the two EXPLICIT113 scores to
`OrbitSyntax.assess_score/1`. Its verdict for 9 to 9 was `:within` despite
the anchor change. With the same starting score, 10 exceeded the ceiling,
8 tightened it, and `Orbit.Credo.Baseline.tighten/2` removed the allowance
at 6. Tightening alone cannot reject growth. Run the assessment first.

### Try the read-only comparison

From the Console root, set `before` and `after` to two completed batch
directories. This example calls the compiled Orbit module using Elixir 1.20.
It exits 2 for growth, 1 for a failed comparison and 0 for no growth.
It only checks counts. Replacing a finding with another under the same
rule in the same file can still pass. It also assumes both captures used
the same lint implementations and target matrix.

```sh
run=target/explicit-batch/run-1797632391940810876-741199
before="$run/batch-0001"
after="$run/batch-0002"
elixir -pa ../orbit-os/_build/dev/lib/orbit_quality/ebin -e '
  read = fn dir, file -> Path.join(dir, file) |> File.read!() |> JSON.decode!() end
  [base, candidate] = Enum.map(System.argv(), fn dir ->
    %{"complete" => true, "packages" => packages, "libraries" => rules,
      "lint_settings" => settings} = read.(dir, "capture.json")
    %{"rules" => ^rules, "lint_settings" => ^settings,
      "total" => total, "findings" => sites} = read.(dir, "remaining.json")
    true = length(sites) == total
    counts = Enum.frequencies_by(sites, fn %{"file" => f, "rule" => r} -> {r, f} end)
    {{packages, rules, settings}, counts}
  end)
  {scope, old} = base
  {other_scope, current} = candidate
  if scope != other_scope, do: raise("Different packages, rules or lint settings")
  growth = OrbitQuality.Baseline.grown(%{by_file: current}, old)
  Enum.each(growth, fn {{rule, file}, a, b} ->
    IO.puts("#{rule} #{file}  #{a} -> #{b}")
  end)
  if growth != [], do: System.halt(2)
' -- "$before" "$after"
```

### Where to connect the two projects

Paths in the table are relative to the Orbit checkout inspected at
`b2c65bdf4` with local edits.

| Orbit entry point | How to use it |
| --- | --- |
| `apps/orbit_quality/lib/orbit_quality/baseline.ex` | Use the comparison above for replay and for coarse architecture budgets such as violations by owning subsystem. A missing allowance means zero. |
| `apps/orbit_syntax/lib/orbit_syntax/functions.ex` and `apps/orbit_credo/lib/orbit/credo/baseline.ex` | Share score and tightening cases for EXPLICIT113. Keep Rust item identity independent of arity so improving a parameter count does not rename the item. Preserve unmeasured scopes and retire only verified removals. |
| `packages/orbit-lint/oxlint/baseline.ts` | Reuse its cases for duplicate findings and obsolete allowances. Console already consumes allowances one at a time in `batch::regressions`. Keep that stronger check for individual expressions. |
| `apps/orbit_quality/lib/orbit_quality/prepush.ex` | An optional Orbit step can call a Console verifier through `program!/4` with an explicit working directory. Start with `:always`. A cache keyed only on Orbit files cannot certify a Console checkout. |
| `apps/orbit_syntax/native/rust` | This Dylint pass can provide resolved call targets, types and spans for agent context. It shares the nightly pin. Pilot it separately on a small scope before paying the cost of full syntax trees. |

`mix quality.ratchet` builds an Orbit graph and requires exactly five
measurement groups. Its `--output` exports measurements. It has no import
option for Console reports. Its save path requires Orbit's own clean commit
and pass note. Also, `native.lint` hands EXPLICIT019 to Credo. Reusing that
task wholesale would change Console's checks.

**First implementation.** Expose one Rust comparison for saved reports and
live batches. Supply structured item IDs, metric kinds and scores from
EXPLICIT113. Compare other findings with the existing site matcher. Run
the Orbit functions above against the same small fixtures to check agreement.
If both projects need a single implementation, put the comparison behind a
versioned Rust JSON command that Orbit can call. Keep report collection,
certification and baseline ownership in each repository. Orbit already pins
the Explicit Rust suite in `crates/Cargo.toml`, so this direction avoids a
required dependency from Console back to Orbit.

## Research behind the proposal

* [Google's static analysis experience](https://abseil.io/resources/swe-book/html/ch20.html)
  treats confusing or unhelpful warnings as a quality problem. [SonarQube's issue tracking](https://docs.sonarsource.com/sonarqube-community-build/user-guide/issues/solution-overview)
  illustrates matching across revisions. Metric-aware matching above is a Console proposal.
* [Google's AI migrations](https://research.google/blog/accelerating-code-migrations-with-ai/)
  use related files and migration-specific validation. [Google's large-scale changes](https://abseil.io/resources/swe-book/html/ch22.html)
  describe splitting work and sharing test runs.
* [OpenAI's agent engineering report](https://openai.com/index/harness-engineering/)
  describes structural checks and targeted remediation in diagnostics.
  [A study of repository instructions](https://arxiv.org/abs/2602.11988)
  found that extra context did not generally improve success on its tasks.
  Test the effect on this repository.
* [Uber's agent cleanup workflow](https://www.uber.com/ci/en/blog/ai-code-cleanup/)
  checks for failure modes that survive passing CI, including lost tests.
  [Anthropic's evaluation guide](https://www.anthropic.com/research/demystifying-evals-for-ai-agents)
  explains outcome grading and regression suites.
* [Shopify's Packwerk retrospective](https://shopify.engineering/a-packwerk-retrospective)
  describes the risk of adding indirection to satisfy an inaccurate dependency model.
  [Fuchsia's decision process](https://fuchsia.dev/fuchsia-src/contribute/governance/rfcs/rfc_process)
  reserves broader agreement for changes that affect the wider system.
