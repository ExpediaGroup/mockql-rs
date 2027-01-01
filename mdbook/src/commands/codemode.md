<div id="build-a-graphql-query-with-code-mode"></div>
<div id="graphql-schema-access-for-ai-agents"></div>
<div id="why-use-code-mode"></div>
<div id="when-fine-tuning-helps"></div>

# Code Mode for GraphQL schemas

[Code Mode](https://anoma.ly/notes/codemode/) gives your AI agent a
[sandbox](../codemode-reference.md#results-and-limits) where it can run code
against your GraphQL schema. In one [Rhai](https://rhai.rs/book/) script,
the agent can combine MockQL’s built-in functions to search for fields,
inspect types, draft a query, and validate its variables. In live mode, MockQL
introspects your endpoint and lets the script run validated queries.

You can connect a coding agent to an unfamiliar schema with one command.
The agent discovers what the schema supports at runtime, so you don’t need
to fine-tune a model, generate embeddings, or build a tool for each question.

{{#include ../../codemode-comparison.html}}

In this example, the agent replaces five type lookups and a validation call
with one `execute` call. The script finds `totalCommentsCount` and returns
only the validated query and variables. GitHub’s 1.5 MB schema and the
intermediate results stay out of the model’s context. The [benchmark repository](https://github.com/graphql/ai-wg/blob/552a5d7bccf6c866a5c08e23b95a5c7ab259f388/benchmark/evaluation/src/queries/all-schemas/gh-ext-017.yaml)
has three merged pull requests, so one page covers them all.

## Benchmarks

Agents used **31% to 41% fewer chat tokens** with MockQL v0.10.0 than
with the GraphQL AI working group’s schema slicer. We configured the slicer
to select parts of the schema using local Qwen3 embeddings. The trials
didn’t establish a difference in task success or median response time.

<figure class="bench-plot agent-plot" hidden>
  <figcaption>
    <span>Agent trials</span>
    <select aria-label="Agent metric">
      <option>Chat tokens</option>
      <option>Successful trials</option>
      <option>Median time</option>
      <option>95th percentile time</option>
      <option>Mean tool calls</option>
    </select>
    <select aria-label="Agent model">
      <option>Both models</option>
      <option>DeepSeek v4.1-1214</option>
      <option>Claude Haiku 5.5</option>
    </select>
  </figcaption>
  <div class="bench-bars" aria-live="polite"></div>
</figure>

DeepSeek v4.1-1214 and Claude Haiku 5.5 each tried 40 tasks per group
with both methods. The new short prompts contained one or two words.

<details id="codemode-agent-results">
<summary>Trial results and scoring</summary>

For full questions, the agent had to run a query that returned data and
give the correct answer. For keywords and short prompts, the submitted
query had to validate, return data without errors, and cover every
required schema member.

Token totals include input, output, and cached tokens across all trials,
including failures. They exclude embedding tokens. Times include retries.
Calls include the final submission.

**Both models**

| Prompt | Method | Chat tokens | Successes | Median | p95 | Mean calls |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| Full questions | MockQL | 3,140,879 | 53/80 | 3.84 s | 8.34 s | 3.75 |
| Full questions | Slicer | 4,573,794 | 52/80 | 4.15 s | 10.37 s | 3.83 |
| Keywords | MockQL | 4,261,797 | 36/80 | 7.14 s | 14.41 s | 5.91 |
| Keywords | Slicer | 7,228,034 | 34/80 | 7.38 s | 12.78 s | 4.79 |
| New short prompts | MockQL | 3,383,152 | 24/80 | 4.93 s | 9.16 s | 4.96 |
| New short prompts | Slicer | 4,929,908 | 23/80 | 5.38 s | 9.90 s | 4.41 |

**DeepSeek v4.1-1214**

| Prompt | Method | Chat tokens | Successes | Median | p95 | Mean calls |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| Full questions | MockQL | 1,026,431 | 29/40 | 2.30 s | 6.58 s | 3.95 |
| Full questions | Slicer | 1,717,626 | 27/40 | 2.56 s | 5.75 s | 3.93 |
| Keywords | MockQL | 2,145,236 | 20/40 | 6.74 s | 14.22 s | 7.70 |
| Keywords | Slicer | 3,945,001 | 18/40 | 5.67 s | 12.78 s | 5.68 |
| New short prompts | MockQL | 1,670,746 | 12/40 | 3.95 s | 8.90 s | 6.23 |
| New short prompts | Slicer | 2,842,447 | 10/40 | 4.10 s | 9.66 s | 5.15 |

**Claude Haiku 5.5**

| Prompt | Method | Chat tokens | Successes | Median | p95 | Mean calls |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| Full questions | MockQL | 2,114,448 | 24/40 | 4.89 s | 9.51 s | 3.55 |
| Full questions | Slicer | 2,856,168 | 25/40 | 5.12 s | 10.75 s | 3.73 |
| Keywords | MockQL | 2,116,561 | 16/40 | 7.60 s | 14.41 s | 4.13 |
| Keywords | Slicer | 3,283,033 | 16/40 | 8.01 s | 12.58 s | 3.90 |
| New short prompts | MockQL | 1,712,406 | 12/40 | 5.52 s | 9.49 s | 3.70 |
| New short prompts | Slicer | 2,087,461 | 13/40 | 5.98 s | 9.90 s | 3.68 |

On keywords, agents made more calls with MockQL, and the 95th percentile
response time (p95) rose by 1.62 seconds across both models.

</details>

### Schema search

A search counts as complete when one excerpt contains every required
schema member. We tested four versions of the same 408 public tasks.

<figure class="bench-plot search-plot" hidden>
  <figcaption>Complete searches <span>One square per task</span> <select aria-label="Search input"></select></figcaption>
  <div class="bench-pair" aria-live="polite"></div>
  <div class="bench-matrix" aria-hidden="true"></div>
  <div class="bench-key" aria-live="polite"></div>
  <div class="bench-net" aria-live="polite"></div>
</figure>

<details id="codemode-search-results">
<summary>Search results by prompt length</summary>

For the one- and two-word searches, we shuffled each keyword list and kept
the first one or two words.

| Input | MockQL | Slicer | Both | MockQL only | Slicer only | Neither |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| One word | 259 | 193 | 173 | 86 | 20 | 129 |
| Two words | 332 | 281 | 257 | 75 | 24 | 52 |
| Keywords | 397 | 369 | 366 | 31 | 3 | 8 |
| Full question | 391 | 367 | 359 | 32 | 8 | 9 |

</details>

We used the public tasks during development. On 300 new short prompts
for the same five APIs, MockQL returned 281 complete excerpts and the
slicer returned 274. The difference was inconclusive.

The [benchmark report](https://github.com/ExpediaGroup/mockql-rs/blob/v0.10.0/docs/codemode-benchmark.md)
includes the scoring rules, confidence intervals, and results for other
embedding strategies.

## Connect an MCP client

After you [install MockQL](https://github.com/ExpediaGroup/mockql-rs/blob/v0.10.0/README.md#install),
you can connect your agent through the Model Context Protocol (MCP).
For example, run this command in the directory that contains `schema.graphql`
to register MockQL with [Codex](https://developers.openai.com/codex/mcp/).
If you omit the transport, MockQL uses `stdio`. Pass `stdio` or `http` to choose one.

```bash
codex mcp add mockql -- mockql codemode stdio --schema "$PWD/schema.graphql"
```

To try the example above, download the GitHub benchmark schema and use
`github.graphql` in place of `schema.graphql`.

```bash
curl -fsSL -o github.graphql \
  https://raw.githubusercontent.com/graphql/ai-wg/552a5d7bccf6c866a5c08e23b95a5c7ab259f388/benchmark/evaluation/src/schemas/github/schema.graphql
```

<div id="use-your-own-schema"></div>

If your client uses an `mcpServers` configuration, add the following entry.
Replace `/data/github.graphql` with the absolute path to your file.

```json
{
  "mcpServers": {
    "github-codemode": {
      "command": "mockql",
      "args": ["codemode", "stdio", "--schema", "/data/github.graphql"]
    }
  }
}
```

MockQL loads the schema on the first tool call and keeps it until restart.
The [Code Mode reference](../codemode-reference.md#mcp-tools) describes all
three MCP tools. If you're upgrading from v0.10.0, replace `search({})` with
`reference({})` to get the Rhai API. `search` now requires a `query`.

### Serve over Streamable HTTP

Run `mockql codemode http` to serve the same tools over Streamable HTTP.
MockQL listens on `127.0.0.1:8080` by default and prints the URL to stderr.
Use `--port` to pick another port, or `--port 0` to let the operating system
pick a free port. Stop the server with Ctrl+C or, on Unix, `SIGTERM`.

```bash
mockql codemode http --schema schema.graphql
# stderr: http://127.0.0.1:8080/mcp

mockql codemode http --schema schema.graphql --port 9000
```

Point your MCP client at `/mcp`. MockQL handles each request independently
without a session ID.

```json
{
  "mcpServers": {
    "github-codemode": {
      "type": "http",
      "url": "http://127.0.0.1:8080/mcp"
    }
  }
}
```

MockQL implements MCP Streamable HTTP. It does not support the deprecated
`2024-11-05` HTTP+SSE routes (`GET /sse` and `POST /message`) or a `/health`
route. To block DNS rebinding, the server accepts only `localhost`,
`127.0.0.1` and `::1` in the `Host` header. It skips `Origin` checks and HTTP
authentication.

Every local client that reaches the port can use your `--header` credentials
and, if enabled, `--allow-mutations`. For that reason, `codemode http` listens
only on `127.0.0.1`, while `mockql proxy` listens on `0.0.0.0`. Omit
`--allow-mutations` and use a token with only the permissions you need.

<div id="build-and-validate-the-query"></div>
<div id="validate-the-request-offline"></div>
<div id="before-you-run-a-live-query"></div>

### Schema access and live data

| Server option | What the agent can do |
| --- | --- |
| `--schema` | Inspect a local schema and [validate requests offline](../codemode-reference.md#operation-validation). |
| `--graphql-url` | Inspect the schema through introspection and [run validated queries](../codemode-reference.md#live-operations) with your credentials. |

For a stdio client with live GitHub access, replace the `args` array in the
earlier stdio configuration with the following array. For HTTP, pass the same
`--graphql-url` and `--header` flags when starting `mockql codemode http`, and
keep upstream tokens out of client configuration. Use a token scoped to the
repositories you need.

```json
[
  "codemode", "stdio",
  "--graphql-url", "https://api.github.com/graphql",
  "--header", "Authorization: Bearer YOUR_TOKEN"
]
```

MockQL sends the header with introspection and each live request.
Mutations require `--allow-mutations`.
