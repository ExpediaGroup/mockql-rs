# mockql

Focus on the feature, not the fixture. GenAI-powered GraphQL response mocking via the `@mock` directive.

`mockql` is a thin, composable and standalone CLI that **decorates** any GraphQL server. 
A CLI is the smallest possible integration surface: any language, agent, script, or demo environment can run a process.

[![License](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](LICENSE-APACHE)
[![crates.io](https://img.shields.io/crates/v/mockql-cli.svg)](https://crates.io/crates/mockql-cli)

## Prerequisites
- One supported provider CLI installed and available on `PATH`
    - `claude`
    - `codex`
    - `opencode`
- Or an HTTP-backed provider with credentials.
    - `github-copilot`
    - `gemini`

## Install

```bash
curl -fsSL https://raw.githubusercontent.com/ExpediaGroup/mockql-rs/main/install | sh
```

Pin a version or choose a different install directory with environment variables:

```bash
curl -fsSL https://raw.githubusercontent.com/ExpediaGroup/mockql-rs/main/install | MOCKQL_VERSION=v0.0.4 sh
curl -fsSL https://raw.githubusercontent.com/ExpediaGroup/mockql-rs/main/install | MOCKQL_INSTALL_DIR="$HOME/bin" sh
```

Install with Cargo

```bash
cargo install mockql-cli
```

## Explore a schema with code mode

`mockql codemode` starts an MCP server over stdio or [Streamable HTTP](mdbook/src/commands/codemode.md#serve-over-streamable-http). [Connect your MCP client](mdbook/src/commands/codemode.md#connect-an-mcp-client) to explore a local schema or a GraphQL endpoint:

```bash
mockql codemode stdio --schema schema.graphql
# Serve Streamable HTTP at http://127.0.0.1:8080/mcp:
mockql codemode http --schema schema.graphql
# Load the schema through introspection:
mockql codemode stdio --graphql-url https://example.com/graphql
```

If you omit the transport, MockQL uses `stdio`. The HTTP server listens only on `127.0.0.1`. Every local client shares its `--header` credentials and `--allow-mutations` permission.

The server loads the schema once and searches it locally without an LLM provider. On a GitHub schema, call the MCP `search` tool with a question to see a [schema excerpt](mdbook/src/codemode-reference.md#schema-slices) showing related fields and how to reach them.

```json
{"query":"Who owns the forks of a repository?"}
```

You can also send keywords such as `{"query":"repository forks"}`. Use `{"query":["repository forks","owner login"]}` for separate topics. The excerpt may omit optional arguments or whole fields. To check several exact names at once, pass a Rhai script to `execute`.

```json
{"code":"inspect_schema([\"Query.repository\", \"Repository.forks\", \"Repository.owner\", \"RepositoryOwner\"])"}
```

[`inspect_schema`](mdbook/src/codemode-reference.md#batch-lookups) returns a map of signatures, type summaries and individual lookup errors. Use [`search_schema`](mdbook/src/codemode-reference.md#schema-search) to rank a phrase or a few alternatives, such as `search_schema(["forks", "repository copies"], #{kinds: ["field"], limit: 5})`. The [benchmark guide](docs/codemode-benchmark.md) shows how to compare retrieval with GraphQL AI working group strategies. Call `reference` with `{}` for schema counts, execution mode and the Rhai reference as plain text.

For a short clue, try [`query_examples("repository forks name")`](mdbook/src/codemode-reference.md#draft-a-query-from-keywords) in `execute`. It returns up to three locally validated GraphQL queries with their matching field coordinates. Check the path, add any missing selections and supply all declared variables.

When you know the fields, [`draft_query`](mdbook/src/codemode-reference.md#query-drafts) can fill missing required arguments with typed variables. Supply the values and use `validate_request(#{query: source, variables: #{id: "1"}})` to check inputs offline. With `--graphql-url`, pass the same map to `execute_operation(request)` to [run a live query](mdbook/src/codemode-reference.md#live-operations). Mutations require `--allow-mutations`. `--schema` stays offline.

## Demo

All use cases below use the public SWAPI GraphQL endpoint at <https://swapi-graphql.netlify.app>.

### Contextual field mocking

The real power shows up when you need *most* of a response from your actual backend, but one field isn't ready yet: 
Fetch real data like film `title` while mocking fields like `openingCrawl` and `director` in [`partial-list-items.graphql`](examples/swapi/partial-list-items.graphql).

![Partial list items demo](examples/swapi/partial-list-items.gif)

### Full mock

Generate the full operation response from the provider  in [`full-mock.graphql`](examples/swapi/full-mock.graphql).

![Full mock demo](examples/swapi/full-mock.gif)

### Nested object fields

Mock fields deep inside nested character data while preserving the real film query shape in [`nested-object-fields.graphql`](examples/swapi/nested-object-fields.graphql).

![Nested object fields demo](examples/swapi/nested-object-fields.gif)

### Schema extension

Fetch real film data and `@mock` an extended `productionBrief` field in [`schema-extension-example.graphql`](examples/swapi/schema-extension-example.graphql).

![Schema extension demo](examples/swapi/schema-extension.gif)

## How it works

![How mockql turns @mock into one GraphQL response](docs/assets/mockql-sequence.png)

`mockql` sits between your client and server as a thin layer. For every request it will:

- **Parse** — the operation is parsed and validated against your schema using [apollo-compiler](https://crates.io/crates/apollo-compiler).
- **Split** — `@mock`-annotated fields are separated from real fields. Real fields are forwarded upstream as normal. (If you know GraphQL Federation, this feels a lot like query planning.)
- **Prompt** — the operation, mocked fields, hints, and the relevant schema subset are assembled into a structured prompt. The operation and schema constrain the output shape: the LLM can't hallucinate fields that don't exist or return a string where an enum is expected.
- **Merge** — real upstream data and LLM-generated mock data are stitched back into a single response.

## Documentation

- [Getting started](https://opensource.expediagroup.com/mockql-rs)
- [`@mock` directive specification](docs/mock-specification.md)
- [Code Mode benchmark and reproduction steps](docs/codemode-benchmark.md)

## Examples

- [`swapi`](examples/swapi/README.md)
- [`countries`](examples/countries/README.md)
- [`pokemon`](examples/pokemon/README.md)
