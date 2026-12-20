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

`mockql codemode` starts a stdio MCP server. [Configure your MCP client](mdbook/src/commands/codemode.md#connect-an-mcp-client) to launch it with a local schema or a GraphQL endpoint:

```bash
mockql codemode --schema schema.graphql
# Or load the schema through introspection:
mockql codemode --graphql-url https://example.com/graphql
```

The server loads the schema once and runs Rhai scripts locally without an LLM provider. To list query fields and their return types, call the `execute` tool with:

```json
{"code":"get_root_fields_by_pattern(\"\").query.map(|f| [f.name, f.type.text])"}
```

For a [schema excerpt](mdbook/src/codemode-reference.md#schema-slices) showing related fields and how to reach them, use `execute`:

```json
{"code":"slice_schema(\"Who owns the forks of a repository?\")"}
```

A slice can omit fields or be empty. Use [`search_schema`](mdbook/src/codemode-reference.md#schema-search) for ranked matches or `resolve_schema_coordinate` for an exact lookup. Call `search` with `{}` for schema counts and the Rhai reference.

Use `validate_request(#{query: source, variables: #{id: "1"}})` to check inputs offline. With `--graphql-url`, pass the same map to `execute_operation(request)` to [run a live query](mdbook/src/codemode-reference.md#live-operations). Mutations require `--allow-mutations`. `--schema` stays offline.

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

## Examples

- [`swapi`](examples/swapi/README.md)
- [`countries`](examples/countries/README.md)
- [`pokemon`](examples/pokemon/README.md)
