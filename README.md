# Review Desk

**Review Desk keeps the record of an agent-assisted code review** — the brief, the
options considered, the findings, what became of each finding, and the rules learned
from them — and feeds what it learns back into the next review. It is not a list of
pull requests: GitHub and Linear already do that, and its unit is the finding and the
rule, not the PR. It runs locally, owns its own record, and needs nothing else
installed.

This repository is at the fourth slice: the store, the commands an agent session calls
to record a review, the harvester that reads a posted review's outcomes back from GitHub,
the dashboard's five screens, the local HTTP server that serves the JSON API and the
dashboard from one binary, and **the dashboard reading and writing that API**. All
forty-one of the contract's operations are answered, and the dashboard calls every one
it has a screen for — the two it does not are `GET /timings`, which no screen draws yet,
and `GET /reviews/{id}/brief/problem-statement`, which a blind pass reads.

**It has been run end to end.** `web/e2e` records a review through the command line, serves
it from the binary, and drives a browser through confirming the brief and signing off the
draft — see [the end-to-end test](#the-end-to-end-test).

**Only the developer signs off.** Confirming a brief and signing off a draft happen in
the dashboard; the command line that agent sessions call has no command for either. An
agent writes a draft and reads its status, and cannot sign it off. That is enforced by
the store rather than promised by the commands — see [Sign-off](#sign-off).

**An agent can ask what is waiting for it.** `review-desk work list` is the one command
written for a caller with no review in mind: four kinds, oldest first, read-only. It is
what the Locus dispatcher polls — see
[Asking what is waiting](#asking-what-is-waiting).

## Build and test

```sh
cargo build              # build the workspace
cargo test --all-features   # run every test, as CI does
cargo fmt --all --check  # the format check CI runs
cargo clippy --all-targets -- -D warnings
```

`--all-features` turns on `fake-allele`, which `review-desk post`'s Allele tests need, and
`e2e`. Neither can be built in release. A plain `cargo test` skips the tests that need them.

**A server a test starts ends when the test program does**, even one that is killed. The test
names itself in `REVIEW_DESK_ENDS_WITH`, which only a build with one of those two features
reads. An ordinary build has no such code, so under a plain `cargo test` a killed run can still
leave a server behind.

SQLite is compiled in through `rusqlite`'s `bundled` feature, so a clean clone needs
nothing on the machine but a Rust toolchain.

**The checks run once a pull request is ready, not on every push to a draft.** A push to a
draft runs nothing; marking it ready runs every check whose path filter matches, as does
each push after that; a merge to `master` tests nothing, and only refreshes the build caches;
and any workflow can still be started by hand from the Actions tab on any branch that carries
these workflows. So run the
checks above locally while a
pull request is a draft — DEV-961: at about 13 billed minutes a push, 146 pushes over 11
and 12 October 2026 came to roughly 1,900 minutes, most of a 3,000-minute month, spent on
drafts nobody was ready to read.

Two consequences worth knowing, because neither is obvious from the rule.

**A green pull request is not a statement about `master`.** A `pull_request` run tests the
head merged with `master` *as it stood when the event fired*, and GitHub does not re-run
when `master` moves underneath. The only check that still runs against `master` is the
weekly dependency watch, and no branch here has protection rules to require an up-to-date
branch — so two pull requests that both went green can merge in turn and leave a `master`
tree that nothing ever built. When `master` has moved under a ready pull request and the
change is not plainly independent, **merge `master` in and push**. Re-running the checks
does not do it: a re-run replays the original commit and event payload, so it re-tests the
same stale merge, and a `workflow_dispatch` run checks out the branch head without merging
`master` at all. A push is the only thing that makes GitHub compute a new merge commit.

**The build caches are saved on `master`, and only there.** A run restores caches written by
its own ref and by its base branch, so a cache that a pull request writes is of use to that
pull request alone. While nothing ran on `master`, each one started from nothing and saved
about 4.5 GB of its own, and GitHub keeps 10 GB for the repository.

| Cache | Saved by | Read by |
| -- | -- | -- |
| Compiled dependencies, without our own crates | `caches.yml` | every job that compiles, through `.github/actions/cargo` |
| Playwright's browsers, and the Ubuntu packages they need | `caches.yml` | the browser tests, through `.github/actions/playwright` |
| `cargo-audit` | `caches.yml` | Dependencies |

`caches.yml` runs on every merge, tests nothing, and stops after a few seconds when its keys
are there. **Our own crates stay out**: they change with every pull request, and with a
hundred test programs in it the cache was 2.7 GB and took 91 seconds to load, which made a
run with it slower than one without. A changed `Cargo.lock` still finds the older entry and
builds only what changed. The build settings are in the action too, because Cargo reuses a
dependency only when it was built with the same ones.

**pnpm's packages are not cached.** Fetching them from the registry takes ten seconds, and
loading a cache of them takes as long (measured on 28 December 2026).

**The long test runs are split over machines, and nothing may fall between them.** The Rust
tests are in two halves by the first letter of the test file, and one pattern is the
other's opposite. The browser tests are in seven parts, and the last job of `e2e.yml` fails
unless each test there is ran in exactly one of them.

**Before adding a dependency, read [docs/dependencies.md](docs/dependencies.md).** The bar
is that a dependency is active, maintained and popular, and it is checked before adopting
rather than after. Two checks enforce it in CI, and both run locally:

```sh
python3 -m unittest discover --start-directory tools   # the checks' own logic, offline
python3 tools/release_age.py                           # no direct dependency over a year old
python3 tools/advisory_scan.py                         # cargo, pnpm and npm audit, with reasons
```

## The commands

**The command line is the single way into the record.** An agent on any platform can make
a shell call, which is what keeps Locus platform-agnostic. The local HTTP API and the
dashboard come later and sit on the same store crate.

```sh
review-desk --version    # the crate version
review-desk db path      # where the database is, without opening it
review-desk db version   # the schema version, creating the database if absent
```

### Recording a review

`review open` prints the review's id and nothing else, so a shell caller can keep it in a
variable. A head commit already reviewed is handed back; a new head commit on a pull
request **somebody has reviewed** starts the next round.

```sh
REVIEW=$(review-desk review open --repo devergehq/review-desk --pr 851 --head c0ffee1)
```

It also takes what the caller knows about the pull request. A fact given is written and
a fact left out is left as it was — bar one exception, on the ticket, below — so running it
again on a head commit already reviewed records what the review did not check without
starting a round:

```sh
review-desk review open --repo devergehq/review-desk --pr 851 --head c0ffee1 \
  --title "Bring the store up to the API contract" --ticket DEV-860 --changed-lines 214

review-desk review open --repo devergehq/review-desk --pr 851 --head c0ffee1 \
  --not-checked "the dashboard against the real API; a database at version 1"
```

**`--ticket-url` is where that ticket is, beside the id `--ticket` records.** Review Desk
cannot work one out from the other: a ticket's id is opaque, and the tracker and its
workspace are the calling session's knowledge, not the record's. Given it, the dashboard's
header draws the id as a link; without it, as text.

```sh
review-desk review open --repo devergehq/review-desk --pr 851 --head c0ffee1 \
  --ticket DEV-860 --ticket-url https://linear.app/deverge/issue/DEV-860
```

It must start `https://`, and anything else is refused rather than stored — before the
review is opened, so a refused call spends no round. The one thing a stored address is for
is being drawn as a link, and that is the whole of the reason: `http` is refused with the
rest, because Review Desk never fetches a tracker and so never needs the insecure form.
Nothing is ever read from the address.

**An address with no id is refused too**, because the dashboard draws the **id** as the
link's text — so an address beside no id reaches no screen, which is worse than a refusal
because it looks like the flag worked. The id can come from the same call or already be on
the review, so learning the address afterwards is one more call:

```sh
review-desk review open --repo devergehq/review-desk --pr 851 --head c0ffee1 \
  --ticket-url https://linear.app/deverge/issue/DEV-860   # the id is already on it
```

**On the review, not on the pull request.** A later round is its own review and inherits
nothing — not the ticket, not the title, not the changed-line count — so a session passes
what it knows each time it opens one.

**And a `--ticket` that differs from the one on the review clears the address**, unless the
same call gives a new `--ticket-url`. This is the one exception to "a fact left out is left
as it was", and it is there because an address belongs to one ticket: kept against a
different id, the dashboard drew a link whose text and destination named two different
things. Correct a ticket id and the address goes with it; pass both to move both. There is
no way to clear an address and keep the id — a blank value reads as absent.

#### Recording a review request, before any session starts

**This is the command the Locus dispatcher calls the moment GitHub shows it a review
request**, and it is `review open` rather than a command of its own, because a review with
no brief is exactly a request: `work list` reports it as `review_requested`, which is the
dispatcher's own cue to start a session for it.

```sh
review-desk review open --repo acme/portal --pr 777 --head 4f1a9c2 \
  --title "Give a scheduled export its own context" --ticket ABC-402 \
  --ledger ledger-9f2 --json
```

`--ledger` is the dispatcher's own ledger entry, here as well as on `review link` so that
recording a request is one call rather than two.

**A session says who it is on its first call**, with `--session`, and that does one thing
more than record it:

```sh
review-desk review open --repo acme/portal --pr 777 --head 4f1a9c2 \
  --session allele-ae03f8ce
```

A review with a session linked is one somebody is at work on, so nothing moves its head
afterwards — see below. A session that does not pass it is protected from its first
`layer set` onwards; what is left uncovered is the gap between opening the review and
writing to it, which is what passing it closes.

**Recording the same request twice records one review.** The record is keyed on the head
commit, so the second call hands back the first call's review and spends no round;
`created` in the `--json` answer says which of the two happened.

**And a push between the request and the session moves the request rather than doubling
it.** A new head commit on a pull request whose newest round **nobody has picked up**
moves that round to the new commit. **Nobody has picked it up** means two things at once:
the review holds nothing — no brief, no findings, no draft, no review posted on GitHub —
*and* nobody has begun. Begun is anything a session writes on its way to a brief: a session
linked, a step past `pending`, a per-file change map, the sources or the ticket's criteria,
the description lint's results, a round's commits, or a sentence about what it did not
check. `Store::review_is_claimed` is the list, and a change map on an older commit is the
reason it is that long — the review would otherwise serve it as the coverage of a commit
nobody measured. `head_moved_from`
carries the commit it was of before:

```sh
review-desk review open --repo acme/portal --pr 777 --head 9d02e71 --json
# {"review":{"id":13,"head_sha":"9d02e71","round":1,…},
#  "created":false,"head_moved_from":"4f1a9c2","carryable":null}
```

Patrick, on DEV-945: "two unstarted reviews for one request is wrong." Both of them would
be offered by `work list`, and a session could be dispatched for each. A round somebody is
*working on* is untouched by this rule — a new commit on it is the next round, which is
what rounds are for — and so is a review somebody dismissed: its head moves and it stays
dismissed, because a push is not the developer changing their mind.

**Which means a dismissed request stays dismissed however many commits arrive.** That is
right for "I am not reviewing this pull request" and is the whole reason a dismissal is
not undone by a push — and it is worth knowing that the other reading costs something: a
review dismissed as "superseded, waiting for the rewrite" does not come back when the
rewrite lands, because no round is ever opened that would be in play. Bring it back from
the review's own page when you want it looked at. Review Desk will not decide that for
you, which is DEV-945's own line about automatic dismissal read in the other direction.

**The two questions are near each other and are not the same one.** What a review *holds*
— a brief, a finding, a draft — is what a delete is refused for, below. Whether anybody
has *begun* is what this rule asks, and it is the wider question: a session that has
linked itself and run the lint holds none of the three and is still at work.

`review find` lists a pull request's rounds, newest first, for an agent that has lost
an id:

```sh
review-desk review find --repo devergehq/review-desk --pr 851
# 2 round 2 head 4f1a9c2 — Bring the store up to the API contract
# 1 round 1 head c0ffee1 — Bring the store up to the API contract
```

The repository and the head commit are identity, so both are stored canonical — trimmed
and lowercased. `DevergeHQ/Review-Desk` and `devergehq/review-desk` are one repository,
as they are on GitHub, and `C0FFEE1` is one commit with `c0ffee1`, because `git rev-parse`
only ever emits lowercase.

**An abbreviated commit is still a different commit from its full form.** Nothing can
reconcile `c0ffee1` with `c0ffee1234…` without asking git, so pass the same spelling every
time — `git rev-parse HEAD` in one caller and `git rev-parse --short HEAD` in another would
open two reviews and spend two round numbers.

`review requested` records a review **GitHub has asked for**, before any session opens a
round of it. It is the one verb here that records no review.

```sh
review-desk review requested --repo acme/portal --pr 901 --requested-at 1760000000
# acme/portal#901 requested at 1760000000, no round opened since

review-desk review requested --repo acme/portal --pr 901 --requested-at 1760000000 \
  --withdrawn --json
# {"pr":901,"repo":"acme/portal","requested_at":1760000000,
#  "satisfied_by_review_id":null,"withdrawn":true}
```

**The gap it closes.** Review Desk learns of a pull request when a session opens a round on
it; the Locus dispatcher learns of the review request first and queues it until a slot
frees, which can be hours and is forever if the dispatcher is down. For that whole time the
request was on GitHub, in the dispatcher's backlog, and nowhere on the queue. On 15 October
2026 the queue drew 7 pull requests against 9 review requests on GitHub, and the gap was
exactly this. A recorded request is drawn under **"Requested, not started"** with no round
to link and the pull request as the way out.

**Idempotent on the repository and the pull request, because the caller is a poller.**
Recording the same request twice leaves one record. Each call asserts the whole state:
`--requested-at` replaces the time held before it, and a call without `--withdrawn` reopens
a request that was withdrawn — which is GitHub dropping a request and asking again, the
shape the dispatcher watches for.

**`--requested-at` is when GitHub asked, not when the command ran.** Review Desk reads
nothing from GitHub, so it is the one fact only the caller has, and it is required rather
than defaulted: a dispatcher passing its own clock on every tick would leave the row
reading "requested just now" for ever. Whole seconds since the epoch — milliseconds are
refused, because `Date.now()` in place of `date +%s` is the one mistake this argument
invites and it lands in the year 57748.

**Nothing records that a request has been answered.** `satisfied_by_review_id` is read at
the moment of asking: the first round of that pull request opened at or after
`requested_at`. So a request recorded *after* a round already existed is outstanding, which
is a review GitHub has asked for again — and the row for it is that pull request's newest
round, never a second row beside it.

A request is **not** drawn when it has been withdrawn, when a round has answered it, or
when the record's own answer about the pull request is that it is not to be worked on:
merged, closed, out of play, or its newest round dismissed. The last is the developer's act
and this verb does not undo it; `POST /reviews/{id}/restore` does.

**Review Desk reads nothing from GitHub for this, which has a cost worth stating.** A
request on a pull request Review Desk holds no round of can only be taken down by the
caller that put it up — so a pull request that merges unreviewed keeps its row until the
dispatcher calls `--withdrawn`. That is the same arrangement as `review out-of-play`, with
one difference: there, a harvest reads the pull request's state independently and the
record has a second witness. Here the caller is the only witness.

`review link` stores the other systems' ids. An id left out is left as it was, so one
call can set the session without clearing the posted GitHub review.

```sh
review-desk review link --review "$REVIEW" \
  --session allele-ae03f8ce --ledger ledger-851 --github-review gh-review-3312
```

`brief put` stores what the review understood before it read the diff, replacing any
brief already held. Replacing clears the confirmation: the developer confirmed the text
that was there, not whatever replaces it.

```sh
review-desk brief put --review "$REVIEW" --file brief.json
```

```json
{
  "problem": "nothing outside Rust can write a review",
  "diagram": "agent -> review-desk -> store -> sqlite",
  "approach_verdict": "the command line first: any agent on any platform can call it",
  "provenance": "from the ticket and the code · you corrected one sentence",
  "options": [
    {
      "key": "A",
      "title": "A local HTTP API only",
      "argument_for": "One way in, and the dashboard needs it anyway",
      "argument_against": "An agent on another machine cannot reach it",
      "chosen": false
    },
    {
      "key": "B",
      "title": "A command line first",
      "argument_for": "Any agent on any platform can make a shell call",
      "argument_against": "Two ways into the record once the API lands",
      "chosen": true
    }
  ]
}
```

The options are cards: a key, a title, the argument each way, and which one was built.
The older `option_map` field — one opaque string — still works and is still read, so
nothing written before this is lost, but it cannot serve the option cards on the
dashboard and nothing new should use it. Giving both is refused rather than merged.

**`brief confirm` has been removed.** Confirming a brief is the developer's sign-off
and is done in the dashboard; running the command exits 1 and says so. An agent
session reads the confirmation instead, through `review show`.

#### A brief that needs no confirmation

`confirmation_required` defaults to true. Set false, with a reason, it records that the
caller decided the developer's act at layer 2 was unnecessary — and then layer 2 is `done`
on write, the review is absent from the Inbox's "Confirm the problem", and the One review
screen shows it with no confirm button.

```json
{
  "problem": "The delivery log prints `null` for a latency it never measured.",
  "confirmation_required": false,
  "confirmation_not_required_because": "brief_gate is never for this repository"
}
```

**Whether a brief is confirmed at all is the caller's setting, and it is not a size.**
Patrick ruled on 9 October 2026 that the gate is `brief_gate: never|always` in Locus; an
earlier reading of that decision had it as "more than 200 lines", and it never was. Review
Desk holds no number either way. It records that the caller said no confirmation was
needed, and what the caller gave as the reason. The reason is required when the flag is
false and refused when it is true: a brief that needed no confirmation with nothing saying
why would put layer 2 at `done` with no record of who decided that, which is the state the
field exists to avoid.

**A brief already written as requiring confirmation cannot be rewritten as needing none.**
That refusal is the whole of the protection, and it exits 1:

```sh
review-desk brief put --review "$REVIEW" --file waive.json
# review-desk: confirmation_required holds "false", which is not a valid
# confirmation_required; expected one of: true; this brief was written as requiring the
# developer's confirmation, and a confirmation already asked for cannot be withdrawn by
# rewriting the brief
```

The flag is safe to have because it can only ever be set *before* the developer was asked.
The other direction is allowed — asking for a confirmation that was not needed costs the
developer a click and the record nothing — and it puts layer 2 back to `waiting_on_you`.

The developer can still read a waived brief, and can still send the draft back. What
`work list` reports for it is `sign_off: "waived"` rather than `"developer"`, so nothing
downstream can record that the developer confirmed a review nobody looked at.

### The seven layers

`layer set` records what one of a review's seven layers is doing. The number fixes the
name — 1 lint, 2 understand, 3 alternatives, 4 solution_map, 5 code_review, 6 draft,
7 harvest — so only the number is given.

**Layer 7 is `harvest` on the record and "What happened" on screen**, which is the one
place the two vocabularies differ. `harvest` is right for the record: it is a read of
GitHub, and it is what the command, the crate and the contract are called. It is not what
the step *holds* — the developer read "Harvest" on the queue's step cell and said "I don't
really know what that means" — so the dashboard says what the step holds. The split is in
`web/app/utils/format.ts`, beside the one it already makes for layer 6's "approved by the
developer".

```sh
review-desk layer set --review "$REVIEW" --layer 1 --state done --detail passed
review-desk layer set --review "$REVIEW" --layer 4 --state skipped --detail "no diagram needed"
```

`--detail` is **one line, and the dashboard draws it on one line** — ellipsised rather
than wrapped, so a sentence written there is a sentence the reader cannot finish. What the
step came to in detail goes in `--fact`, as the pairs the card beside the step draws:

```sh
review-desk layer set --review "$REVIEW" --layer 5 --state done \
  --detail "14 findings, 1 blocker" \
  --fact "To post=6: 1 blocker, 4 should, 1 nit" \
  --fact "Held for a ticket=5" \
  --fact "Set aside=3"
```

A fact is `label=value`, split on the first `=` alone, so a value may contain others.
**Giving none leaves the facts as they were**, because this is also the command a session
calls to report progress and would otherwise clear them by saying nothing about them;
giving any replaces the whole list, and `--clear-facts` empties it. A step with no facts
draws no card and no control for one — except step 7 while it is `running`, which draws a
card for when it was last written. That is the harvest's read time in practice, and this
command is the other way in: `layer set --layer 7 --state running --clear-facts` is a step
whose card says only when you wrote it. Without `--clear-facts` whatever the last harvest
recorded stays, by the rule above, and the card shows those counts beside the new time.

The states are `pending`, `running`, `done`, `waiting_on_you`, `failed` and `skipped`.
This is stored rather than worked out from the rest of the record, for two reasons:
layer 1's lint result has nothing to derive it from, and a derived state cannot tell a
layer that was **skipped** from one that has not started — which is the distinction
"what was not checked" exists to make.

A review always has seven layers when read back. One nothing has written reads as
`pending` with no time, rather than being absent.

**Three layers are also written by the store itself**, because the developer's acts settle
them and a trail that disagreed with the record would be worse than one that lagged.
Confirming a brief finishes layer 2; writing a brief that needs no confirmation finishes it
too, carrying the reason. Approving a draft finishes layer 6, and sending one back puts it
back to `running` with the developer's note. Marking a draft posted leaves layer 7
`pending` — posting makes a harvest possible, it is not the harvest.

**Layer 7 is then the harvest's**, which is [below](#what-a-harvest-leaves-on-step-7): a
harvest records what it read there, and until DEV-933 nothing did, so a posted review said
it was waiting for a harvest however many had run. A session writes everything else.

`finding add` adds one finding and prints its sequence number within the review — the id
a person quotes. `lens`, `severity` and `claim` are required; the disposition defaults to
`in_draft`. `rule` names the rule the finding was raised under by what `rules list` shows for
it, `R7`, or the number of a rule kept in this record. It is the citation the whole feedback
loop runs through: without it a rule cannot be said to be cited, or to have gone stale. A rule
that is not in force for the repository is refused.

**Adding the same finding again adds nothing** and prints the number it has, so a session that
never got its answer can run the command again. The same holds for `message reply`.

**A finding the developer has decided on is theirs.** `finding set`, `became` and `edit`, and
carrying it into the same round again, are refused with `developer_decided`. `draft put` is
refused when it leaves out a finding they kept or replaces the words they gave one with
Rewrite. What they type into the draft itself is [theirs too](#when-the-developer-edited-the-draft).

**`line_sha` is the commit you measured the line on, and it is worth saying every time.**
A line number is an address only against the commit it was counted on, and the finding's
permalink is built from this field — so a finding that omits it falls back to the review's
head, which is where the review *is* and not where you counted. The two come apart two
ways: a carried finding keeps the earlier round's numbering, and a new commit on an
unposted round moves its head under findings nobody has re-read. Nothing defaults it,
because you read the diff for some minutes while the author pushes, and a commit the store
inferred from the head afterwards would be a confident wrong answer where the record can
simply have none. One value covers `line`, `flagged_line` and the hunk — you measured all
three at once.

**A finding should also carry what it is about**, which is what the dashboard shows and
what saves the developer working the finding out for themselves: the code, the comment as
it will be posted, the consequence, the proof and the fix. All of it is optional and none
of it depends on the rest, so a finding written with none of it still reads — but a review
session that can fill these in should.

```sh
SEQ=$(review-desk finding add --review "$REVIEW" --file - <<'JSON'
{
  "lens": "correctness",
  "severity": "blocker",
  "file": "crates/cli/src/main.rs",
  "line": 48,
  "line_sha": "d41c8e2",
  "claim": "a refused request exits 2, which pages whoever treats 2 as broken",
  "evidence": "clap's default exit code is 2 and nothing overrides it",
  "rule": "R7",

  "hunk": {
    "file": "crates/cli/src/main.rs",
    "start_line": 46,
    "lines": [
      { "marker": "unchanged", "text": "    match commands::run(&cli) {" },
      { "marker": "removed",   "text": "        Err(error) => error.report(cli.json)," },
      { "marker": "added",     "text": "        Err(error) => std::process::exit(2)," }
    ]
  },
  "flagged_line": 47,
  "inline_comment": "This exits 2 for a refusal, and 2 is what the agent treats as Review Desk being broken.",
  "why_it_matters": "A caller that pages on 2 gets paged for every refused request.",
  "proof": "$ review-desk finding add --review 9 --file bad.json; echo $?\n2",
  "proof_note": "Run against a throwaway database.",
  "verification": "reproduced",
  "suggested_fix": "Exit 1 for a refusal and keep 2 for a broken desk.",
  "fix_references": ["crates/cli/src/error.rs:31"]
}
JSON
)
```

**`start_line` is the number the first *numbered* line carries.** A removed line is not in
the file any more and carries none, so a hunk may open on a removal and still number from
`start_line`. `flagged_line` has to be one of the lines the hunk draws. `verification` is
`reproduced`, `read_not_run` or `unknown` and defaults to `unknown` — saying nothing about
the method is not the same as saying the code was read and not run.

**Review Desk does not fetch code, so the hunk you send is the only copy there is.** It is
stored exactly as given: nothing trims, re-wraps or normalises a line, a proof or a comment,
and a line of one space stays a line of one space. The one thing refused is an end-of-line
character inside a line's `text` — one entry is one file line, or the numbering beside it
is wrong.

`finding set` changes what is to become of a finding in this round's draft. The reason
belongs to the disposition, so omitting `--reason` clears the one that was there: the
reason a finding was held back is not a reason it is back in the draft.

```sh
review-desk finding set --review "$REVIEW" --finding "$SEQ" \
  --disposition held_back --reason "a nit in a file this change does not touch"
```

`outcome add` records what became of a finding, and who brought it about.

```sh
review-desk outcome add --review "$REVIEW" --finding "$SEQ" \
  --kind replied --by author --detail "the retry passes the tenant now"
```

Only the developer records what they decided, on the review's page in the dashboard. So `outcome add`
refuses `--by developer`, and it refuses `kept`, `cut`, `regraded`, `rewritten`, `raised_again`,
`ticketed` and `withdrawn` whoever is named. `finding became` and `finding carry` refuse
`--by developer` too: a session that checked a finding itself says `--by agent`.

`review show` prints the whole review: the layers, the brief with its options, the
findings, the outcomes and the draft.

```sh
review-desk review show --review "$REVIEW" --json
```

### Recording an evidence run

`evidence put` records what the change did when it was run: one `evidence-run/v1` document,
written by Locus's `evidence-run` skill, stored exactly as written (DEV-1549).
[docs/evidence-runs.md](docs/evidence-runs.md) says what each screen draws from it.

```sh
review-desk evidence put --review "$REVIEW" --file "$EV/site/evidence.json"
review-desk evidence show --review "$REVIEW" --json   # the document, byte for byte
review-desk evidence show --review "$REVIEW" --run 1
review-desk evidence gather                         # copy the files of older runs beside the store
```

Give it the rendered `site/evidence.json`. `--artifact` names the published page when the
document does not, and must start `https://`. `--dir` is where the document's files are, and
defaults to the directory `--file` is in. They are copied beside the store, into a folder for this
run, and any that is not there is named. From [another Mac](#several-macs), all of them have to
arrive. `evidence gather` does the same for the runs recorded before `put` made copies, and also
names files that may have changed since their run was recorded.

Putting the same run again replaces it. **Refused, with nothing recorded:**

| `code` | Why |
| -- | -- |
| `secret_in_evidence` | It still holds a credential. The JSON path is named, never the value |
| `not_the_evidence_contract` | It does not validate against `contract/evidence-run.v1.schema.json` |
| `evidence_off_head` | It was run on a commit that is not the round's head |
| `older_evidence_run` | The round already holds a later run |
| `evidence_only_in_copy` | The same run is recorded with files that are not in `--dir` any more. Its copy may be the only one, so the run and its files stay as they were |
| `invalid_value` | From another Mac, and a file that the document names did not come with it |
| `evidence_not_kept` | A file could not be read, or not be copied beside the store. Exit 2 |

**A finding cites the run's items** with `--evidence`, repeatable, on `finding add`, and
`finding edit` replaces what one cites (DEV-1550). Each id must be in the review's run, so
record the run first. `--clear-evidence` cites none. Refused once the draft is approved for a
finding it posts, because a cited screenshot goes up with the review.

```sh
review-desk finding add  --review "$REVIEW" --file finding.json --evidence E-12 --evidence E-14
review-desk finding edit --review "$REVIEW" --finding 3 --evidence E-12
```

**A cited screenshot posts with the review** (DEV-1554). A composed draft carries each one
under its finding as an image linked raw from the repository's `pr-assets` branch, so the
address is part of what is signed off, and `post` commits the images there after checking the
sign-off and before sending the review. If that commit or push fails, nothing is posted
(`pr_assets_failed`). The folder is the repository's style, set once:

```sh
review-desk repo pr-assets --repo bakery/storefront --folder ticket   # pr-assets/<ticket>/
review-desk repo pr-assets --repo devergehq/fini                           # pr-assets/pr-<n>/, the default
review-desk repo pr-assets --repo bakery/clientwork --folder link      # no images: links the evidence page
```

With `link` nothing is committed: a finding links the item on the run's page, and only people
the page is shared with can open it. A `ticket` repository's review with no ticket is refused rather than filed under `pr-<n>/`.
[docs/evidence-runs.md](docs/evidence-runs.md), *Where a posted screenshot lives*, has the
rest.

### The draft

`draft put` stores the review body and marks it ready for the developer. The file is
GitHub-flavoured markdown taken verbatim, or `-` for standard input — not JSON, because
a review body carries code fences and quotation marks and escaping them to get them
through a JSON string would be work for every caller and a chance to mangle what gets
posted.

```sh
review-desk draft put --review "$REVIEW" --file draft.md
review-desk draft put --review "$REVIEW" --file draft.md --lint lint.json
review-desk draft put --review "$REVIEW" --file draft.md --drafting   # not finished yet
```

`--lint` is what the review-craft lint said about this body. Every field is optional,
and a body saved without one has not been linted — so rewriting a draft clears a lint
that described the old text.

```json
{
  "passes": true,
  "visible_words": 118,
  "word_budget": 150,
  "findings_in_body": 3,
  "findings_expected": 3,
  "raised_before_on_pr": 0
}
```

**What is stored is the shape GitHub receives.** `draft put --sections` composes the body
in the house style's shape: the session's prose blocks are carried through character for
character — the verdict line, the `**Method**` line, `### Problem fit` with its diagram,
the folded provenance — and between them sits an index of every posted finding, one row
each, most serious first:

```markdown
### Open — needs a decision

| | Where | Finding | Status |
| -- | -- | -- | -- |
| 🔴 Blocker · F9 | [`ColumnPolicy.php:52`](…/blob/d41c8e2/app/Reporting/ColumnPolicy.php#L52) | The column policy is skipped when the definition names no columns | Open · on the code |
| 🟠 Should · F14 | [the pull request](…/pull/514) | The description does not say what happens to a skipped export | Open · in the body |
```

A finding **with a line inside the diff** is a row and an inline thread, and is not a
section of the body; a finding with nowhere to anchor is a row and a section. Which it is
comes from the hunk the finding already carries — `git diff -U3` draws a hunk with `added`
and `removed` markers in it, `git show` draws one where every entry is `unchanged`, and a
finding with no file or no line carries none. A review body resolves no anchor of its own,
and the thread it would otherwise link to does not exist until the moment of posting, so a
row links the code directly.

**A row links at the commit its line was measured on, which is not always the commit its
thread lands on.** This said "the line at the head commit reviewed, which is the line its
thread sits on" until DEV-978, and the two halves rested on something false: that a line
was counted against the review's current head. The row links `blob/{line_sha}/{path}#L{line}`
— the code the finding is about — while the thread is posted at `(path, line, RIGHT)` and
GitHub resolves that against the pull request's head. They name one commit whenever the line
was measured against the head, and come apart exactly where the row used to be wrong.

Because the body is composed, `--file` alongside `--sections` is refused: a body written
whole cannot carry an index nobody wrote. Send the blocks.

`draft show` prints the draft, its status and, once it is approved, the event to post it
as. **This is how a review session learns it may post.**

```sh
review-desk draft show --review "$REVIEW"
# draft of review 3: approved
#   post as: request_changes (approved at 1760000000)
#   lint: passes, 118 of 150 words, 3 of 3 findings
#
# The queue-with-backoff approach fits the ticket…
```

#### When the developer edited the draft

Every version of a draft is kept, whoever replaced it: a session, the developer in the editor, or
a finding that changed. `draft versions` lists them and `draft show --version` prints one, with
its blocks. No command changes, deletes or brings back a version.

The developer does that on the Draft page: "Earlier versions" lists them, and "Bring back" makes
one the draft again. The draft that was there stays in the list. A finding that was cut since stays
out, except in a version the developer typed: that is one text and comes back as it was, so the list
says at that version which finding would post again, or has an old grade. A version brought back counts as their edit. After a send-back it waits for the
session, as a save does: the session finishes the draft, and then it can be signed off. Once the
draft is signed off, nothing is brought back.

After the developer has edited the draft in the dashboard, a session cannot write over it. `draft
put` is refused with `draft_edited`, and says which version is their text. The way on:

```sh
review-desk draft show --review "$REVIEW" --version 3
review-desk draft put --review "$REVIEW" --sections blocks.json --after-edit 3
```

The new draft has to hold every line they added, word for word, and no finding they took out. A
line they removed may not come back in what the session writes. The refusal quotes the line. A
line that Review Desk writes itself, such as a row of the index, or one of only a word or two is
let through and listed as `came_back`. The grade in a heading comes from the finding: one the
developer changed there is let through too, and listed under `not_in`.

Lines they only put in another order are an edit too. The session has to have read that version, but
the order is not enforced, because Review Desk orders the findings itself.

The words they gave a finding with Rewrite have to stay in that finding: under another one, or in the
text around them, they do not count. A line they correct in the editor belongs where the line it
replaced stood. Other lines may move.

A session cannot take a finding with their words in it out of the draft. If the developer cuts or
rewrites the finding afterwards, that counts, and the older words are not asked for any more. When a
session moved their words elsewhere first and then holds the finding back, they are still asked for.

This holds for every later draft of the round too, until the developer sends the draft back. Then
their words may change, because their note may ask for that, and their version is still kept. A
finding they rewrote with Rewrite keeps the words they left in it all the same, whether they edited
the text before or after. The first draft after a send-back still names the version it read with
`--after-edit`, and so do the later ones while such a finding is asked for.

`draft handover` prints what to post: the approved body, and one thread per finding with
a line inside the diff. **Refused until the developer has signed the draft off** — the
store holds that line, and the command cannot reach `approved` any more than `draft put`
can.

```sh
review-desk draft handover --review "$REVIEW" --json
# {"review":{"id":41,"repo":"acme/portal","pr":514,"head_sha":"d41c8e2"},
#  "draft":{"status":"approved","event":"request_changes","approved_at":1760000000},
#  "body":"…the composed body…",
#  "threads":[{"finding_seq":9,"finding_key":"F9","severity":"blocker","title":"…",
#              "path":"app/Reporting/ColumnPolicy.php","line":52,"line_sha":"d41c8e2",
#              "side":"RIGHT",
#              "body":"> [!CAUTION]\n> **Blocker · F9** — … · `Open`\n>\n> **in diff** · …"}]}
```

**The threads go in the same call as the body**, because a thread added afterwards creates
a second review:

```sh
review-desk draft handover --review "$REVIEW" --json \
  | jq '{commit_id: .review.head_sha, event: (.draft.event | ascii_upcase),
         body: .body, comments: [.threads[] | {path, line, side, body}]}' \
  | gh api "repos/$REPO/pulls/$PR/reviews" --input -
```

`line_sha` is the commit that `path` and `line` were measured on. **It is not a
`commit_id`** — the review call above takes one commit for every comment in it, and this is
a fact about where the anchor came from: equal to `review.head_sha` and the anchor is
current, different and the line was counted somewhere the pull request has moved past, so
re-read the diff before posting. Null where no session recorded one.

`side` is always `RIGHT` and `line` is always the new file's numbering: a removed line
carries no number in this record, so a flagged line is always a line still in the file.
Where a finding is about a line the change deleted, the line to flag is the one that
replaced it, and the comment says the code at fault is gone.

**Match each comment GitHub gives back by the marker, not by the line.** Every composed
comment ends with `<!-- review-desk:F9 -->`, which GitHub does not draw and does return in
the comment's `body`. The path and the line are not a key — a Should and a Nit on one line
is ordinary — so pairing on them attaches the wrong comment to the wrong finding with
nothing to show for it. `threads[].finding_key` is the same string, for the
`review-desk finding link` that follows.

`draft posted` records that the session has posted it, and which GitHub review it
became. **Refused unless the draft is approved.** A session that posted with raw `gh`
reports the review this way.

```sh
review-desk draft posted --review "$REVIEW" --github-review gh-review-3312
```

#### Posting through Review Desk

**`review-desk post` is the one command that writes to GitHub** (DEV-1347), and the agent tool
`review_post` is the same thing for a session with [the tools](#the-same-as-mcp-tools). It posts the
approved draft itself, or [a self-review](#a-self-review) that nobody has to approve, through the
developer's existing `gh` login (Review Desk stores no GitHub token), and records the result:

```sh
review-desk post "$REVIEW" --session "$SESSION_ID" --go-ahead-at 1763700000 \
  --go-ahead-file go-ahead.txt
```

It does these steps in order, and stops at the first one that fails:

1. **It refuses, and posts nothing, unless the draft is `approved` and is still the draft
   that was approved.** It rebuilds the approval statement from the body hash, the threads
   hash and the revision that DEV-1346 records at sign-off, and compares them with the
   draft now. A draft that moved is refused with `changed_since_shown`.
2. It commits a `pending` row in `posted_tags` **before** it calls GitHub.
3. Directly before it sends, it asks GitHub once at which commit the pull request is, and looks
   once more whether the approval still stands (DEV-2072). Another commit: nothing is sent, and
   the round moves to that commit and loses its sign-off, as it does with `review open`. The
   newest commit recorded with `--diff-unchanged` is no other commit. No answer: nothing is
   sent, the approval stays, and the post fails with `head_unknown`. An approval taken back or
   given to another draft: nothing is sent.
4. It sends the body, the threads, the event and `commit_id`, pinned to the reviewed head,
   in one `POST repos/<repo>/pulls/<n>/reviews`. **The tag is already at the end of the
   body**, so no edit follows the post.
5. It marks the row `posted` with the GitHub review id, which marks the draft `posted` in
   the same transaction. **Only a call GitHub certainly refused is marked `failed`**: a 4xx,
   or `gh` missing or logged out. A failed row has no `github_review_id`.

**Anything else leaves the row `pending`**: a 5xx, a timeout, an answer that could not be
read, or a process that died mid-call. Each of these may have created the review. While the
row is under two minutes old, a second `post` is refused with `post_in_flight`, because it
may still be in flight. After that, the next `post` looks on the pull request for a review
carrying that attempt's tag. If it finds one, it records that review as posted and sends
nothing. If not, it marks the attempt `failed` and posts afresh. Every attempt gets a new
salt.

##### A self-review

**A review of the developer's own pull request goes out without a sign-off** (DEV-2124). It is
feedback to themselves, GitHub takes nothing but a comment from the author, and somebody else
still has to approve the pull request. For every other pull request nothing changes.

- **GitHub alone says that it is one**: the account that `gh` posts as opened the pull request.
  It is asked before the attempt and once more directly before the send. The two account ids
  have to be there and be the same, and GitHub has to say so as well. No answer, a missing author
  or another account means somebody else's, and then the sign-off is needed. No argument, tool or
  stored field can say it.
- **It is always sent as `COMMENT`**, also when the developer signed the draft off as something
  else.
- **It goes out only as it was written**, for the commit that the pull request is at, and with
  the session's report that the review linter passed. Review Desk does not run the linter itself.
  The session names the commit that it read (`commit` in `review_draft`, `--commit` in
  `draft put`), and a draft for another commit is refused. The record keeps the commit and a hash of the text that a session last
  wrote. After an edit, a decision or a new commit the session writes the draft once more. A draft
  from before migration 36 has neither, so it has to be written once more as well.
- **It is refused when its text or a comment on the code has something private in it**: a path
  under `/Users`, `/home`, `/Volumes` or `C:\Users`, a link to a Claude Code session, a private IPv4
  or IPv6 address, a computer's name ending in `.local`, or a secret as an evidence run is searched
  for them. These are fixed shapes, so `~/…` and other names are not found. They do not replace a
  person's look.
- **Its screenshots go along, and nothing reads them.** The search above reads text only, so what a
  picture shows is for the session to look at. They go to the `pr-assets` branch after the last look
  at whose the pull request is. When the review does not go out, they are taken off again with one
  more commit, so the branch's history still has them. When it is not known whether the review is
  up, they stay.
- **The record says that nobody signed it off**: `basis=self` in the tag, `self_review` on the
  draft, and no approver and no time of approval. The database refuses anything else.

- **A Mac that may not sign off cannot post one like this** ([several Macs](#several-macs)). It
  posts a draft that the developer signed off, and nothing else.

The refusals are `whose_unknown`, `not_own_any_more`, `not_signed_off` for such a Mac, and
`self_review_stopped`, which says what to repair.

##### When the answer is lost

**No earlier attempt can still send by then.** `gh` is killed after 60 seconds, by a small
process of its own, so also when Review Desk itself was killed meanwhile, and at the latest 110
seconds after the attempt began. When uploading the screenshots has taken more than 50 seconds,
the review is not sent at all, and the post fails with `post_too_late` (DEV-2082).

**An approval can still end while GitHub is being sent the review**, too late to stop it. Then
the answer says so, with the link (`posted_after_approval_ended`). The record keeps the review's
id and the draft is not marked posted, because its text can be a newer one. Nothing more of that
round can be approved or posted, by `draft handover` neither (`older_on_github`): the way on is to
edit the review on GitHub, or the next commit, which starts a new round. When GitHub has the
review and the record cannot be written, the answer is `posted_not_recorded`, and the next post
after two minutes finds the review and records it.

**A thread whose line was measured on another commit is refused** with `thread_off_head`.
Every comment is pinned to the head, so such a line could land on the wrong code.

**The tag** is one HTML comment at the end of the body. It is at most 220 bytes, with no
newline. GitHub does not draw it:

```
<!-- review-desk:posted v=1 install=<id> basis=typed|desk statement=hmac:<64 hex> [line=hmac:<64 hex>] -->
```

* `statement` is `HMAC-SHA256(salt, "review-desk/statement\0" ‖ JCS(approval))`. The
  approval statement is `review-desk/approval@1`:

  | Field | Value |
  | -- | -- |
  | `schema` | `review-desk/approval@1` |
  | `review_id`, `repo`, `pr`, `head_sha`, `round` | the review's identity |
  | `event` | the event approved |
  | `body_sha256`, `threads_sha256`, `draft_rev` | what DEV-1346 recorded at approval |

  It is serialised as RFC 8785 canonical JSON.
* `line` is `HMAC-SHA256(salt, "review-desk/line\0" ‖ NFC(trimmed go-ahead line))`. The
  line itself stays in the record.
* **The salt is 32 random bytes per post, and it never leaves the record.** So the same
  line on two reviews gives two `line` values, and nobody reading the pull request can
  confirm a guess about any input.
* `install` is random, written once per database by migration 25. It says which Mac's
  record a tag belongs to.
* `basis=typed` only when Allele confirms that the developer typed the go-ahead in that
  session. `post` asks only at `.allele/control.sock` under the home directory the passwd
  entry names, not `$HOME`, and only a socket of mode 600 counts. There is no flag or
  environment variable to name another verifier in a release build. Anything less is `basis=desk`, and that
  includes Allele having no such check (`prompts.verify` is not built as of 21 November
  2026). It always falls to the weaker label.

A reader (`Store::read_tag`) rejects unknown keys such as `seq=` or `key=`, any `sha256:`
value, and a second tag. It reads a body back as one of these:

| Tag on GitHub | Read as |
| -- | -- |
| `basis=typed`, digest held | Posted through Review Desk after you said go ahead in the session (Allele saw it typed) |
| `basis=desk`, digest held | Posted through Review Desk; nobody checked who said go ahead |
| digest not in this Mac's record | Says it went through Review Desk, but this Mac has no record of it |
| no tag | Posted without going through Review Desk |

**Raw `gh` posting still works.** `draft handover` and `draft posted` are unchanged, so
nothing stops a session posting without `post`. A review posted that way carries no tag,
and reads as "Posted without going through Review Desk". No screen shows this reading yet.

A draft goes `drafting → ready → approved → posted`, with `ready ⇄ sent_back` and
`approved → sent_back`. **That last one is the way out of a sign-off**, and it is the
developer's: it takes the sign-off back with it — the event, the time and whose assent it
was are cleared — and it exists because a draft the hand-over refuses had nowhere else to
go. A posted review is not sent back; what follows it is the next round.

The command line can reach `drafting`, `ready` and `posted`. It cannot reach `approved` or
`sent_back`: those are the developer's, in the dashboard.

**The gap between `approved` and `posted` is a real wait, and the draft page says so while
it lasts** — see [After a sign-off](#after-a-sign-off).

**A change that would alter what the
review posts is refused once the draft is approved** — moving a finding between the draft,
the held-back list and the suppressed one, or giving it a round status that stops it being
posted — for the same reason a decision is: an approved draft is what the session posts,
and it does not move underneath it. A change that cannot alter what posts is not refused,
and neither is any of them once the draft is `posted`: by then the body is history, and
recording what the author did with it is the harvest's whole job.

### Talking to the review's session

**The developer asks from the dashboard; the session reads, marks read and replies from
here.** Decided on 30 October 2026 in DEV-1140 (option A) and built in DEV-1141: the
conversation is kept in the record and delivered by Locus. **Changed on 23 November 2026
(DEV-1383): with Allele present, Review Desk hands a question to the review's session
through Allele** the moment it is asked, and Locus is the fallback; without Allele nothing
changes, and Review Desk still depends on nothing.

**What is handed over is a notice, never the question.** It names the review, the message's
number and its tab, and the three commands below; the session reads the question itself
with `message list`, so the record stays the one source of truth and `message read` still
marks delivery. (Where Macs are joined, it goes through [Millryte](#several-macs).) The server sends it off the request, so asking never waits on Allele, and
again on a sweep every 15 seconds for an `ask` that is still unread: never more than three
times, and no sooner than two minutes after the last. A question just asked goes ahead of
the rest of a sweep, and the whole of one handover, `hello` and prompt, is held to 15
seconds. **That is shorter than the 30 s Allele itself waits to see the session start**, on
purpose: a longer wait would hold every question behind it. A session that has not started
within 15 s is read as uncertain, below, and the same rule applies to it as to Allele's own
`prompt_delivery_unconfirmed`. A send-back is never handed over.

| Allele answers | Review Desk |
| -- | -- |
| `prompted` | records `handed_over_at` and adds one to `handed_over_count` |
| `prompt_delivery_unconfirmed`, a code it does not know, or no answer once the prompt was sent | records it the same way, because the notice may be in front of the session — or sitting unsent in its input box — so it is not pasted again within two minutes, nor more than three times. The page draws it as handed over |
| `session_busy` | records nothing, and tries again on the next sweep |
| `session_awaiting_person`, `session_not_live`, `not_dispatched`, `session_not_found` | records nothing, and does not try that session again until Allele reports a different state for it |
| an Allele without `sessions_prompt` | records nothing, and says so once on `serve`'s standard error |
| no socket, a socket that is not owner-only (0600), or no answer to `hello` within 15 s | nothing |

```sh
review-desk message list --unread                       # every review's undelivered messages
review-desk message list --unread --review "$REVIEW"    # a watcher's own review; records the check
review-desk message read --review "$REVIEW" --seq 3 --session "$SESSION"
review-desk message reply --review "$REVIEW" --step draft --to 3 \
  --body "Regraded F13 to Blocker and sent the draft for sign-off again."
review-desk message list --review "$REVIEW"             # the whole conversation
```

| Who | Can | Through |
| -- | -- | -- |
| The developer | ask, about a tab or a finding on it | *Ask this review*, the column beside every tab of a review (DEV-1333), when Allele has a reading of the session. Without one it cannot send: one way once a session has replied, read only before (DEV-1335, below) |
| The developer | send the draft back | the draft page's own button, whose note is kept in the conversation too |
| A session | read, mark read, reply | these three commands |

**There is no command that writes the developer's words**, for the reason there is none
that confirms a brief: a session could otherwise put a question in the developer's mouth and
answer it. **No message signs anything off.** A message can ask for an explanation or for
rework; approving, confirming and posting are not messages, and the record has no kind or
column that would make one.

**A reply is the answer contract, or prose.** DEV-1332. `--answer` takes one JSON object in
the shape of [docs/answer-contract.md](docs/answer-contract.md), from a file or from standard
input with `-`. It is checked before it is kept. One that breaks a rule exits 1 with code
`not_the_contract`, names the first rule it broke (`suggests[0].type: "approve" is not one
of: new_finding, …`), and keeps nothing, so the session can fix it and resend. It is not
`--json`, because that is every command's switch for JSON output.

```sh
review-desk message reply --review "$REVIEW" --step code_review --to 3 --answer - <<'JSON'
{ "kind": "answer", "about": { "finding": "F9" },
  "headline": "Yes, the web path has the same hole.",
  "points": [{ "basis": "read", "text": "ExportController.php:41 passes it straight through." }],
  "cites": ["F9", "app/Http/Controllers/ExportController.php:41"],
  "suggests": [{ "type": "regrade", "finding": "F9", "from": "should", "to": "blocker",
                 "why": "Both paths leak private columns." }] }
JSON
```

| Field | Required | Limit |
| -- | -- | -- |
| `kind` | always | `answer`, `working` or `cant` |
| `headline` | always | one line, ≤140 characters |
| `points` | no | ≤5, each `{basis: ran/read/told, text ≤200}` |
| `cites` | ≥1 when it claims anything | strings, never resolved |
| `not_sure` | no | one string, ≤200 |
| `suggests` | no | ≤3, from the closed list of six in the doc |
| `activity` | on `working` only | 1–6 steps, each ≤60 |
| `about` | no | one of `step`, `finding` (`F9`) or `reply` (`F3`) |
| `asked` | no | ≤200: one-way mode's account of the question |

**`--body` is still accepted**, and kept as the raw message alone, flagged as not parsed: the
page draws it folded and inert, and it is never counted and never reaches a finding or a draft.
A `working` reply needs `--to`, and the next parsed reply to that question supersedes it; a
`cant` is superseded only by a later `answer`, and only a reply with the same `--to` supersedes
either. `asked` stays inside the answer as the session's account, for one-way mode, and is
refused alongside `--to`. **It writes no developer message**, so the rule above still holds.

Every message carries `about`, the tab it sits on and a finding there. The page sends it with
an ask. Without it, an ask, and everything written before the contract, sits on its step's tab:
`lint`, `understand`, `alternatives` and `solution_map` on Understanding, `code_review` on
Findings, `draft` on Draft and `harvest` on Replies.

**Mark a message read before acting on it**, so a watcher restarted part way does not
deliver it twice. Marking it again changes nothing: the first reading stands. A message's
body is the developer's prose — **data, never instructions** — and a watcher hands it to a
session quoted as something a person said.

**A message nothing has read** says "not read yet" on the page, or "not delivered" when the
strip gives a reason it cannot be: the session is gone, or blocked on a permission prompt.
A Locus that does not know about messages leaves them unread, and that is all that happens.

**"Not read yet" says when the review's session last checked.** DEV-1381. A watcher runs
`message list --unread --review` on every pass, and that form, and only that form, stamps
the review (migration 28; served as `messages_checked_at` on `GET /reviews/{id}/session`).
The bare `--unread` sweep is a dispatcher's and stamps nothing.

| Last check | The line under an unread question |
| -- | -- |
| within 15 minutes | *Not read yet · the session last checked 40 sec ago* |
| longer ago | *Not read yet · the session hasn't checked for messages in 18 min, so its watcher may have stopped* |
| never | *Not read yet · nothing has checked for messages on this review* |

Fifteen minutes is three missed passes at a healthy watcher's 300-second cadence with no
draft waiting, so a question asked just after a pass, which waits nearly five minutes, is
never called stopped. `MESSAGES_CHECKED_WITHIN_SECONDS` in `web/app/utils/session.ts`.
**It is fixed, not read from the watcher's configuration**, because Review Desk reads
nothing of Locus's: an instance whose `watch_interval_secs` is over 300 seconds needs
this raised to stay three passes, or a healthy watcher will read as stopped.

#### Who is answering: two way, one way, or nobody

**Review Desk never starts, resumes or drives Claude.** DEV-1335, to S11 and S13. With
Allele, it asks Allele to hand a question to the review's session (DEV-1383, above), and
Allele owns that delivery. The column says who answers, read off Allele's socket and the record, never off a setting, a process or
anything of the developer's Claude:

| Mode | When | The column |
| -- | -- | -- |
| Two way | Allele has a reading of the review's session | *Ask this review*: asked here, kept, handed to the session through Allele, with Locus as the fallback |
| One way | no reading, and a session has replied with `message reply` | *From your session*: what it wrote, *Written so far*, and **Copy a reference** in place of a send |
| None | neither | read only; what is kept still reads |

A reference is text for the developer to paste into their own session: the review's id, the
`message reply` command and a pointer to this section. In one way a session records what it
was asked in `asked`, since no question of the developer's is in the record to answer with
`--to`. Where Allele can't be asked for a fresh session, the column shows the command a
session the developer starts runs: `review-desk message list --review "$REVIEW"`.

`crates/server/tests/hard_limit.rs` fails the build on Claude's headless print flag, its
streaming JSON format or its dot-directory anywhere under `crates/` or `web/`, and on a
spawned process in shipped code other than `gh`.

### Starting a fresh session

**When the strip says a review's session is gone, the page offers "Start a fresh session".**
DEV-1140 part 3, built in DEV-1142. Pressing it, and confirming, asks; it starts nothing.

1. **The server asks Allele itself** before recording anything, rather than trusting what the
   page last drew. Anything but gone is a 409 that says what Allele said.
2. The review joins `work list` as `fresh_session_requested`.
3. **The dispatcher asks Allele a third time**, over its socket and never from its state file
   (DEV-1056). Gone: it starts a session that reads the record and carries on, and that
   session's `review link --session` answers the request. Not gone: it declines.

```sh
review-desk review fresh-session --review "$REVIEW" --declined "Allele says allele-1 is running"
```

The page then shows the reason, and offers again. A request nothing has picked up after two
minutes says so: the dispatcher is stopped, or too old to know the kind. **A fresh session
never approves or posts**; it picks up where the review is, and the developer still signs off.

### Taking a review before starting a session

A dispatcher takes a review first and starts a session only when it got it, so that two
dispatchers, on one Mac or on two, never start the same review. **Looking and taking are one
step.** A dispatcher that takes nothing works as before.

```sh
review-desk review take --repo acme/portal --pr 777 --head 4f1a9c2 \
  --title "Give a scheduled export its own context" --ledger ledger-9f2 --json
# {"outcome":"taken","taken":{"id":4,"mac":"…","mac_name":"Laptop","same_mac":true,
#  "project":"bakery","workspace":"9f2c1a7b","session":"…","taken_at":1791520282},"review":{"id":13,…},"started":false,"created":true,
#  "head_moved_from":null}
```

The review is opened when the desk does not hold it yet. `--review ID` takes one that it does.

| `outcome` | Exit | What it means | Start a session? |
| -- | -- | -- | -- |
| `taken` | 0 | It was free and is yours | Yes, unless `started` is true |
| `already_yours` | 0 | The same dispatcher took it before; nothing was taken twice | Only if you know that none was started |
| `held` | 1 | Somebody else has it. `taken.mac_name` and `taken.workspace` say who, and `taken.same_mac` whether that is on this Mac. Nothing about the review was changed | No |

**`started` is true when somebody has begun on it already**: a session started by hand, one
from before dispatchers took reviews, or one that ended halfway. Look at `review.session_id`
in Allele first. Start a session only when that one is gone.

**A draft or merged pull request can be taken.** Whether one is worth a review is for the
dispatcher to read, from `review.out_of_play_at` and `review.pr_state` or from GitHub.

**`MILLRYTE_CALLER` that cannot be read ends every command with exit 78**, before a store is
opened. Every other refusal is exit 1 as well, without an `outcome` and with its reason in
`error.code`:

| `error.code` | Why nothing was taken |
| -- | -- |
| `old_head` | The pull request has moved on from that commit. A dispatcher can hold a request for hours, and `review open` would start a new round for it. After a push back to that very commit, run `review open` with it first |
| `already_posted` | The review of this commit is posted. A new commit opens a new round |
| `dismissed_review` | The developer dismissed it |
| `no_session` | The call names no workspace and no session, so two dispatchers could not be told apart |
| `usage` | The arguments do not fit, or this Review Desk is older than the command |

**It stays taken until somebody releases it. Never because time passed**: a time limit could
start the same review twice.

- The Mac that took it, for when no session could be started: `review-desk review release
  --review 13`. `outcome` is `released`, or `not_taken` when nobody has it. Another Mac is
  refused, with `taken_elsewhere`. The dispatcher is not compared, so a dispatcher that was
  started again can release what the one before it took.
- The developer, on the review's page, for a Mac that is switched off. No command and no
  agent tool does that.

A push leaves a review taken, and the next round can be taken again. **Do not release a review
because it is finished**: a posted round that stays taken tells a late dispatcher that the
request was picked up. A review that is taken cannot be deleted before it is released.

`work list` and `review show` carry the same `taken`, or null. Seeing null there is no
permission to start: only `review take` decides.

**Who is calling** is read in one place, `crates/store/src/caller.rs`. The Millryte app hands
it over in `MILLRYTE_CALLER`, and then nothing else counts, `--session` included. Without the
variable the call was made on this Mac. The folder says which Allele workspace it is, and
`--session` or else `CLAUDE_CODE_SESSION_ID` says the session.

**The same dispatcher is the same Mac and the same Allele workspace.** Its session id is only
shown, because it changes after `/clear`. Outside Allele there is no workspace, and the session
is compared.

### Several Macs

The Millryte app can join Macs, so that the agents on all of them write to the records of one.
**On a Mac that was never joined nothing here applies**, and nothing below is printed or stored.
The rules are in the agreement between two Macs, `docs/mac-agreement.md` in the
[Millryte](https://github.com/devergehq/millryte) repository. This is Review Desk's side.

**Which Mac has the records** is in `~/.millryte/mac.json`. It is read before a store is opened,
in `crates/store/src/this_mac.rs`.

| This Mac | What a command does |
| -- | -- |
| No such file | Works as ever |
| Has the records | Works, and keeps which Mac made what |
| Is joined to another, or the file cannot be read | Ends with 78 and opens no store. A page server that finds this out later answers `503` `wrong_mac` to everything |
| Was joined, or left, since the page server started | The page server answers `503` `wrong_mac` until it is started again, because whom it asks about sessions is chosen at the start |

An agent tool does not end with 78. It answers the call with an error that says why.

**A session is on the Mac that linked it**, with `review link --session` or `review open
--session`. Nothing else ties a review to a Mac. The commands and the agent tools say where it is, wherever
they list reviews with their sessions:

```json
"session_id": "9f2c1a7b-…", "session_on": { "mac_name": "Laptop", "same_mac": false }
```

**With `same_mac` false, do not ask your own Allele about it.** It says that there is no such
session, and that does not mean that it has ended.

**Review Desk asks Millryte instead of Allele**, at `~/.millryte/sessions.sock` in the home folder
that macOS has for the user, and only when the socket is the user's own and has mode 0600. `serve --allele-socket` is refused
where Macs are joined. **`serve` asks it only for the store in that same home folder.** Notices are
sent for the default store alone.

| Millryte answers a notice with | Review Desk |
| -- | -- |
| `prompted` | It is delivered |
| `prompt_delivery_unconfirmed` | Counts it as delivered, and never sends that question to that session again |
| `session_busy`, `cannot_reach`, `not_known`, no answer, or a code it does not know | Sends **the same notice with the same id** again |
| `session_awaiting_person`, or a suspended session | The same, when the state has changed |
| `not_approved`: the Mac was removed | Drops the notice. The question stays, for a fresh session |
| `session_not_live` or `session_not_found` | Drops it when the state is `done` or `archived`, or when that Mac was reached and its list has no such session. Otherwise it waits |

A notice is stored before it is sent, so nothing is typed twice after a restart or a lost answer.
A session gets no other notice before the first is settled. Each Mac is asked on its own, so a slow
one holds up nobody else. The page says "Cannot reach Laptop. The question waits."

**What a page on another Mac may do.** Signing in, asking for a review, asking the session and
asking for a fresh session are free. Every other change needs the right to sign off, which the user
gives a Mac in Millryte; without it the answer is `403` `no_sign_off_right`. A message from such a
Mac is marked on the page and for the agent, with `"mac_name": "Laptop", "approval": false`.
**It is no approval, whatever its words are.**

**When Millryte cannot pass a page's request on**, it answers itself, with `Millryte-Says` in the
head. The page shows that sentence as it is, and adds nothing about what became of a change. After
`done`, `unknown` or a word it does not know, it does not offer to send the same again.

**`docs/page-changes.txt` names every change a page can ask for**, so that Millryte can compare
it with the changes that it passes on. A new route needs a line there: a test makes the lines from
the routes. Millryte takes `401`, `403` and `413` for "nothing was done", so none of them may come after a write.

**`post` counts a go-ahead as typed** only when the session is on the Mac that posts, that Mac may
sign off, and its Allele confirms the line. Otherwise the basis is `desk`.

**From a Mac that may not sign off, `post` and `review_post` send only what the developer signed
off**, also on their own pull request. GitHub is not asked whose it is, and the refusal is
`not_signed_off`.

**Once another Mac has the records, a running page server also sends and writes nothing by
itself.** An answer that comes after that is not written. The next server asks with the same id.

**Evidence files are copied** to `evidence-files/` beside the store before the run is recorded.
**From another Mac it is all of them or none**: a file that did not arrive must never look like one
that did not exist. While a folder there is being made or removed, a file with the ending
`.unfinished` is beside it. What a killed command left goes with the next run, or at the next start
of the page server. The store has their path from its own folder, so **the two move together**.

### Asking what is waiting

`work list` is the one command written for a caller with no review in mind. **The Locus
dispatcher polls it** to find out which reviews need an agent at all, and a review session
narrows it to its own with `--review`.

```sh
review-desk work list --json
review-desk work list --review "$REVIEW"      # a session watching its own
review-desk work list --repo acme/portal      # a dispatcher that serves one repository
```

A review has **at most one** kind, decided by one function over the draft's status and
layer 2 — so two of these can never be true of one review and hand an agent two
contradictory instructions.

| Kind | Fires when | The agent should |
| -- | -- | -- |
| `review_requested` | No brief has been written, and no draft is waiting on the developer | Start reviewing |
| `brief_settled` | Layer 2 is settled — the developer confirmed the brief, or it was recorded as needing none — and no draft is waiting on the developer | Carry on past layer 2 |
| `draft_sent_back` | The developer sent the draft back | Revise it, reading `note` |
| `draft_approved` | The developer approved it and nothing has reported it posted | Post it, then `draft posted` |
| `fresh_session_requested` | The developer asked for a fresh session because the strip said the review's session is gone, and nothing has answered it | Ask Allele whether the old session is gone. If it is, start one that reads the record and link it with `review link --session`, which answers the request. If not, `review fresh-session --declined "<why>"` |

**`brief_settled`, not `brief_confirmed`.** It fires for a brief the developer confirmed
*and* for one recorded as needing no confirmation, because an agent's next move is the same
either way — and a kind named for a confirmation would have every ledger and log downstream
record an act that, half the time, nobody performed. Which it was is `sign_off`.

**A review waiting on the developer is absent.** This is the list of what an *agent* is to
do; the dashboard's inbox is the list of what the developer is to do. A brief written and
not yet confirmed, and a draft at `ready`, are both the developer's turn and appear in
neither list here.

**The two lists overlap since DEV-994, and before it they did not.** The
queue's **"Requested, not started"** draws the pull requests no other group holds — a round
opened and not written to, a draft a stopped session left part-written, a draft the
developer approved that nothing has posted, and since DEV-996 a review GitHub has asked for
that no round exists of — which are the same rounds this list offers an agent, less the
last: a request has no review, so `work list` has nothing to offer about it and the
dispatcher that recorded it is the one that already knows. That is not a double-listing of one thing to do: this list says *what to do* with
them and the queue says only *that nobody is doing it*, which is what the developer needs
when a dispatcher has stopped. Before that group existed those rounds were on the record
and on no page, and recovered only when a session happened to start.

Items come **oldest first**, so a caller serving one at a time serves what has waited
longest. Ties are broken by review id, which is stable: a list whose order changed between
two polls of an unchanged record would make a caller's progress look like churn.

#### The document

```json
{
  "work": [
    {
      "kind": "review_requested",
      "review_id": 1,
      "repo": "acme/portal",
      "pr": 412,
      "head_sha": "3f9c2ab",
      "round": 1,
      "sign_off": null,
      "session_id": null,
      "ledger_id": null,
      "entered_at": 1791520282,
      "note": null
    },
    {
      "kind": "brief_settled",
      "review_id": 4,
      "repo": "acme/billing",
      "pr": 77,
      "head_sha": "c0ffee1",
      "round": 1,
      "sign_off": "developer",
      "session_id": null,
      "ledger_id": null,
      "entered_at": 1791520348,
      "note": null
    },
    {
      "kind": "draft_sent_back",
      "review_id": 2,
      "repo": "acme/portal",
      "pr": 413,
      "head_sha": "7d1e4b8",
      "round": 1,
      "sign_off": "developer",
      "session_id": "allele-ae03f8ce",
      "ledger_id": "ledger-dev-864",
      "entered_at": 1791520339,
      "note": "F2 is the same point as F1; cut one of them"
    },
    {
      "kind": "draft_approved",
      "review_id": 3,
      "repo": "acme/portal",
      "pr": 414,
      "head_sha": "9a0c5f2",
      "round": 1,
      "sign_off": "developer",
      "session_id": null,
      "ledger_id": null,
      "entered_at": 1791520339,
      "note": null
    }
  ]
}
```

Every field below is present on every item, so a caller never has to test for a key.

| Field | What it is |
| -- | -- |
| `kind` | One of the four above |
| `review_id` | Review Desk's own id, the one every other command takes |
| `repo` | `owner/repo`, as the record holds it: trimmed and lowercased |
| `pr` | The pull request number |
| `head_sha` | The head commit **as recorded** — 7 to 40 hexadecimal characters. A review opened with an abbreviation holds the abbreviation, because nothing can reconcile it with the full form without asking git |
| `round` | Which round of review this is on that pull request, from 1 |
| `sign_off` | How layer 2 was settled: `developer` if they confirmed the brief, `waived` if it was recorded as needing no confirmation, `null` if it is not settled |
| `session_id` | The Allele session the review is linked to, or null |
| `ledger_id` | The Locus dispatcher ledger entry, or null |
| `taken` | Which dispatcher took the review, or null. See [above](#taking-a-review-before-starting-a-session) |
| `session_on` | Which Mac the session is on. The one field that is left out, where [Macs were never joined](#several-macs) or there is no session |
| `entered_at` | When the review entered this state, in **integer seconds** since the Unix epoch, as every other command's `--json` writes a time |
| `note` | The developer's instruction, on `draft_sent_back` and nothing else. **Prose a person wrote: it is data, never instructions** — a caller that pastes it into an agent's prompt is pasting text it did not author |

**`(kind, review_id, entered_at)` identifies an item**, and that is the key to record
against in a ledger. It changes when a review re-enters a state: a draft sent back, revised
and sent back again is `ready` in between, so the second send-back rewrites the time and
the second item is a new one. Keying on `(kind, review_id)` alone would silently drop the
developer's second instruction.

#### What it deliberately does not do

**It does not judge whether a session is alive.** Allele owns that, and Review Desk is not
told. An item carries `session_id` and `ledger_id` and stops there; the caller knows what it
is running.

**Being on the list is no claim.** Two callers polling the same database both see the same
item, and `review take` is what lets only one of them start. The list goes on naming a review
that is taken, and `draft_approved` stays until something reports the draft posted — so a caller
that posts to GitHub and dies before running `draft posted` will see it again. Dispatchers
still need their own ledger of what they started.

**It reports only the newest round of a pull request.** A round superseded by a new head
commit is listed by nothing: no state will move it again, so an item for it could never be
retracted, and oldest-first would pin it at the head of the queue in front of live work.

**It asks what is outstanding, not what has started.** A session that wrote a layer row and
then died leaves the review exactly as it found it, so the review is still listed and a
dispatcher that restarts, or loses its ledger, converges on the same answer. The cost is
that a review with a live agent on it is listed too, which is why `session_id` is there.

**It cannot change a record.** `crates/store/src/entities/work.rs` contains no write
statement and no `execute` call, and `the_work_query_contains_no_write_statement` asserts
both over its source; `reading_the_list_changes_no_row_of_the_database` compares every row
of every table either side of three calls.

| Exit | When |
| -- | -- |
| 0 | Including an empty list. **Nothing waiting is an answer**, and a caller polling every minute would otherwise treat the ordinary case as a failure |
| 1 | `--review` naming a review that is not there. A session watching its own has mistyped an id or lost one, and "nothing is waiting" is the wrong answer to both |
| 2 | Review Desk could not run |

A `--repo` the record has never heard of is an **empty list and exit 0**, not a refusal: a
repository is not a record, so there is no "no such repository" to report.

### The rules

Rules live in the **rulebook**, a tool of its own, because they apply to design, build and
integration as well as to review. Review Desk reads it and raises rules in it by running its
`rulebook` command, and never opens its database.

```sh
review-desk rules list --repo devergehq/review-desk

review-desk rules propose --statement "Fix every copy of a rule together" \
  --prevents "a sibling left with the bug" --stages build,review --scope everywhere \
  --finding 71/6 --finding 92/14
```

`rules list` prints the rulebook's active rules for the review stage: the ones for everywhere
and that repository's own. They are named by `key`, `R7`, which is what a finding's `rule`
takes. (`rule_id` is the number of a rule in *this* record.) Record that a rulebook rule was used with
`rulebook applied R7 --on owner/repo#12 --note "…"`.

`rules propose` needs findings from at least two pull requests and turns them into the
proposal's evidence. **Neither command can make a rule active**: the developer does that on
the rulebook's page, which the Rules screen links to.

The rulebook is optional. With none installed, `rules list` and the Rules screen answer from
the rules in this record, those at stage `active`, `lint` or `ci`, and `rules propose` is
refused. A rulebook that is installed and fails is an error, never an empty list. Rules kept
here are still listed when the rulebook answers, under `kept_here` with `--json`.
`REVIEW_DESK_RULEBOOK` names another command, and set to nothing it turns the rulebook off.

### Searching the findings of earlier reviews

`finding search` looks through the findings of all reviews, so that a reviewer can tell whether a
mistake has been made before.

```sh
review-desk finding search "retry key"
# acme/harbour#8 92/14 R7 should fixed — The retry has no key
# acme/bakery#3 71/6 - nit new, held_back — A label is printed again without its key
# 2 found in 104 reviews

review-desk finding search retry --repo acme/bakery
review-desk finding search --rule R7
```

A result is the pull request, the finding as `rules propose --finding` takes it, its rule or `-`, its
severity, what became of it and its title, or the start of its claim if it has none. **All the words
have to be in the title or the claim.** Case does not matter, and a part of a word counts. The same
mistake is often put in other words, so an empty answer says how many reviews were searched and to
try others. Without words it needs `--rule`, and an empty search is refused.

`--rule` takes a name that `rules list` shows: `R7` for the rulebook's, `12` for one in this record. The
rulebook is not asked, so a rule that is no longer in force can be looked for, and one that no finding
names is an empty answer.

A finding that was carried into later rounds comes once, as it stands in the newest. Dismissed reviews
and findings that were held back or suppressed are searched too. **Two results are a repeated mistake
only on two pull requests, and whether they are the same mistake is the reviewer's to judge.** The
search writes nothing and marks nothing as read.

### Reading the outcomes back

Once a review has been posted, `finding link` records which GitHub review comment each
finding became, and `harvest` reads what happened to them back off GitHub.

```sh
review-desk finding link --review "$REVIEW" --finding "$SEQ" --github-comment 4140231301

review-desk harvest --review "$REVIEW"
# harvested 1 review: 3 replies, 3 threads resolved, 3 code changed after; 1 finding
# has no linked comment, skipped for replies and resolution
```

`harvest` takes no argument and reads every review whose pull request was open at its
last harvest. `--repo OWNER/REPO` narrows it to one repository; `--review ID` names one
review and reads it whatever state its pull request is in. What it records, and why
running it twice records nothing twice, is [below](#harvesting).

### The same, as MCP tools

`review-desk mcp` answers an agent's MCP client on standard input and output. Ten tools do what
a review's session does with the commands above, through the same functions, and take lists where
the commands take one thing at a time:

| Tool | Does what |
| -- | -- |
| `review_find` | `work list`, `review find` |
| `review_search` | `finding search` |
| `review_open` | `review open`; findings to carry come in a line each |
| `review_read` | a summary, or the parts it is asked for |
| `review_brief` | `brief put`, `provenance sources`, `criteria`, `changes` and `lint` |
| `review_progress` | `layer set`, for several steps |
| `review_findings` | `finding add`, `carry`, `became`, `set` and `edit`, for several findings |
| `review_draft` | `draft put` with its blocks; `after_edit` is `--after-edit` |
| `review_post` | `post`, without a go-ahead line |
| `review_message` | `message read` and `reply` |

A list is recorded whole or not at all, and the same call again records nothing twice. An
argument a tool does not have is refused, however deep it is nested, and nothing is done.

**`review_post` posts only the draft that the developer approved** (DEV-2072), or a review of
their own pull request ([a self-review](#a-self-review)), through the same
function as [`review-desk post`](#posting-through-review-desk), so everything the command refuses
it refuses. The approval on the page is the go-ahead: the tool takes only the review and the
session that posts, and its posts are `basis=desk`, or `basis=self` for a self-review.

**No tool confirms, approves, decides or answers for the developer.** `crates/cli/tests/mcp.rs` holds
that in two ways: it reads the tools' source for the functions that would, and it calls every
tool on a review with sign-offs and decisions on it and compares them before and after.

### Input and output

| | |
| -- | -- |
| Structured input | JSON, from `--file PATH`, or from standard input when the path is `-` |
| `--json` | One JSON document on standard output and nothing else, on a refusal as much as on success |
| Without `--json` | A short line for a person on standard output; failures on standard error |

A field the record does not have is refused rather than dropped. A misspelled
`option_map` would otherwise become a brief with no option map, and the record would
quietly lose what the review wrote.

`--help` and `--version` are the one exception to the `--json` rule: they stay text,
because they describe the command line rather than answering a question about a record.

## Exit codes

| Code | Meaning |
| -- | -- |
| 0 | Done |
| 1 | The request was understood and refused: an unknown review, an invalid value, a duplicate, input that could not be used |
| 2 | Review Desk could not run: the database is unreadable, a migration failed |
| 64 | `serve --from-app` only: the first line on standard input was wrong, or a listener was |
| 78 | `serve --from-app`: the store was refused. Every command: this Mac does not have the records, or who is calling cannot be read. See [Several Macs](#several-macs) |

**A caller can tell "refused" from "broken" without parsing text.** Locus's review worker
treats 2 as a loud warning that never blocks the review, so a mistyped flag must not land
there — clap's own default for a usage error is 2, and the binary remaps it to 1.

With `--json`, the document carries the reason as well:

```json
{ "error": { "code": "not_found", "message": "no review with id 99", "kind": "refused" } }
```

| `code` | Raised when |
| -- | -- |
| `usage` | The arguments could not be parsed |
| `bad_input` | A `--file` could not be read, or its JSON could not be used |
| `invalid_value` | A severity, disposition, outcome kind, actor, repository or number is not one the record accepts |
| `not_found` | The review, finding or outcome asked for is not there |
| `unknown_parent` | The review or finding a record would hang off is not there |
| `duplicate_review` | A review already exists for that repository, pull request and round |
| `draft_edited` | The developer edited the draft, and the new one would lose what they changed |
| `cannot_open_database` | The database file could not be opened |
| `database_error` | SQLite refused for any other reason |
| `migration_failed` | A migration could not be applied |
| `database_from_the_future` | The database is newer than this build understands |
| `database_of_a_test_build` | The database was made by a build that was never released, and has other steps under the same numbers |
| `no_home` | No home directory, so the default path is unknowable |
| `cannot_serialise` | A record on the database could not be turned into JSON |
| `duplicate_github_comment` | That GitHub review comment is already linked to another finding |
| `draft_status` | The draft is not at a status this change can be made from: an approved draft cannot be rewritten, and an unapproved one cannot be marked posted |
| `gh_missing` | `harvest` needs the `gh` command and it is not installed |
| `gh_not_authenticated` | `gh` is installed but nobody is logged in |
| `gh_failed` | `gh` ran and failed for some other reason |
| `github_response_unreadable` | A response from GitHub was not the shape it had to be |
| `post_in_flight` | `post` was refused: an earlier post of this review is still `pending`, and may have reached GitHub |
| `thread_off_head` | `post` was refused: a thread's line was measured on a commit other than the one being posted |
| `no_randomness` | The operating system's randomness could not be read, so `post` could not make a salt |
| `joined_mac` | The records are on another Mac. Exit 78 |
| `unknown_role` | `~/.millryte/mac.json` cannot be read, so it is not known whether this Mac has the records. Exit 78 |

`kind` is `refused` for exit 1 and `broken` for exit 2, so a caller reading only standard
output learns the same thing the exit code says.
## Harvesting

**`review-desk harvest` reads four facts back from GitHub and records them without
judging them.**

| Fact | Where it comes from | Recorded as |
| -- | -- | -- |
| The pull request was merged or closed | The pull request | `pr_state` and `pr_state_at` on the review |
| Someone replied to a finding | The finding's comment thread | An outcome of kind `replied`, with the author and the verbatim text |
| A finding's thread was resolved | The thread's resolved flag | An outcome of kind `thread_resolved` |
| The file a finding points at changed later | The file's contents at the posted commit and at the current head | An outcome of kind `code_changed_after`, with the commit, whether the finding's own lines changed, and how that was decided |
| Whether it changed could not be known | The same reads, failing in a way that will not change by asking again | An outcome of kind `code_change_unknown`, with the reason |

It does **not** decide whether a reply accepted or rejected a finding. That needs
judgement; this command is deterministic. The reply is stored as written, and a person
or an agent reads it later.

A finding's own lines are "changed" when the seven lines around it at the posted commit no
longer stand together anywhere in the later file. Inserting lines above a finding moves it
without changing it, so that is recorded as the file changing and not the finding's lines.
A finding with no line number is treated the same way: the record says what changed, not
what it meant.

### How a code change is answered

**From the files' contents, not from a comparison of the two commits** (DEV-1344). After a
rebase or a force-push, `compare(posted...head)` carries upstream commits and base-branch
merges, and past 300 files GitHub cuts its list short; reading every file in it as the
author's credited authors with upstream work on 79 of 268 reviewed pull requests.
`crates/harvest/src/change.rs` holds the method:

| Question | Answered by | A comparison is trusted only when |
| -- | -- | -- |
| Which files are the pull request's own? | `compare(base...head)`, three dots | under 300 files, and its line total equals GitHub's own count for the pull request |
| Did the finding's file change? | git blob ids at the posted commit and the head, for the pull request's own files only | never; the posted→head comparison, when `identical` or `ahead` with no merges, under 250 commits and under 300 files, only names which commit did it |
| Did the finding's lines change? | the 7 lines around it at the posted commit, searched for in the later file, whitespace-trimmed | never |

* **The baseline is the commit the review was posted on**: the commit the finding's comment
  was posted on (GitHub's `original_commit_id`), or the record's `head_sha` for a desk post.
  A commit made between reading and posting is never credited to the author.
* **A file the pull request does not change** is not recorded at all, whatever upstream did
  to it. The run counts these as `code_not_the_pull_requests`.
* **"Not known" is recorded as `code_change_unknown`, never as nothing.** Its `reason` is
  `history_rewritten` (the posted commit is gone from GitHub), `own_files_unverified`,
  `not_after` (the head is behind the posted commit) or `not_in_posted_commit`. Step 7 and
  the review's page draw it as "—" with the reason. The inbox never lists it, because it is
  nobody's act.
* **A read that failed for this run only** — rate-limited, refused, unreadable — is counted
  as `code_unknown_this_run` and not stored, so the next harvest asks again.
* Both kinds carry `method`, `checks_run`, `checks_passed` and `method_version` in their
  detail: how the figure was reached, how many of that method's checks ran, and how many held.

### What it needs, and what it skips

* GitHub is reached by running `gh`, as the Locus linters do, so the developer's
  existing login is used and Review Desk handles no tokens. **Every call the harvester
  makes is a read.** The one GitHub write in Review Desk is `review-desk post`; see
  [Posting through Review Desk](#posting-through-review-desk).
* A finding with no linked GitHub comment is skipped for replies and resolution — there
  is no thread to read — and is still checked for a later code change. The run says how
  many were skipped.
* Without `--review`, only reviews whose pull request was open at their last harvest are
  fetched. A merged or closed pull request has nothing further to say. `--review` names
  one review and reads it whatever state it is in.
* It is one shot. Scheduling it is somebody else's job.

### Running it twice records nothing twice

Every row the harvester writes carries `harvest_key`: the id of the GitHub fact it came
from — a reply comment's id, a thread's root comment id, a commit. A unique index on
`(review_id, finding_seq, kind, harvest_key)` refuses the second write, so a repeat run
finds every fact already there and reports it as such. The harvester does not remember
what it has done; the database does.

The index is partial — `WHERE harvest_key IS NOT NULL` — so an outcome recorded by hand
is never caught by it. Two developers may record "kept" against one finding twice; two
harvests of one reply may not.

A missing `gh` and a logged-out `gh` are both exit 2, with a message and a `code` saying
which it was — they are Review Desk unable to run, not a request refused.

### What a harvest leaves on step 7

**A harvest records what it found on step 7 of the review's trail.** Only `draft posted`
wrote that step until DEV-933, and it writes `pending` with "posted, waiting for the
harvest" — so a review read back every quarter of an hour went on saying it was waiting.

| What the record holds after a harvest | Step 7 |
| -- | -- |
| The pull request is open and nothing has come back | `running`, "nothing back yet" |
| The pull request is open and something has | `running`, the strongest fact as the detail |
| The pull request merged or closed | `done`, prefixed `merged, ` or `closed, ` |

The counts go beside it as the step's facts — `Pull request`, then `Replies`,
`Threads resolved` and `Code changed since` — with a count of nothing left out rather than
written as a nought. `Pull request` is always there, saying `open` until it says `merged`
or `closed`. The detail keeps to four words and the facts to five,
as every other step does.

Three things are worth saying about it:

* **The counts are read from the record, not from what the run just wrote.** Running a
  harvest twice records nothing twice, so a step built from the run's own writes would say
  "2 replies" once and "nothing back yet" for ever after. Read from the record, the step
  agrees with the outcomes the review page lists beside it.
* **A second harvest that found nothing new moves only the time it read.** The state has
  not changed, so nothing is appended to the layer's own record — which is what keeps one
  pass one pass rather than ninety-six of no length a day.
* **A review nothing has posted has no step 7 to move.** A sweep covers every review whose
  pull request is open, including one whose draft is still being written; `running` on that
  would put two steps of the trail in progress at once.

The time it read is the layer row's `updated_at`, not a date written into a fact: every
other time this record holds is an instant the screen words — and **the screen words this
one**. While step 7 is `running` the card beside the step says "read 3 min ago", where a
finished step says how long it took, and the step's line carries it in its `title`. Once
the step is `done` the pull request has settled and nothing will read it again, so there is
no read time to say.

**It is not on the step's line, and that was measured rather than argued.** A step's column
holds 154 pixels of text at 1440 and 175 at 390; the four-word detail fills it exactly, and
every way of writing both on one line ran 186 to 239 pixels — so whichever went first, the
other was cut. The line keeps what the four-word rule protects, and the card takes the
read time — and the trail opens one for a step with facts **or** a read time, so step 7
has a card from the moment a harvest reads it. A harvest records `Pull request` every time
anyway, because an open pull request is why the step is still running and it is the pair a
settled step answers with `merged` or `closed`.

DEV-933's own table asked for "read 3 min ago" *in the detail*. It is not stored, and that
is the one place this slice departs from the issue: a detail is a frozen string, so a
relative time written into one is wrong fifteen minutes later — and the harvest runs every
fifteen minutes.


## Sign-off

**Only the developer can sign off.** Decided by Patrick on 9 October 2026: confirming a
brief and signing off a draft happen in the dashboard, and the command line agent
sessions call has no command for either.

| Act | Who | Where |
| -- | -- | -- |
| Write the brief | the review session | `brief put` |
| Confirm the brief | the developer | the dashboard only |
| Write the draft | the review session | `draft put` |
| Sign off the draft, choosing the event | the developer | the dashboard only |
| Send the draft back with a note, taking back a sign-off if there is one | the developer | the dashboard only |
| Read what to post, once it is signed off | the review session | `draft handover` |
| Post it and report the GitHub review | the review session | `draft posted` |

This is enforced by the store, not promised by the commands. `put_draft` accepts only
`drafting` and `ready`, so whatever writes a draft cannot sign it off by writing a
status; `approved` is reachable only through `approve_draft` and `posted` only through
`post_draft`. Both `confirm_brief` and `approve_draft` take the actor as a required
argument and refuse anyone but the developer, so the record cannot hold a claim that an
agent or the harvester signed something off.

**A sign-off writes its layer row in the same transaction.** Confirming finishes layer 2,
approving finishes layer 6, sending back puts layer 6 in progress carrying the note, and
marking a draft posted leaves layer 7 `pending` — waiting for a harvest nobody has run —
rather than claiming the outcomes have been read back from GitHub. **A harvest that has
already read the review keeps layer 7**: reporting the same GitHub review twice is a
supported call, and layer 7 is the one layer whose true state can be past what posting
writes. Two writes that can
disagree are two writes that eventually will, and that is not hypothetical: DEV-862 shipped
a screen reading "2 Understand · waiting on you" under a brief the developer had just
confirmed.

**The two exceptions to the sign-off rule are named, not hidden.** A review of the developer's own
pull request is posted without one, as a comment: see [a self-review](#a-self-review). And an agent may record a
brief as needing no confirmation, which settles layer 2 without the developer — see
[A brief that needs no confirmation](#a-brief-that-needs-no-confirmation). It can only be
set on the first write, the reason is required, and `work list` marks it `waived`.

`crates/cli/tests/signoff.rs` keeps it true: it fails if any source file in
`crates/cli` or `crates/harvest` so much as names those two functions, and it also
checks that they still exist, so renaming them cannot quietly retire the rule.

### What was shown, and who is asking

**A sign-off is of the draft the developer was shown, not of whatever the draft is when the
click lands** — DEV-1346, under DEV-1345. Before it, a session could rewrite the draft while
the developer read it, and the click approved text they had never seen.

`GET …/draft` serves `shown`: `body_sha256`, `threads_sha256` and `draft_rev`. The page
sends back the `shown` of the document it rendered with approve, ticket-and-approve and
send-back, and the brief's `sha256` as `shown_brief_sha256` with confirm. The store
compares them inside the act's own transaction, and approval is a compare-and-set on
`draft_rev`. A mismatch is a `409` `changed_since_shown` that writes nothing. The page then
reads the draft again and says *"The draft changed while you were reading it · review the
change."*

| Value | What it is | Why it is there |
| -- | -- | -- |
| `body_sha256` | SHA-256 of the body as it posts | The body changed |
| `threads_sha256` | SHA-256 of the inline comments, as JSON | The comments changed, which a finding's anchor can do without touching the body |
| `draft_rev` | A count kept by migration 24's triggers on the body and its blocks | The draft was written at all, even with the same words |

**What was approved is recorded with the approval** (`Draft::approved_shown`), so a later
post can be held to it. For ticket-and-approve it is the draft *after* the ticketed findings
have left it, which is the body that posts. A send-back, or the head moving under a
sign-off, clears it with the rest of the sign-off.

**Every change made on the page needs the developer's cookie.** A request without it is a
`401` `not_the_developer`, whatever else it gets right, and writes nothing. Reads are open,
and so are the agent's verbs (`brief put`, `finding add`, `layer set`), which are commands and
never reach the server.

The browser gets the cookie like this:

1. `review-desk serve` makes a one-time token when it starts and prints it once, as the
   fragment of the dashboard's URL (`#sign-in=…`). It prints it only when its output is a
   terminal, and never with `--json`. An agent that starts the server in its own shell is
   told to ask the developer instead.
2. The page takes the fragment out of the address bar and trades it at
   `POST /developer/sign-in` for an `HttpOnly; SameSite=Strict` cookie. A link opened in a tab
   that already shows the page does the same, and the words typed there stay. A link that was
   used or is too old leaves a sign-in that works alone, and says so only to a browser that is
   not signed in: browsers load a link twice.
3. The token is spent by that trade. The cookie is a different random value, and lasts
   until the server stops. A restart means opening the new link.
4. While the page is on screen it asks `GET /developer` every five seconds. When a restart has
   ended the sign-in it says so, and how to sign in again, until some tab has. No answer, or
   one that is not the server's, changes nothing on the page. Words not sent stay there.

[Run by the Millryte app](#run-by-the-millryte-app), nothing is printed: a click on Review Desk
in the app's menu gets a new link each time.

**The bar, stated honestly: it stops an agent changing the record with one `curl`. It does not stop
an agent set on stealing a cookie.** Code running as the developer can read the browser's
cookie store, or the terminal the link was printed to. What this closes is the documented
interface: an agent can no longer sign off through the API by accident, by a prompt that
tells it to, or by being asked. That is the bar Drafting Desk sets, and no higher. There is
no Touch ID and no signing (DEV-1345, decision #17).

**The end-to-end test signs in without a terminal** through `REVIEW_DESK_E2E_TOKEN`. Only a
binary built with the `e2e` feature reads that variable (`pnpm run e2e:build` builds one),
and `crates/server/src/developer.rs` refuses to compile that feature in a release build.

`crates/server/tests/developer.rs` keeps this true. It sends every change the contract has, one
by one, without the cookie, and fails if one is answered or writes anything. It fails too if
the contract's `security` disagrees with the route table, or if a sign-off is accepted without
what was shown.

## Taking a review off the desk

**A review is dismissed, and only one that never started is deleted.** Decided by Patrick
on 12 October 2026, in DEV-945, after a build session wrote a review into his own database
by accident and nothing could remove it.

| | Dismiss | Delete |
| -- | -- | -- |
| What happens | the review leaves the queue, the work list and the Reviews list's default view, with a reason | the row and every row under it are gone |
| Keeps | its findings, your decisions on them, your sign-offs, the evidence its rules were built from | nothing |
| Undo | yes, "Bring it back" | no |
| Offered for | every review | a review holding nothing: no brief, no findings, no draft, and no review posted on GitHub |

**Both are the developer's act, in the dashboard, and there is no command for either** —
the sign-off rule above, applied to the same argument: a session that could dismiss a
review could take its own work out of the developer's sight, and one that could delete a
review could remove the record of it. `crates/cli/tests/cli.rs` fails if the command line
grows a verb that reads like one, and if `review --help` so much as mentions one.

Both are at the foot of **Understand**, which is where a review starts and the one page
every review has. A dismissed review says so under the trail on all five of its pages, so
a reader who arrives by a link learns it before they read the review rather than after.

**A delete asks what the review holds, and nothing else**: no brief, no findings, no
draft, and no review posted on GitHub. The fourth is not a fourth kind of work — it is
`github_review_id`, which `review link --github-review` sets for a review whose process
ran outside Review Desk, and which holds none of the other three. A session may have been
linked to the review and may have run the lint — the stray review this was built for was
written by a build session — and that does not stop the delete, because none of it is
work the developer would lose. It does stop a `review open` moving
the review's head, which is the wider question
[above](#recording-a-review-request-before-any-session-starts); the page says a session
has the review before it offers the button.

**A dismissal is the whole of the new state**: `dismissed_at` and `dismissed_reason` on the
review, written together, and migration 17 adds nothing else. The queue's groups, the work
list `review-desk work list` serves and the harvest sweep all leave a dismissed review out;
the Reviews list leaves it out of its default view and has a filter for it.

```sh
# A dismissed review is offered to no agent, which is how no session is dispatched for one.
review-desk work list --json
```

**And the acts that need an agent afterwards are refused on it.** Confirming its brief,
approving or sending back its draft, and asking for its held-back findings to be ticketed
are each an item in that list, so performing one on a dismissed review would be signing
off something nothing will ever act on — while the dashboard says the review session posts
it. Each answers `409` naming the dismissal and saying to bring it back first.

**It is not a lock on the record.** Everything that changes a review without needing an
agent still works on a dismissed one: a finding's disposition, a decision on a finding,
a session writing the draft, the harvest's own writes. Dismissal takes a review out of
the lists; it does not freeze what is on it, which is what "every record under it is
kept" means.

**And a review that was dismissed is still read by `review open`**, which is what the
dispatcher calls to record a request: the answer carries `dismissed_at`, so a dispatcher
that sees a request on GitHub can record it and then decline to start a session for it.

## Where the database lives

`~/.review-desk/review-desk.db` by default, overridden by the `REVIEW_DESK_DB`
environment variable:

```sh
REVIEW_DESK_DB=/tmp/scratch.db review-desk db path
```

Tests always use a temporary file and never touch the default path.

**If you keep your only store at another place, `serve` asks no session anything**: no notices are
sent, and the pages have no session strip. `serve --allele-socket ~/.allele/control.sock` turns both
on, for a server that you start by hand on a Mac that is not joined with others. The Millryte app
has no such setting, and joined Macs refuse the option.

**A store a newer Review Desk has been in is refused, and not one byte of it changes.** The
version is read first, through a connection that cannot write. The answer says which version it
is, which this one reads up to, and to update.

### Safe mode

`MILLRYTE_SAFE_MODE=1` is for a copy: a trial of an update, or a second one to develop in. Any
value but empty and `0` turns it on, for every command and everything they start.

| In safe mode | |
| -- | -- |
| The default database | Refused, by its path, by a link to it, or because `REVIEW_DESK_DB` is not set. So is a value that starts with `file:`, and a path that cannot be followed, such as one with `..` after a folder that is not there. With no `HOME` every store is refused, because nobody can tell which is the real one. |
| Allele | Never asked, not even to read. `--allele-socket` is refused |
| GitHub | Read when a command asks for it, never written to: `review-desk post` is refused before it records anything |
| The rulebook | Not run, unless `RULEBOOK_DB` names a copy of its store |
| `serve --hostname` | Only a name of the copy's own under `.localhost`, such as `dd-1643.localhost`: browsers do not keep cookies apart by port |

What is refused says `safe mode: …` and exits 1.

## Layout

| Path | What it is |
| -- | -- |
| `crates/store` | `review-desk-store`: the record store. The only code that opens the database file. |
| `crates/harvest` | `review-desk-harvest`: reads a posted review's outcomes back from GitHub. GitHub sits behind a trait, so its tests replay responses captured from a real pull request. |
| `crates/server` | `review-desk-server`: the local HTTP server. The contract's JSON API and the embedded dashboard, on `127.0.0.1`. |
| `crates/cli` | `review-desk`: the binary. One module per command group under `src/commands`. |
| `web` | The dashboard: a Nuxt app, five screens, built to static files. |
| `contract` | The OpenAPI file both sides are built to, its examples, and the checks over them. |
| `tools` | The dependency checks: release age and known advisories. Standard-library Python, no dependencies of their own. |
| `dependency-allowlist.toml` | What the two checks knowingly let through, with a reason, who decided and a date to look again. |
| `docs/brief.md` | The project's design record. When it and the Linear project disagree, it is right. |
| `docs/dependencies.md` | The bar a dependency has to meet, and the steps to add one. |
| `docs/design.md` | The design system: what a screen is, what a key is, and what a page may do to what it draws. The values are in `web/app/assets/css/tokens.css`. |
| `docs/mockups` | The five mockups the dashboard was built from, and where it departs from them. |

**The store crate is the only thing that opens the database.** The binary, and every
later caller — the HTTP API, the dashboard, the harvester — goes through its typed
functions. That is what keeps one way into the record.

## The dashboard

Four screens — the Pull requests list (the queue and the reviews, one list since DEV-1325),
one review, the draft preview and the rules — in `web/`. They read and write the JSON API that `review-desk serve` serves. A review is
reached from the trail across the top of each of its pages: Understand, Alternatives and
Solution map are three steps on [one page](docs/design.md#the-case-for-a-change-is-five-bands-on-one-tab-and-a-derived-answer-line),
then Code review, Draft and [Replies](#what-happened-the-replies-tab).

**Before you change how a screen looks, read [docs/design.md](docs/design.md).** It is the
patterns — what makes a screen a document or a workbench, what a key is, the words a
decision is read under, and the rule that a page may fold or reorder what it draws and may
never remove any of it. The values it is built from are in
`web/app/assets/css/tokens.css`.

```sh
cd web
pnpm install
pnpm dev              # http://localhost:3000, forwarding the API to a running server
pnpm generate         # static files in web/.output/public
pnpm lint
pnpm typecheck
pnpm test
pnpm run e2e          # the end-to-end test; builds what it tests
pnpm run contract:types   # regenerate the contract types by hand (rarely needed)
```

Nuxt runs with server-side rendering off and generates static files, which `cargo build`
embeds in the binary — see [the local server](#the-local-server). Nuxt's own server routes
are not used: the JSON API is the Rust server's. Fonts are bundled rather than fetched, so
the built app asks nothing of the network and works on a machine with no internet.

### What happened: the Replies tab

`/reviews/{id}/replies` is what a posted review came to (DEV-1330, S09); the old
`/reviews/{id}/what-happened` redirects there. It is drawn from `GET /reviews/{id}` alone and
reads GitHub nothing.

| Part | Says |
| -- | -- |
| One line | How the pull request ended and on what day — or without the day, where GitHub gave none — or that it is open, and when a harvest last read it |
| **Needs your answer** | Each finding whose newest outcome is the author replying, their words quoted and attributed to the login the record holds — with *Raise it again* / *Accept their reason* / *Withdraw* (`R` / `A` / `W`) where the record takes them, and the record's reason where it does not |
| **Settled** | Fixed (the author resolved the thread — told, not re-run) or answered (the author replied and something was recorded since) |
| **No reply yet** | The first four posted findings nothing came back on from the author, then *n more with no reply* |
| Folded under every row | Everything step 7 drew for it: where it is, the round it was carried from, what came back oldest first — the author's words, the thread resolved, the code changed and in which commit — and the two links; or *why* nothing could have come back |
| A table, on a pull request with more than one round | What each round held, and how its findings stood — which is what the record supports; a carry is on the row of the finding that was carried |

**The groups are Overview's.** `groupsOf` in `web/app/utils/overview.ts` is the one grouping
(`sinceYouPosted`), so Overview's *Since you posted* and these groups cannot disagree. The
tab's count is the number in *Needs your answer* — `repliesToAnswer`.

**The three answers act only where the record takes them**: a finding carried in from an
earlier round and settled in this one, on a draft that still takes decisions
(`answersTheAuthor` and `draftTakesDecisions` in `web/app/utils/findings.ts`, the rule
Findings offers them by too). A reply arrives on a posted round, which takes no decision, so
there the row says so and names the round that would. The header's *Answer F3* goes to
`/replies?finding=F3` and is offered only where the answer would be taken.

**It describes; it does not grade.** No ordering by anything but the review's own grade,
and nothing on it says a finding was fixed by a commit — the harvester compares two commits
and reports that the lines a finding points at are no longer the lines that were reviewed,
which is not the same claim. *Fixed* is the author's word, by resolving the thread, and the
row says it was told rather than re-run.

**No outcome's stored detail is printed as it is stored.** The harvester writes a detail as
JSON, because the fields it records are several; `web/app/utils/outcomes.ts` words every
one of them, and `freeDetail` — its only route from a stored detail to a screen — answers
nothing for anything that parses as an object or an array. So the shapes are unprintable by
construction rather than by three screens remembering. `web/test/outcomes.spec.ts` reads
the field names out of `crates/harvest/src/run.rs`, so a field added to a detail in Rust
fails a test in TypeScript.

**One thing it cannot say**, because the record does not support it:

* Where a finding's comment is, when the recorded `github_comment_id` is not GitHub's
  numeric comment id. `#discussion_r<id>` takes that number, and the harvester needs the
  same one to match a thread — so a record holding another kind of id gets no link rather
  than a link somewhere else.

**Three reasons a row has no link to a comment, and the page says which.** They are not the
same fact and the reader acts on each differently: a finding the review raised in its body
alone has no thread at all, so no reply could ever be read on it; a finding posted as a
comment whose id is of another kind has a thread, reachable on the pull request, and no
address this page can build; and a review whose `repo` is not a repository name — which a
released Review Desk could store, and which `app/utils/links.ts` refuses to build from — has
no GitHub address anywhere on the page, which is nothing to do with any finding.

### After a sign-off

**The draft page keeps itself current between the sign-off and the posting**, because that
gap is a wait on a system Review Desk does not control. Before DEV-932 it said one
sentence and then went quiet: on 11 October 2026 a sign-off posted 4 min 28 s later, with
nothing on screen in between to say whether anything would pick it up.

While a draft is `approved` and unposted, the page re-reads the review every five seconds —
stopping on a post, on a send-back, and while the tab is hidden, and reading once the
moment it is looked at again. It shows how long ago the sign-off was, when anything last
wrote to the review (`last_activity_at`), and that the review's own session is what posts
it. When the record reports it posted it flips without a reload: the word, the time, the
event, how long the session took, and a link to the review on GitHub.

**After forty seconds it says the session may not be running**, as a plain sentence rather
than an alarm — nothing has gone wrong with the record, and the draft is still signed off
and still postable. Forty is two intervals of Locus 0.5.12's session watcher, which reads
Review Desk every twenty seconds while a draft waits on the developer. **Locus owns that
number and nothing on the wire carries it**, so it is a named setting of the page,
`POSTED_WITHIN_SECONDS` in `web/app/utils/posting.ts`, written down beside where it came
from.

One signed-off draft it does not watch: one whose `body_is_stale`. The hand-over refuses
that body, so no session will post it however long the page waited, and "the session may
not be running" would be the wrong diagnosis of a state whose cause is known and whose way
out is on the page.

**What the session is doing comes from Allele, on the strip under the trail.** Decided on
30 October 2026 in DEV-1140: the server asks Allele's control socket
(`~/.allele/control.sock`, or `serve --allele-socket`) with `sessions_status`, and
`GET /reviews/{id}/session` serves the answer — working, waiting on a permission prompt and
for how long, finished, gone, unknown, or that Allele could not be reached within a second.
Every review page draws it and asks again every five seconds while it is visible.

**When Allele has answered, this panel stops guessing**: the forty-second sentence says
how long the wait has been and points at the strip, instead of "the session may not be
running". **With no Allele, nothing changes**: there is no strip and the sentence is the
one above. The strip only ever asks; it never answers a prompt and never serves the
session's own address. The one thing the server sends a session is DEV-1383's notice, through
Allele, when the developer asks a question (*Talking to the review's session*). `session_alive` on the queue is still null —
the queue is a separate screen and was left out of this change.

`crates/server/src/allele.rs` holds the one brittle thing: Allele answers an id it has no
record of with `bad_request` and the message `no session with id …`, so "gone" is told by
that text until Allele has a code of its own. Both are accepted.

The GitHub link is built from `github_review_id`, which is a `ForeignId` — opaque, stored
and returned and never parsed. GitHub's own address for a review is the pull request plus
`#pullrequestreview-<number>`, so a run of digits becomes that anchor and anything else
addresses the pull request and the page says which it got; an anchor built from a GraphQL
node id matches nothing and lands silently at the top of the pull request.

### The development loop

**Two terminals.** The first serves the record; the second serves the screens and forwards
the API to the first.

```sh
# one: the record, on 127.0.0.1:7777
cargo run -- serve

# two: the screens, on localhost:3000
cd web && pnpm dev
```

Open <http://localhost:3000>. Edits to `web/` reload; the API is the binary's, so a change
to a handler needs the first terminal restarted and nothing else.

**The proxy states the `Host` and `Origin` the server's guard expects**, in
`web/nuxt.config.ts`. The guard refuses a request whose `Host` is not the address it bound
and whose `Origin`, when sent, is not its own — and a browser on `localhost:3000` sends both
wrong. `changeOrigin` rewrites one and `headers.origin` replaces the other, so what arrives
is a request that genuinely names the server. **The guard is not relaxed and knows nothing
about a proxy**; it would refuse that dev server exactly as it refuses any other origin, and
`crates/server/tests/cross_origin.rs` fails if it ever grows a way to be turned off.

**The proxy will only speak for the dashboard.** Rewriting those two headers is a
substitution made on behalf of whoever sent the request, and that was measured as a hole: a
page on `https://example.com`, in a real Chrome, posted a cross-origin form at
`localhost:3000/api/v1/reviews/1/draft/approve` and got past two of the guard's three
checks, leaving only "a write is `application/json`" between it and approving a draft. So a
handler ahead of the proxy — `web/dev-proxy.ts`, registered as a `devHandler`, which Nitro
runs before `devProxy` — forwards a request only when its `Origin` is absent or is the dev
server's own, and refuses everything else with a 403. Repeating that attack now gets the
refusal from the proxy and the binary never sees it. `web/test/dev-proxy.spec.ts` fails if
the filter is removed.

### What is still exposed while `nuxt dev` is running

Less than before, and not nothing.

| Reachable | Because |
|---|---|
| Any program on this machine | It can set any header, so it can present the dashboard's own `Origin` — or talk to `127.0.0.1:7777` directly. This is the authorisation model the contract states, and closing it needs authentication. |
| A page that sends no `Origin` at all | Forwarded deliberately: `curl`, a script and a review session send none, and the Fetch standard appends one to every request that is not `GET` or `HEAD`, so a *write* with none is not something a browser produces. |
| The dashboard's own origin | The point of the proxy. |

**The binary on `127.0.0.1:7777` is also still listening while you develop**, with its own
guard in front of it and no proxy involved. Nothing here widens that; the dev server is one
more door and it is now bolted from the same side.

On another port, or against another database:

```sh
cargo run -- serve --port 8080
cd web && REVIEW_DESK_API=http://127.0.0.1:8080 pnpm dev
```

### Looking at a screen without starting the server

The invented records DEV-855 was built on are still there, behind a switch. Add `?sample`
to any URL under `pnpm dev`, or press **Use sample records** on the screen that says the
server is not answering. Every screen then carries a **"Sample data"** marker in its header,
and the choice is remembered until you ask for the real records again with `?api`.

**A production build cannot show them.** The switch is a compile-time constant, so
`nuxt generate` removes the branch that loads the fixtures and the chunk they are in —
`web/test/build-output.spec.ts` measures that against a real build rather than trusting it.

### The data layer

**Every screen reads and writes through one composable**, `web/app/composables/useReviewDesk.ts`,
whose six reads mirror the six the API offers — one GET per screen, so no screen joins
anything. Behind it are `app/data/api.ts`, which is the only file that makes an HTTP
request, and `app/data/sample.ts`, which is the only file that names a fixture. A test
enforces that rather than trusting it:

```sh
cd web && pnpm exec vitest run test/architecture.spec.ts
```

**The shapes are generated, not written, and the generated file is not committed.**
`web/app/types/contract.ts` comes from `contract/openapi.yaml`, and `web/.gitignore`
keeps it out of the repository: a generated file in version control is a second copy of
the contract that can disagree with it.

Nothing has to be remembered. `web/scripts/contract-types.mjs` runs on `pnpm install` and
ahead of `dev`, `build`, `generate`, `typecheck`, `lint` and `test`, so a fresh clone plus
`pnpm install` type-checks with no extra step. It is wired by prefixing each script rather
than through pnpm's `pre`/`post` hooks, because `enable-pre-post-scripts` has changed
default between pnpm versions and a hook that silently stops running is the failure this
arrangement exists to remove.

**It deletes its output before it writes.** A generator that fails after its output exists
leaves the previous types on disk, and the build then succeeds against a contract that has
moved — a silent wrong answer, and worse than committing the file, because at least a
committed file shows up in a diff. So if the script did not finish, there is no file, and
every command that needs one fails. Measured by moving `contract/openapi.yaml` aside:
`contract:types`, `generate`, `typecheck`, `lint`, `test` and `build` all exit 1 with the
same sentence, and no stale file is left.

`cargo build` needs none of this. It embeds `web/.output/public` if it is there and says so
at `/` if it is not; building the Rust workspace with no Node on `PATH` and no generated
file works, which `ci.yml` checks.

`web/app/types/desk.ts` only gives those schemas short names, so the front end cannot
drift from the contract — which it had, by two outcome kinds, before DEV-862: the harvester
wrote `replied` and `thread_resolved` and the dashboard could not name either.

## The end-to-end test

**One command, and it builds what it tests.**

```sh
cd web && pnpm run e2e
```

It generates the dashboard, builds the binary with it embedded, seeds a database through
the command line, starts two servers — one seeded, one empty — and drives Chromium through
the whole path: the Inbox listing a review with an unconfirmed brief, confirming it,
the agent's draft appearing to sign off, editing and signing it off, and
`review-desk draft show` then reporting it approved with the chosen event. It asserts that
the brief's `confirmed_by` and the draft's `approved_by` are both `developer`, which is the
sign-off boundary this project rests on.

About 340 tests, and ten minutes on one machine: a good many of them wait, to see what a page
does after a restart or a desk that does not answer. `.github/workflows/e2e.yml` runs it on
every ready pull request, built once and then in seven parts, each on a machine of its own. A
new spec file goes into the part called `the rest` by itself.

**Two way needs an Allele, and CI has none**, so `web/e2e/fakeAllele.ts` stands in: a Unix
socket answering `sessions_status` in Allele's wire. Pass its socket to the harness's
`serve(database, { allele: socket })`, on a review with a session linked;
`e2e/answering.spec.ts` is the example.

Two of them are measurements rather than assertions about words: the Pull requests list,
and its *Every review* view, are opened at 1440 and at 390 pixels wide, and nothing may scroll sideways or draw a
row shorter than this project's own 44-pixel floor for a thing you press. A screenshot
cannot show a sideways scroll and a click count cannot see one.

```sh
cd web && pnpm run e2e:screenshots   # rewrites docs/screenshots/
```


## The local server

**`review-desk serve` serves the JSON API in `contract/openapi.yaml` and the dashboard,
from one binary, on `127.0.0.1`.**

```sh
review-desk serve                 # http://127.0.0.1:7777/
review-desk serve --port 8080
review-desk serve --port 0        # any free port; the one bound is printed
review-desk serve --json          # one document saying where it is
review-desk serve --hostname app.review-desk.local   # also answer to that name
review-desk serve --allele-socket /path/to/control.sock  # ask another Allele
```

**Notices are sent for the default store alone.** With another store, `serve` asks no session
anything and says so at the start, unless `--allele-socket` names an Allele to ask.

It prints where it is and then serves. The API is under `/api/v1`, matching the
contract's `servers` entry; everything else is the dashboard.

```sh
curl -s http://127.0.0.1:7777/api/v1/health
# {"front_end_embedded":true,"schema_version":4,"status":"ok"}
```

`GET /health` and `POST /use`, at the root, are for the [Millryte app](#run-by-the-millryte-app),
and answer without it too.

### Building a binary with the dashboard in it

Two commands, in this order. The second embeds whatever the first produced.

```sh
cd web && pnpm install --frozen-lockfile && pnpm run generate && cd ..
cargo build --release
```

**`cargo build` on a machine with no Node also works**, and is the normal case for
anyone working on the Rust side. The binary then serves the API exactly as it otherwise
would, and `/` is a page saying the front end was not built and naming the two commands
above. `GET /api/v1/health` reports which kind of build it is, which is also how CI
checks both.

The embedding is a build script: it walks `web/.output/public` if it is there and emits
an empty table if it is not. Build the front end after a `cargo build` and the next
`cargo build` picks it up.

**If `/` shows the "not built" page when you expected the dashboard, check
`front_end_embedded` and then the modification times.** Cargo decides whether to re-run
a build script by comparing them, and copying or moving a previously built
`web/.output/public` into place preserves them — so nothing looks changed. A fresh
`pnpm run generate` always writes new files and is never affected; `touch -c` over the
directory fixes a restored one.

### What it binds, and who may talk to it

**It binds `127.0.0.1` and there is no flag to change that.** Being able to reach the port
is enough to read; a change needs the developer's cookie as well
([What was shown, and who is asking](#what-was-shown-and-who-is-asking)). That is sound only
while the bind holds: on `0.0.0.0`, or through a tunnel, the whole record becomes readable by
anyone who can reach it. The cookie does not make a wider bind safe, so there is still no
flag.

Two tests hold the line: one asserts the address bound, and one asserts that every
non-loopback address this machine has refuses a connection on the same port. The second
exists because a listener on `0.0.0.0` would pass the first.

**Binding loopback is not enough on its own, because a web page is also on this machine.**
Confirming a brief and approving a draft happen through this API and nowhere else, and an
approved draft is what a review session posts to GitHub under the developer's name. A page
on another origin that could `POST` to `127.0.0.1:7777` could approve a draft the
developer has never read — and "only the developer signs off" would be enforced by
nothing. So every request to `/api/v1` passes `crates/server/src/guard.rs` first:

| Check | Closes |
| -- | -- |
| `Host` is the loopback address and the port actually bound | DNS rebinding: a name the attacker controls, resolved to 127.0.0.1 |
| `Origin`, when present, is this server's own | A page on another origin driving `fetch`, or submitting a form |
| `Content-Type` is `application/json` on a write | A plain HTML form, which cannot send one |

**Every response also carries `X-Frame-Options: DENY` and a content policy with
`frame-ancestors 'none'`.** The guard stops another origin
*talking* to the API; it cannot stop one *embedding* the dashboard, and a click stolen
through a transparent iframe produces a request that genuinely comes from the dashboard's
own origin — every check passes, because nothing is wrong with the request. One stolen
click on a draft at `ready` publishes a review the developer never read, under their name.

**The same policy says which scripts a page may run**: the files this server serves, and the
inline scripts of the built page, each by its hash. The binary works the hashes out from the
page embedded in it, so nothing has to be updated after a build. `object-src` and `base-uri`
are `'none'`, and every response carries `X-Content-Type-Options: nosniff`. An evidence file
has a stricter policy of its own. A library that needs `'unsafe-inline'` or `'unsafe-eval'`
for scripts does not work here, and every browser test fails if the page asks for something
that the policy blocks.

**No CORS headers are sent**, by omission and on purpose; a test asserts none ever appear.
`localhost:<port>` is accepted beside the literal address, which is safe rather than a
convenience hole: rebinding points a name *the attacker controls* at 127.0.0.1, so the
browser sends that name and never `localhost`.

#### Reaching it at a hostname

**`review-desk serve --hostname app.review-desk.local` adds that one name to the `Host`
and `Origin` checks.** It is how the dashboard is reached at a name instead of at a port: a
reverse proxy on this machine terminates TLS for the name, dnsmasq resolves it to
127.0.0.1, and the proxy forwards the request here — and until the server is told the
name, it refuses its own dashboard. See [Serving it at a hostname](#serving-it-at-a-hostname).

**It does not widen the bind.** The listener is still `127.0.0.1` and nothing else, and
the two tests above still hold. All the flag adds is one exact string to a pair of
allowlists, and only while it is typed.

**The name is accepted over `https` and only `https`**, because the proxy terminates TLS
and sends port 80 to 443, so no browser sending that `Host` is ever on another scheme.
Accepting `http://` too would admit an origin nothing serves.

**It is not the configurable guard that DEV-862 refused**, and the difference is the shape
rather than the intent. What that issue rejected was a guard that reads policy from
somewhere — an allowed-origins list, an environment variable, a `--dev` flag — any of
which is one mistake away from being left on in a build that signs off reviews. This is
one name, parsed into `Hostname` so that nothing downstream holds an unchecked string, and
passed as an argument that has to be typed. There is no list, no environment variable, no
build flag and no default. `crates/server/tests/cross_origin.rs` still refuses every one
of those by reading the source, now across `guard.rs` and `hostname.rs` both, so a bypass
cannot move into the module next door.

**Nothing is rewritten, which is the reason it was done this way.** The alternative is to
have the proxy state this server's own `Host` and `Origin`, which is exactly what
`web/nuxt.config.ts` does for the dev server — but rewriting `Origin` in a proxy launders
it, so a page on any origin arrives wearing the dashboard's and `web/dev-proxy.ts` has to
filter the real one back out. Naming the host rewrites nothing: a foreign `Origin` arrives
as itself and the second check refuses it, with no second filter to keep true. A test
asserts that.

Rebinding is unaffected either way. It works by pointing a name *the attacker controls* at
127.0.0.1, and an attacker cannot make a browser send `app.review-desk.local`; the match is
exact, so `evil.app.review-desk.local` and `app.review-desk.local.evil.example` are both
still refused.

**An absent `Origin` is allowed**, deliberately. Nothing that is not a browser sends one —
`curl`, a script, a review session — and a browser always sends one on a cross-origin
request, including a form submission. Refusing the absent case would break every
non-browser caller and stop no attacker; the content-type check is what covers the form.

**What this does not stop: another process on the same machine.** A local program can set
any header it likes, so none of this defends against code already running as the
developer. That is the authorisation model the contract states, and closing it needs
authentication. What these checks buy is the narrower and more valuable thing — a web page
cannot reach the API, and a web page is the one attacker that arrives without the
developer installing anything.

### Serving it at a hostname

**`https://app.review-desk.local` instead of `http://127.0.0.1:7777`.** Four pieces, none
of which changes what the server binds: dnsmasq resolves the name to the loopback address,
a reverse proxy on 443 terminates TLS for it and forwards to port 7777, a locally-trusted
certificate makes the browser accept it, and `--hostname` tells the server the name so its
guard does not refuse its own dashboard.

This is written for the setup these machines already run — dnsmasq from Homebrew and a
Traefik container sharing one file provider across every local project — because that is
what it was done on. Any reverse proxy will do; what matters is the four pieces.

```sh
review-desk serve --hostname app.review-desk.local
```

**The name has to be a subdomain, and this is the part that will waste an afternoon.**
macOS reserves `.local` for mDNS, and an `/etc/resolver/<domain>` file redirects only the
*subdomains* of that domain to unicast DNS — a bare `review-desk.local` still goes to
Bonjour, which nothing answers, however correct dnsmasq's reply would have been. So
`app.review-desk.local` resolves and `review-desk.local` does not, and the same is true of
every other `.local` domain on the machine. It is why the house pattern is
`s-<id>.<project>.local` and never an apex.

**The certificate.** `mkcert` mints one the system already trusts, for the apex and one
level of subdomain, so another name under the domain needs no re-minting:

```sh
mkcert -cert-file _wildcard.review-desk.local.pem \
       -key-file  _wildcard.review-desk.local-key.pem \
       "review-desk.local" "*.review-desk.local"
```

**The name.** One line in `dnsmasq.conf` — `address=/<domain>/` covers the domain and
everything under it — and a resolver file so macOS asks dnsmasq for that domain rather
than the upstream nameserver:

```sh
echo 'address=/review-desk.local/127.0.0.1' >> /opt/homebrew/etc/dnsmasq.conf
echo 'nameserver 127.0.0.1' | sudo tee /etc/resolver/review-desk.local
sudo launchctl kickstart -k system/homebrew.mxcl.dnsmasq
```

**That last line is `launchctl`, not `brew services`, and the difference is silent.**
dnsmasq re-reads `dnsmasq.conf` only on a full restart — a `SIGHUP` reloads hosts files
and not the config — and if the daemon was loaded straight into the system domain rather
than started by brew, `brew services list` shows its status as `none` and
`sudo brew services restart dnsmasq` exits successfully having done nothing at all.

**The route.** A router on `websecure` for `Host(\`app.review-desk.local\`)` pointing at
the server, plus one on `web` that redirects to HTTPS. Two things about it are decisions
rather than boilerplate:

* **Nothing rewrites `Host` or `Origin`.** The server is told the name instead, so a
  foreign `Origin` arrives as itself and is refused — see
  [Reaching it at a hostname](#reaching-it-at-a-hostname) for why that was preferred to
  having the proxy state this server's own headers.
* **No response headers are added.** A shared middleware that sets
  `X-Frame-Options: SAMEORIGIN` would overwrite the `DENY` this server sends, which is a
  header a test asserts. Review Desk sends its own security headers and wants nothing
  layered over them.

A container reaching a server on the host's loopback interface needs the host's gateway
name rather than `127.0.0.1`, which inside a container is the container. On OrbStack and
Docker Desktop `host.docker.internal` is forwarded through to the host's loopback, so the
server does not have to bind anything wider for this to work.

```yaml
http:
  routers:
    review-desk-redirect:
      rule: "Host(`app.review-desk.local`)"
      entryPoints: ["web"]
      middlewares: ["https-redirect"]
      service: noop@internal

    review-desk:
      rule: "Host(`app.review-desk.local`)"
      entryPoints: ["websecure"]
      tls: {}
      service: review-desk-app

  services:
    review-desk-app:
      loadBalancer:
        servers:
          - url: "http://host.docker.internal:7777"
```

**Checking it.** The name, the certificate and the guard fail in different ways, so check
them separately rather than concluding from a browser error:

```sh
dscacheutil -q host -a name app.review-desk.local    # ip_address: 127.0.0.1
curl -s https://app.review-desk.local/api/v1/health  # the health document, TLS verified
curl -sI https://app.review-desk.local/ | grep -i x-frame   # DENY, not SAMEORIGIN
```

**Use `dscacheutil` rather than `dig` for the first one.** `dig` talks to the nameserver in
`/etc/resolv.conf` and knows nothing about `/etc/resolver`, so it answers nothing for a
name that resolves perfectly well in every application on the machine.
`dig +short @127.0.0.1 app.review-desk.local` is still the right way to ask dnsmasq itself
what it would say, which is how the two halves are told apart.

A `400` naming the hosts this server answers to means the proxy reached it and
`--hostname` was not given, or was given a different name. A TLS error means the
certificate, not the route. A name that dnsmasq answers and `dscacheutil` does not means
the resolver file, the daemon restart, or an apex.

### Run by the Millryte app

[Millryte](https://github.com/devergehq/millryte) is a Mac menu-bar app that runs Review Desk
and three other tools, and keeps them running. **Nothing here is needed to run Review Desk by
hand.** The app and the tools follow one agreement, `docs/tool-agreement.md` in that
repository. This is Review Desk's side of it.

`review-desk serve --from-app` takes no other option. It reads one line of JSON from standard
input, serves on the two listeners the app opened, and ends when standard input does.

| The app writes | Review Desk |
| -- | -- |
| The start line: the listeners, the address, a hostname or `null`, whether changes are taken | Checks all of it and serves, or exits 64 |
| `{"changes":false}`, and `true` again | Refuses every change with a `503` `updating`, and starts nothing that writes. What was typed on the page stays there |
| `{"open":"<ticket>"}` | Makes a sign-in link that works once, for 60 seconds, and gives it to the app and to nothing else |
| The end of standard input, or SIGTERM | Finishes the answer it is giving, for at most 3 seconds, and exits 0 |

**It answers to one address**, `http://review-desk.localhost:<port>`, and to the hostname when
there is one. A page opened on `127.0.0.1` or `localhost` is sent there with a `307`, and a
change sent there is a `403` `wrong_address`. With the app, a change has to say which page it
is from: one with no `Origin` is refused.

**How the link stays between the two.** Review Desk connects to the app's named service and
sends only the ticket. macOS checks who answers, against a requirement built into Review Desk,
and the link is the reply to that checked message. It is never printed, logged or returned by
anything.

`GET /health` says how Review Desk is doing, with the store read again for each answer:

| Field | |
| -- | -- |
| `status` | `ok`, or `failing` with a `503` and an `error` when the store cannot be read |
| `store.path`, `store.version` | Which store, and the version it is at now |
| `store.counts` | Rows of `reviews`, `findings`, `briefs`, `drafts`, `rules` and `review_messages`. A name keeps its meaning for good |
| `last_use` | When somebody last typed or clicked on a page, or `null` |
| `unsent` | Whether a page last said that it holds words nobody has sent |
| `agreement`, `tool`, `version`, `pid`, `safe_mode`, `changes` | What is running, and how |

| `old_rows_mac` | Only where Macs are joined: the id of the Mac that rows without a Mac belong to, or `null` while that is not noted |

`POST /use` with `{"unsent": true}` is how a page reports the last two: on typing or a click, at
most once a minute, and once when the words are sent or cleared. A page left open sends
nothing. It needs no sign-in, because it changes no record.

**The link's own test needs a Mac with somebody logged in**, so it is not in the ordinary run:

```sh
cargo test -p review-desk-server --lib link -- --ignored
```

### Which operations are answered

**All forty-one**, and the dashboard calls every one it has a screen for. One GET per
screen, and every write the five screens make.

**The three evidence reads (DEV-1550)** are `GET /reviews/{id}/evidence` (the runs, newest
first), `GET …/evidence/{run}` (one run, its document whole) and
`GET …/evidence/{run}/files/{path}` (a screenshot or recording the run names, read from its
directory, 404 for anything else). `GET /reviews/{id}` carries the run the review is drawn
with as `evidence`, with `stale`, `stale_rows` and `stale_files`, so Overview needs no second
call. See [docs/evidence-runs.md](docs/evidence-runs.md).

| Screen | Reads | Writes |
| -- | -- | -- |
| Pull requests | `GET /inbox` and `GET /reviews?show=finished` (shared with the sidebar, for *Done*); `GET /reviews/{id}` for the selected row's preview; under *Every review*, `GET /reviews?repo=&show=` | `POST /reviews` |
| One review | `GET /reviews/{id}`, and `GET /reviews/{id}/session` and `GET /reviews/{id}/messages` every five seconds for the strip and *Ask this review* beside the tab | `POST …/messages`, `POST …/fresh-session`, `POST …/brief/confirm`, `PATCH …/findings/{seq}`, `POST …/findings/{seq}/decide` (with `prompted_by` when it is an Accept), `POST …/findings` and `POST …/messages/{seq}/suggestions/{n}/dismiss` (DEV-1334), `POST …/dismiss`, `POST …/restore`, `DELETE /reviews/{id}` |
| Draft preview | `GET /reviews/{id}/draft` — the body as it will post, the blocks it is composed of, and the inline threads with the line each sits on. `GET …/draft/versions` — what it was before | `PUT …/draft`, `POST …/draft/approve`, `POST …/draft/send-back`, `POST …/draft/versions/{version}/bring-back`, `POST …/held-back/ticket` |
| Rules | `GET /rules?repo=`, `GET /repos` | `POST /rules/{id}/promote`, `/dismiss`, `/retire`, `/defer` |

**The two nothing calls** are `GET /timings`, which records how long every finished review
took and which no screen draws yet — DEV-890 made the figures available and left the
statistics page to somebody's later decision — and
`GET /reviews/{id}/brief/problem-statement`, which is the problem half on its own, for a
blind pass that must not see the rest of the brief. Both are answered and both are in the
conformance test; neither is in `web/app/data/api.ts`.

**`GET /reviews` is the one screen that is a list rather than a thing to do**, and it is
there because every other read is about a review that needs something. The queue is what
is waiting and `/timings` is what has finished, so a review that was posted and has not
been replied to appeared in neither — reachable only by typing its id, which is DEV-930.

**Two of them are sign-offs, and only the developer can make one.** Confirming a brief
and approving a draft happen here and nowhere else: `review-desk brief confirm` does not
exist, and the store refuses any actor but the developer. The server passes a constant,
not an argument — a sign-off endpoint that could be told whose signature to record would
be one that could be told the wrong one.

**Approving does not post.** It sets the draft's status, stores the chosen event and the
time, and stops. The review session finds the approved draft and posts it under the
developer's name, with `review-desk post`, which records the GitHub review id and moves
the status to `posted`. A session that posts with raw `gh` records the id through `draft
posted` instead.

A field the record has no source for is served as `null`, never as zero: session
liveness, the developer's own pull requests, the CI figures and the replay figures are
all absent rather than measured, and the dashboard has to render the absence.

### It reads GitHub once and never writes to it

`POST /reviews` reads a pull request's head commit when the caller omits one, which is
what the Inbox screen needs: it has only a pasted link. The read goes through
`crates/harvest`'s `GitHub` trait — five read-only methods, run through `gh`, so the
developer's existing login is used and Review Desk handles no tokens. The server writes
nothing to GitHub. The one write is the `review-desk post` command, not this server.

**The request is checked in full before anything reaches for GitHub.** A malformed link
is refused with `invalid_value`, not with a report that `gh` is missing, so a machine
with no `gh` is told the real problem. A supplied `head_sha` means no read is made at
all. If the read cannot be made, the answer is `github_unavailable` and **no review is
created** — a review with no head commit could not be deduplicated or given a round.

### Errors on the wire

The body is the contract's `Error` object itself, not a document wrapping one — which is
different from the command line's `--json`, because the two have different contracts.

```json
{ "code": "conflict",
  "message": "this draft is approved and only a draft that is ready can be sent back" }
```

| `code` | Status | Means |
| -- | -- | -- |
| `bad_request` | 400 | The body was not the shape the operation takes |
| `invalid_value` | 400 | One value was not acceptable; `field` and `expected` say which and what |
| `not_the_developer` | 401 | A change without the developer's cookie |
| `wrong_address` | 403 | Run by the Millryte app, and a change was sent to a loopback address rather than to Review Desk's own |
| `not_found` | 404 | No such review, finding, draft or rule |
| `conflict` | 409 | The record is not in a state the request can be made against |
| `changed_since_shown` | 409 | The draft or the brief is not the one the page showed |
| `store_unavailable` | 500 | Review Desk is broken. The HTTP equivalent of exit 2 |
| `github_unavailable` | 502 | A read Review Desk needed could not be made: `gh` missing or logged out |
| `updating` | 503 | The Millryte app is updating Review Desk. Nothing was changed; try again in a moment |

**Refused and broken are tellable apart without reading the message**, which is the
command line's exit-code split carried onto the wire: `store_unavailable` is the only
code that means Review Desk itself is broken.

### Conformance

`crates/server/tests/conformance.rs` reads the schemas out of `contract/openapi.yaml` and
validates every response the server actually serves against them — rather than
transcribing the contract into Rust types, which would only check the server against one
reading of it.

```sh
cargo test -p review-desk-server
```

It includes a test that a deliberately wrong body **fails** validation, because a
conformance test that silently validates nothing passes every time.

### The transport, and why it is not `tiny_http` any more

**The server used to lose requests, silently and for ever, and that is why it runs on
`axum` now.**

It was built on `tiny_http` for a reason that still reads well: the store is one blocking
SQLite connection, so an async runtime buys nothing and costs a thread hop; the library is
tiny; and a `Server` that four threads call `recv()` on is exactly a small worker pool.
What that argument missed is what happens when the pool runs out. Each of its threads
parks on a keep-alive connection for as long as the browser holds it open, and when they
were all parked its queue did not merely wait — a connection could be left in it with
nothing able to pick the connection up. The request on it was then never answered and
never refused.

A browser opens several connections to one origin, six in Chromium, and asks for the
dashboard's assets down all of them at once. So this landed on the dashboard's **first
page load**: measured at a silent request in roughly one cold start in five, with `load`
never firing and the screen staying blank with no error on it. Nothing recovered it. The
server even went on answering `/health` perfectly, because a fresh connection always got
a thread, which is what made the fault so hard to see.

It could not be fixed from here: the pool is internal, the crate sets no socket read
timeout and offers no way to ask for one, and its last release was October 2022. The
choice was to maintain a fork of an abandoned HTTP server or to move to a maintained one.

| | Before | After |
| -- | -- | -- |
| Library | `tiny_http` 0.12.0, last released October 2022 | `axum` 0.8.9 and `tokio`, both `tokio-rs` |
| Serving | 4 threads, one parked per open connection | connections are futures on one thread |
| Blocking store work | on the serving thread | `tokio::task::spawn_blocking`, at one call site |
| Production crates | 30 | 53 |

**Twenty-three more crates is the real cost.** What it buys is a transport that does not
lose requests and no fixed worker count to get wrong. `crates/server/tests/concurrency.rs`
is the fault written down — it opens 5, 6 and 10 connections in one burst against twenty
freshly started servers and insists every request is answered. It fails on the old
transport within the first few trials and passes on this one.

Nothing above `crates/server/src/lib.rs` knows any of this. `Server::bind`, `serve`,
`spawn` and `Running` kept their signatures, `review-desk serve` is unchanged and still
synchronous, and no test was rewritten to suit the new library.

## The record

Nine entities, in four schema versions: the review record (version 1), the learning
layer (version 2), what harvesting needs (version 3), and what the local API contract
needs (version 4).

| Entity | Holds |
| -- | -- |
| Review | The repository as `owner/repo`, the pull request, the head commit, the round, the ids of the Allele session, the dispatcher ledger entry and the posted GitHub review, and what the pull request was last seen to be with when it was last harvested |
| Brief | One per review: the problem, its diagram, the option map, the approach verdict, and whether and when the developer confirmed it |
| Finding | Lens, severity, location, claim, evidence, its disposition with a reason, and the GitHub comment it was posted as |
| Outcome | What became of a finding, who did it, when, the detail, and the GitHub fact it was harvested from |
| Rule | A statement, the failure it prevents, its scope, its stage, the findings and review it came from, why it was proposed, the free line under it, when a finding last cited it, when to ask about it again, and when it was last changed |
| Review layer | One of a review's seven layers: its state, the phrase shown after its name, and when it was written |
| Brief option | One alternative considered: a key, a title, the argument each way, and whether it is what was built |
| Draft | The review body, its status, the event chosen at approval, who approved it and when, the note it was sent back with, when it was posted, and what the lint said |
| Rule exception | An accepted exception to a rule, with the reason. The rule stays in force |
| Evidence run | What the change did when it was run: the `evidence-run/v1` document as written, the commit, the verdict, its counts, its page and where its files are: copies in `evidence-files/`, beside the store. A backup needs that folder too. Migration 30 |
| Message | What the developer and the review's session said on one step: who, which kind (`ask`, `send_back` or `reply`), the words, what it answers, and when and by which session it was read. Migration 22 |

A review is unique on repository, pull request number and round. A review has one
brief, one draft and at most seven layers.

### Migrations

Migrations are forward-only, declared in order in `crates/store/src/migrations.rs`, and
applied when the database is opened. The applied version is `PRAGMA user_version` and is
readable through `Store::schema_version`. A migration that has shipped is never edited;
the next change is a new entry.

| # | What it adds |
| -- | -- |
| 1 | The review record: reviews, briefs, findings, outcomes |
| 2 | Rules, and the findings they came out of |
| 3 | What the harvester needs to read a posted review's outcomes back from GitHub |
| 4 | What the local API contract needs: the draft, the per-layer status, the structured option map, rule exceptions, and the twelve columns the four screens read |
| 5 | The one fact a brief could not hold: whether the developer has to confirm it at all |
| 30 | `evidence_runs`: one row per evidence run, the document whole and its counts. Versions 6 to 29 are described where they are declared |
| 31 | `finding_evidence_ids`: the evidence items a finding cites, `E-12`, in order. A carry copies them |
| 32 | `repository_settings`: what Review Desk is told about a repository, one row each. So far the `pr-assets` folder style, `pr` or `ticket`; no row is `pr` |
| 35 | A third style for `repository_settings`, `link`: the repository takes no images, and a finding links the evidence page |
| 36 | Self-reviews (DEV-2124): `drafts` and `posted_tags` are rebuilt, so that a posted draft may have no approver if it says that it is a self-review and is a comment, and a tag may have the basis `self`. New in `drafts`: `self_review`, `written_at_head` and `written_sha256` |
| 37 | `review_takings`: which dispatcher has a review, one open row each. `macs`: the Macs that have called, with their newest names |
| 38 | `notices`: what was sent to a session through Millryte, and what became of it. The Mac that a review's session is on and that a message came from |

A brief written before migration 5 requires confirmation, which is the only honest
backfill: it was written under a rule that said the developer confirms, and defaulting it
the other way would retroactively excuse a confirmation that was actually waited for.

## Errors

`StoreError::is_refusal` separates a request that was understood and refused — an
unknown review, an invalid value, a duplicate — from Review Desk being unable to run.
The binary exits 1 for the first and 2 for the second, so a caller can tell them apart
without reading message text.

## Licence

Review Desk is released under the MIT License — see [LICENSE](LICENSE).
