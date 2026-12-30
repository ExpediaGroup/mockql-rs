# Code Mode benchmark

MockQL returned **all required schema members in 397 of 408 keyword searches** on the
[GraphQL AI working group's evaluator](https://github.com/graphql/ai-wg/tree/552a5d7bccf6c866a5c08e23b95a5c7ab259f388/benchmark/evaluation).
The local embedding baseline returned them in 369 searches. The strongest of the 17 WG
strategies on this measure returned them in 378. On newly written prompts, the result
depends on the API, the length of the clue and how many matches the agent reads.

We evaluated the release build on 29 December 2026. Its SHA-256 starts with
`aad385cf31a8`. The earlier build (`97894505a64b`) has the larger repeated agent study.
Numbers for that build are reported separately. The public WG questions informed development.

In the [release agent runs](#interactive-comparison-on-the-release-build), MockQL
used 31–41% fewer chat tokens than the local slicer. It solved one or two more
trials per 80 and had a lower median latency in each sample. The paired 95% intervals
favored MockQL for token use and included zero for success and median latency.
Two-word prompts remain a weakness.

## Baseline and measures

The local comparison uses WG revision `552a5d7`, strategy `slicer`,
`xthor/Qwen3-Embedding-0.6B-GraphQL`, 1,024 dimensions, field template `coord-return-desc`
and type template `name-desc`. We checked the local model server and the unmodified evaluator.
The WG [agent defaults](https://github.com/graphql/ai-wg/blob/552a5d7bccf6c866a5c08e23b95a5c7ab259f388/benchmark/evaluation/src/benchmarks/agent/meta.json)
specify `openai-3-small`. We did not test that model. The comparisons below apply to the
local Qwen setup. MockQL uses the loaded GraphQL schema without an embedding model.

- **Ranked fields** measure whether `search_schema` or raw Qwen cosine similarity puts a target
  field in the first K matches. Neither side sees the answer key.
- **Complete retrieval** requires every labeled coordinate in one excerpt. **Recall** is the
  mean fraction present per request. Tokens here count only the rendered schema text.
  Both systems use their own default limits. Empty excerpts count as misses.
- **Agent success** requires an actual read against the WG deterministic mock. We require
  more successes, fewer total chat tokens and lower median end-to-end time on the same
  tasks for a point win. We also report p95 and average calls. An interval crossing zero
  leaves the direction uncertain.

## One search on the public WG tasks

Each of 408 questions has a keyword form. The two forms have their own required members.
We also shuffled the words of each keyword form deterministically and retained one or two
words, keeping the full original rubric. Those harder tests overlap with the originals.

| Inputs | MockQL complete | WG slicer | WG te-rfl-gl80 | Best WG complete, 17 methods | Recall, MockQL / slicer | Mean excerpt tokens, MockQL / slicer |
|---|---:|---:|---:|---|---:|---:|
| Full questions | 391/408 | 367 | 376 | 376 · te-rfl-gl80 | 99.00% / 97.09% | 4,773 / 11,035 |
| Keywords | 397/408 | 369 | 377 | 378 · te-rfx-comp | 99.08% / 96.17% | 7,895 / 10,038 |
| Both forms | 788/816 | 736 | 753 | 753 · te-rfl-gl80 | 99.04% / 96.63% | 6,334 / 10,536 |
| One shuffled word | 259/408 | 193 | 200 | 207 · te-rftgt-d8 | 79.43% / 70.64% | 6,444 / 7,560 |
| Two shuffled words | 332/408 | 281 | 298 | 298 · te-rfl-gl80 | 91.81% / 84.92% | 7,890 / 8,773 |

Four complete MockQL excerpts contained a member on the WG exclusion list. Requiring
no excluded members reduces the combined count to 784. We used the WG scorer on
actual offline MCP results and reused scores from the same WG setup for the controls.

On the two original forms together, the completion gain over `te-rfl-gl80` was
4.29 percentage points. The simultaneous 95% interval was +1.30 to +7.28 points.
We resampled 408 tasks, keeping each pair together, with 20,000 draws and seed 1214.
Within each panel we used the largest absolute standardized deviation across 17 comparisons
and three measures to compute simultaneous intervals. These favor MockQL on combined
completeness and recall against all 17 methods, and on token cost against 12.
They cannot adjust for development on these same tasks.

To check sensitivity to the shuffle, we tested every distinct word within each task.
Across 1,800 task-word observations, averaging words within each task first, MockQL
scored 64.68% complete with 79.81% recall and 6,397 mean excerpt tokens. The slicer
scored 45.31%, 70.10% and 7,399. The strongest of four WG controls here, `te-rfx-all`,
scored 49.98%, 77.48% and 12,241. The recall lead over that method was uncertain after
adjustment. Different tasks can share the same word.

### How much came from larger excerpts?

| One shuffled word | Earlier build | Release build | Earlier / release zero-hit searches |
|---|---:|---:|---:|
| Both limited to 22 KiB | 194/408 | 219/408 | 61 / 41 |
| Both limited to 32 KiB | 238/408 | 259/408 | 52 / 30 |
| Each build's default | 194/408 | 259/408 | 61 / 30 |

Changing the limit first added 44 complete excerpts, followed by 21 from the runtime.
Changing the runtime first added 25, followed by 40 from the limit. Averaging the two
orders attributes 42 of the 65 extra completions to the limit and 23 to changes in the
runtime. Equal byte limits can still yield different token counts. The runtime effect
includes both ranking and rendering.

### Additional local fixtures

The local `codemode-keywords.jsonl` fixtures include 300 development prompts
and 80 pairs of literal and paraphrased requests. MockQL completed 282/300, the slicer
281 and `te-rfl-gl80` 290. On the 100 one-word cases they completed 94, 96 and 99.
MockQL averaged 7,277 tokens on the 300, versus 8,341 and 9,718. Its mean recall
of 95.33% trailed `te-rfl-gl80` at 98.19%. MockQL completed 80/80 literal prompts
and 73/80 paraphrases. These fixtures differ from the independent prompts below.

## Previously unseen short prompts

Independent agents wrote prompts and validated focused reference queries against public
schemas without running retrieval. We recorded their file hashes and locked both builds
before scoring. The first 300 cover the five WG schemas. The remaining 200 cover
[Jira](https://github.com/graphql-java/graphql-java/blob/f02eecb7eadf60c0b2b5dfbbc40879cd99b46a72/src/test/resources/extra-large-schema-1.graphqls)
and [GraphOS](https://github.com/apollographql/apollo-mcp-server/blob/a4950b53ef76d7e533342ec3e95b9d42412cb4a1/crates/apollo-mcp-registry/src/platform_api/platform-api.graphql).
Each group has equal numbers of one- and two-word requests. Complete retrieval here
requires all selected output fields, including ancestors. Arguments, inputs and implicit
`__typename` are excluded. Alternate valid queries can miss the reference path.

| Inputs | MockQL | Earlier build | WG slicer | WG te-rfl-gl80 | Raw top-1 hits, MockQL / Qwen | Raw top-5 hits, MockQL / Qwen |
|---|---:|---:|---:|---:|---:|---:|
| WG schemas · one word | 133/150 | 123 | 132 | 135 | 77 / 36 | 110 / 84 |
| WG schemas · two words | 148/150 | 148 | 142 | 143 | 71 / 73 | 105 / 121 |
| Jira and GraphOS · one word | 86/100 | 69 | 39 | 49 | 44 / 21 | 66 / 67 |
| Jira and GraphOS · two words | 99/100 | 99 | 53 | 63 | 57 / 59 | 73 / 88 |

On the five WG schemas, MockQL completed 281/300 versus 274 and 278. The paired
95% interval against the slicer was −2.0 to +6.7 percentage points. Average recall
was 94.22% versus 95.78% and 97.45%. Mean excerpt tokens were 6,805 versus 6,591
and 8,248. At rank 50 Qwen found the target 285 times, compared with 259 for MockQL.
The top-1 advantage came from one-word prompts.

On the two other APIs, MockQL completed 185/200 versus 92 for the slicer and 112
for `te-rfl-gl80`. Its average excerpt was larger at 6,106 tokens versus 1,499 and
2,789. Among all 17 WG methods, `te-unified` led with 189/200 and 8,355 tokens.
The difference from that method was −2 points (95% interval −7 to +3).
These intervals use paired resampling within API and prompt length. The small number of
APIs and authors limits generalization. Every case had a target, so this study cannot
measure incorrect matches for concepts absent from a schema.

## What changed

- `search_schema` ranks a phrase or up to four alternatives. It also searches their combined text when it fits. It adds reciprocal ranks from the same ordering used for each individual search. This kept useful named filters and owner matches in batch results. Misspelling suggestions are opt-in.
- `slice_schema` connects hits to reachable fields on the requested operation root. Short searches consider argument names, nested inputs, enum values, inflections and the descriptions on those inputs. A single query term containing only ASCII letters defaults to 32 KiB. A single phrase of two to seven words gets 38 KiB. Other inputs get 22 KiB. The explicit byte limit still wins.
- `inspect_schema` resolves up to 16 names or exact coordinates together, returning a signature, type summary or error per key.
- `query_examples` turns field names, keywords and exact coordinates into up to three locally validated query drafts. It handles sibling outputs, filters, nested inputs, fragments and connection wrappers. It never executes the query. Check for an empty array, confirm the path and provide all declared variables.
- `draft_query` completes a supplied query. It keeps repeated selections compatible, supplies typed placeholders for missing required arguments and rejects conflicting values. A supplied optional argument can propagate to another occurrence of that selection, including across uses of a shared fragment. Use separate aliases or fragments for independent operations.

For example, when `Query.orders(status: Status)` returns orders with `code` and `total`, this single Rhai call asks for both outputs and marks `status` as a filter.

```rhai
query_examples(["Query.orders", "code and total by status"])
```

On that example schema, the release returned the following query.

```graphql
query($status_1: Status!) { orders(status: $status_1) { code total } }
```

GraphQL.js passed both test values to the local resolver. Omitting the variable failed
before execution, preventing an unfiltered read. Inspect the query before running it. See the [Code Mode reference](../mdbook/src/codemode-reference.md#draft-a-query-from-keywords) for examples and limits.

### Decisions from development

The implementation has no embedding service, model or task index. It uses the loaded schema. We compared several changes on development data and kept their failure cases.

- Combining separate searches with their joined wording raised mean target-field recall across ranks 5 and 10 to 58.93%, versus 57.33% for taking hits in turns and 57.80% for the joined wording alone. The best tested combination of Qwen lists scored 42.24%. We used 1,734 first-search arrays from earlier agent runs. We averaged within each of the 323 questions with target fields before averaging across questions.
- For 731 generated requests mixing a field coordinate with bare names, complete first drafts went from 21 to 731. Restricting suggestions to compatible paths cut their serialized suggestion text from 82,748 to 37,015 WG tokens. Applying that shortcut to unqualified names lost useful alternatives. We kept alternatives for those names.
- On generated ambiguous inputs, the correct first draft went from 118 to 318 out of 318 after recognizing explicit filters. A separate reduced test found 132 of 136 on the first draft and all 136 within three. All of these are synthetic development checks. They do not establish how often agents will use the helper correctly.

After locking the release we checked 1,586 new relationship prompts and 1,502 filter
prompts on seven public schemas. All 3,088 first drafts selected the requested path,
including the indicated filter where required. GraphQL.js validated all 9,264 examples.
The generator used exact names and excluded ambiguous filter assignments. This measures
draft structure. Only the agent comparisons below require execution.

## Interactive comparison on the release build

The release comparison covers 960 graded sessions across three small samples. Each has 40 tasks × two models × four
methods, once per combination. WG keywords and full questions use the first 40 tasks
from their original seeded schedules (3111 and 3101). They are different samples.
The additional short sample uses four prompts per API and length, selected by the first
complete four-task block in each group of the seed 3903 schedule. We fixed the selections
before observing their agent results. Each sample has its own results below.

For keyword tasks the agent gets just the API name and the clue. It can explore the
schema and test queries. Its **final submission** must validate with variables, cover
all required active coordinates and execute without errors with a data-bearing root.
An empty list can still qualify. This is a strict reference-path test on underdetermined
prompts. For full questions we require a [WG answer match](https://github.com/graphql/ai-wg/blob/552a5d7bccf6c866a5c08e23b95a5c7ab259f388/benchmark/evaluation/src/benchmarks/agent/answer.ts)
and at least one valid, error-free execution returning data.

DeepSeek `deepseek-v4.1-1214` via OMG and Claude `claude-haiku-5-5` via Claude login
each run all methods. Method order rotates within a task. The harness uses four workers
per model, one call per turn, at most 12 turns, 8,192 output tokens per request and
a 180-second session budget. The WG search accumulates coordinates within a session.
MockQL exposes its MCP `search` and Rhai `execute` tools. All methods share the same
execution and submission tools.

Total chat tokens include input, output, cache reads and cache writes. Embedding tokens
are separate. Time includes model calls, retries and tools, excluding teardown and
offline grading. Keyword sessions start warm. Full questions include cold MockQL MCP
startup against prepared WG snapshots. Compare latency within each sample. Calls include
the terminal submission. We use the median of session times and nearest-rank p95,
keeping failed trials. Intervals use 20,000 paired bootstrap draws by task with seed
1214, retaining both models and all repeats. They describe these tasks and providers.

| Sample | Method | Success | Chat tokens | Median | p95 | Calls |
|---|---|---:|---:|---:|---:|---:|
| WG keywords | Release MockQL | 36/80 | 4,261,797 | 7.138 s | 14.405 s | 5.9125 |
| WG keywords | WG slicer | 34/80 | 7,228,034 | 7.377 s | 12.781 s | 4.7875 |
| WG keywords | WG te-rfl-gl80 | 31/80 | 8,247,356 | 7.338 s | 14.519 s | 4.9125 |
| WG keywords | Earlier MockQL | 36/80 | 4,739,712 | 6.969 s | 15.510 s | 5.7875 |
| Full questions | Release MockQL | 53/80 | 3,140,879 | 3.841 s | 8.343 s | 3.7500 |
| Full questions | WG slicer | 52/80 | 4,573,794 | 4.150 s | 10.374 s | 3.8250 |
| Full questions | WG te-rfl-gl80 | 52/80 | 4,971,384 | 4.186 s | 9.575 s | 3.8125 |
| Full questions | Earlier MockQL | 57/80 | 3,067,680 | 3.960 s | 9.362 s | 3.8000 |
| New short prompts | Release MockQL | 24/80 | 3,383,152 | 4.934 s | 9.165 s | 4.9625 |
| New short prompts | WG slicer | 23/80 | 4,929,908 | 5.385 s | 9.896 s | 4.4125 |
| New short prompts | WG te-rfl-gl80 | 21/80 | 5,084,354 | 5.374 s | 9.048 s | 4.1625 |
| New short prompts | Earlier MockQL | 23/80 | 3,794,792 | 5.516 s | 9.870 s | 5.1875 |

Against both WG methods, the release improved all three point estimates on the two
public samples. Compared with the slicer, it used 41.0% fewer tokens on keywords and
31.3% fewer on full questions. The median fell by 240 ms and 309 ms. The keyword p95
increased by 1.62 seconds and calls rose by 1.125 per session. The release tied the
earlier build on keywords and solved four fewer full questions.

The success differences from the slicer have 95% intervals of −8.75 to +13.75
percentage points on keywords and −8.75 to +11.25 on full questions. The median
differences also include zero. Token intervals favor the release. These samples are
too small to establish a joint win on the full benchmark.

The result also depends on how success is measured. On full questions the release
combined a correct answer and a clean execution covering all reference coordinates
in 46 of 80 trials, versus 48 for the slicer. On keywords it produced 75 valid
submissions, of which 62 ran cleanly and 36 both ran cleanly and covered the reference.
The slicer produced 77 valid submissions, 61 clean and 34 clean and complete.

On the new short prompts, the release solved 24/80 against 23 for the slicer and
21 for `te-rfl-gl80`. It used 31.4% fewer tokens than the slicer and reduced the median
by 451 ms. The paired 95% intervals were −7.5 to +8.75 percentage points for success,
−840 to +100 ms for median time and −3.74 to −0.11 million for total tokens.
The one-word gain (16/40 versus 13) outweighed a two-word loss (8/40 versus 10).
DeepSeek solved 12/40 versus 10 and Haiku solved 12/40 versus 13. Of the 61 release
scripts, one mentioned `query_examples` and nine mentioned `draft_query`. All 320
sessions had complete usage and passed offline replay.

On the 40 two-word trials, the release submitted 37 valid queries. Of those, 20
covered the required fields and 16 ran cleanly, but only eight did both. Twelve
covered the reference path and failed the execution check. Eight ran cleanly on
an incomplete path. The slicer also had 12 complete queries that failed execution.
In all 12 of these MockQL failures and 11 of the 12 slicer failures, the WG mock
reported an unmocked field on the required path. Across both lengths, this affected
all 20 complete MockQL submissions that failed execution. These are valid queries
that the mock could not fully resolve on those inputs. We kept them as failures.
The scores therefore reflect both query construction and the mock's data coverage.

Both public samples passed offline replay. An independent pass through the repository
grader reproduced all 320 keyword grades by method and model. Agents called MCP `search` in
158 of 160 release sessions on the WG samples. Of the 89 Rhai scripts, three mentioned
`draft_query` and none mentioned `query_examples`. These trials provide no evidence that
`query_examples` caused the observed gains.

## Earlier full-size agent comparison

These measures belong to the earlier tested runtime (`97894505a64b`). Each interactive panel covers 408 public questions, two models and three rounds. The second full-question baseline ran separately. Compare within a panel. The observations give context for the newer, smaller comparison.

| Panel | Method | Successful | Chat tokens | Median | p95 | Calls |
|---|---|---:|---:|---:|---:|---:|
| Keywords | Earlier MockQL | 1,071/2,448 | 131.91M | 7.019 s | 13.960 s | 5.415 |
| Keywords | WG slicer | 891/2,448 | 251.85M | 7.202 s | 16.608 s | 4.766 |
| Keywords | WG te-rfl-gl80 | 907/2,448 | 265.19M | 7.280 s | 16.604 s | 4.755 |
| Full questions | Earlier MockQL | 1,811/2,448 | 93.14M | 4.173 s | 9.957 s | 3.826 |
| Full questions | WG slicer | 1,728/2,448 | 144.49M | 4.524 s | 11.083 s | 3.805 |
| Full questions, second comparison | Earlier MockQL | 1,830/2,448 | 93.02M | 4.106 s | 10.134 s | 3.825 |
| Full questions, second comparison | WG te-rfl-gl80 | 1,735/2,448 | 153.94M | 4.468 s | 10.506 s | 3.785 |

The earlier runtime improved all three pooled estimates against both WG methods. Against the slicer, the 95% intervals for the success differences were +5.19 to +9.56 percentage points on keywords and +1.23 to +5.60 on full questions. Keyword median latency was less certain, with a difference from −376 ms to +1 ms. Each graded trial has usage. Five separate Haiku authentication failures had unknown usage outside those totals.

The result depends on interaction. With one fixed excerpt and no opportunity for repair, earlier MockQL succeeded on **139/816** keyword submissions, against **140** for the slicer and **152** for te-rfl-gl80. Even the reference query passes the clean-and-complete keyword rubric on just 269 of the 408 tasks. We kept the full denominator.

### Identical tools as a control

We also gave all methods the same search, read and answer tools with warm sessions
and no Rhai. This comparison used the earlier build and completed three of six planned
rounds before the time limit. Each round contains 408 tasks × two models × four methods.
All 9,792 graded sessions were audited. This is a partial sensitivity check.

| Panel | Method | Success | Chat tokens | Median | p95 | Calls |
|---|---|---:|---:|---:|---:|---:|
| Keywords | Earlier MockQL | 365/816 | ≥48.10M | 6.986 s | 13.807 s | 4.908 |
| Keywords | WG slicer | 335/816 | 80.99M | 7.722 s | 20.107 s | 5.102 |
| Full questions | Earlier MockQL | 1,173/1,632 | 56.91M | 3.986 s | 9.262 s | 3.710 |
| Full questions | WG slicer | 1,164/1,632 | 89.95M | 4.503 s | 10.963 s | 3.718 |

One DeepSeek keyword response had incomplete output usage. The token count for that
row is a lower bound. Full-question success reversed between rounds (582 versus 587,
then 591 versus 577). The paired 95% interval for the pooled difference was −1.47 to +2.57 percentage points.

## Reproduce the public evaluation

These commands require the study's local `benchmarks/` directory. Git ignores it.
If you have the evidence archive, copy its `benchmarks/` directory to the root of
the MockQL checkout before running the commands.

Use Rust, Node.js 26, pnpm 10 and Python 3. Run from the MockQL checkout.
The first commands need neither a chat model nor an embedding server.

```sh
root="$PWD"
cargo build --release --locked --bin mockql
bin="$root/target/release/mockql"
bench="$root/benchmarks/codemode.mjs"
wg="$(mktemp -d)"
git clone https://github.com/graphql/ai-wg.git "$wg"
git -C "$wg" checkout --detach 552a5d7bccf6c866a5c08e23b95a5c7ab259f388
cd "$wg/benchmark/evaluation"
pnpm install --frozen-lockfile
node --import tsx "$bench" "$bin"
node --import tsx "$bench" "$bin" --words 1
node --import tsx "$bench" "$bin" --words 2
node --import tsx "$bench" "$bin" --words 1 --max-bytes 22528
node --import tsx "$bench" "$bin" --short
node --import tsx --test "$root/benchmarks/codemode-grade.test.mjs"
```

The retrieval script `codemode.mjs` checks the evaluator revision, calls
`slice_schema` over offline MCP and scores the returned SDL with WG `computeRowMetrics`.
It also measures ranked field and type recall at 1, 5, 10, 20 and 50. `--words` uses
Python's shuffle seeded with the SHA-256 bytes of the keyword task ID. `--short` selects
the additional development fixtures. The historical and remaining splits preserve
earlier experiments. All 408 WG tasks have since informed development.

For embedding comparisons start the local WG server from the evaluation directory
in a second terminal. This downloads the model and builds a cache on first use.

```sh
cd embed-server
python3 -m venv .venv
.venv/bin/python -m pip install -r requirements.txt
EMBED_MODEL=xthor/Qwen3-Embedding-0.6B-GraphQL .venv/bin/python server.py
```

Back in the original evaluation directory, run the following commands. Add `--embeddings`
to any single panel to compare `slicer` and `te-rfl-gl80`. Use `--all-strategies` for all 17.

```sh
node --import tsx "$bench" "$bin" --embeddings
node --import tsx "$bench" "$bin" --all-strategies --words 1
node --import tsx "$bench" "$bin" --all-strategies --words 2
node --import tsx "$bench" "$bin" --short --embeddings
```

The offline keyword grader `codemode-grade.mjs` accepts JSONL from an
agent driver. Each row needs `id` and `submission`, either `{"query":"…","variables":{}}`
or `null` for a miss. Include `tokens`, `ms` and `calls` for efficiency. Use one method,
model and seed per input and keep infrastructure attempts separate. Partial inputs
are labeled. The grader recomputes the grades against the local mock.

```sh
node --import tsx "$root/benchmarks/codemode-grade.mjs" < one-arm.jsonl
node --import tsx "$root/benchmarks/codemode-grade.mjs" --short < one-short-arm.jsonl
```

The scripts reproduce public retrieval and grade supplied keyword submissions.
Live agent generation requires separate model access and a provider driver. The additional
sealed prompts are outside the public fixtures. No benchmark here establishes production
API latency, authorization behavior, mutation safety or equivalence of arbitrary queries.
