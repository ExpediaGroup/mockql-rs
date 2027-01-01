# mockql-cli

The `mockql` binary runs GraphQL operations with `@mock` and inspects schemas.
This crate handles command-line arguments, files and network connections.
[`mockql-core`](../mockql-core) handles mocking and runs Rhai scripts.

## Subcommands

[`main.rs`](src/main.rs) parses the arguments and calls the matching module in [`commands/`](src/commands).

| Subcommand  | What it does |
|-------------|--------------|
| `oneshot`   | Runs one GraphQL operation and prints the result to stdout. |
| `proxy`     | Starts an HTTP server that mocks GraphQL responses and serves GraphiQL. |
| `schema`    | Prints the schema with `@mock`. Use `--minify` for compact output. |
| `codemode`  | Starts an MCP server over stdio or Streamable HTTP for inspecting a schema with Rhai. |
| `upgrade`   | Updates the CLI to the latest release. |

`oneshot` and `proxy` use `MockService` and require a provider.
`schema` and [`codemode`](../../mdbook/src/commands/codemode.md) do not.

## Code mode

[`transport/`](src/commands/codemode/transport) runs the stdio and Streamable HTTP transports.
[`server.rs`](src/commands/codemode/server.rs) exposes MCP capabilities, skills and resources.
[`worker.rs`](src/commands/codemode/worker.rs) loads the schema on the first tool call with the
[shared schema loader](src/commands/shared/schema_source.rs) and keeps one [Rhai sandbox](../mockql-core/src/codemode/tools/execute/mod.rs)
until the process exits. [`tools/mod.rs`](src/commands/codemode/tools/mod.rs) routes calls to three MCP tools.
[`search`](src/commands/codemode/tools/search.rs) requires a query and returns a schema slice,
[`reference`](src/commands/codemode/tools/reference.rs) takes no arguments and returns the Rhai API,
and [`execute`](src/commands/codemode/tools/execute.rs) runs a Rhai script.

Edit [skills/codemode/SKILL.md](skills/codemode/SKILL.md) to change the agent instructions.
[`skill.rs`](src/commands/codemode/skill.rs) builds the manifest and Markdown resource from that embedded file.
The [stdio tests](tests/codemode_mcp.rs) and [Streamable HTTP tests](tests/codemode_http.rs) check tool discovery, verify the embedded skill and exercise older clients.

## Glossary

The argument-level vocabulary a user encounters:

| Term                     | What it means                                                                                |
|--------------------------|----------------------------------------------------------------------------------------------|
| **Transport**            | How to reach the LLM: a local `cli` provider or an `http` provider                           |
| **Provider**             | The specific backend — `claude`/`codex`/`opencode` (CLI) or `github-copilot`/`gemini` (HTTP) |
| **Serialization format** | `json` or `toon` — how generated data is requested and parsed                                |
| **Schema source**        | A local SDL file *or* a URL to introspect                                                    |
| **Schema extension**     | Extra SDL applied before planning, so you can `@mock` not-yet-real fields                    |
| **Variables**            | Operation variables, read from a JSON file                                                   |
| **Headers**              | `name:value` pairs forwarded to the upstream GraphQL server                                  |

[`commands/shared/`](src/commands/shared) converts flags into `mockql-core` types.
For example, `TransportArg::into_provider_config` builds the `ProviderConfig` for `oneshot` and `proxy`.
If a command returns a `CliError`, `main` prints it to stderr and exits with a nonzero status.

## Install & usage

```bash
cargo install mockql-cli   # installs the `mockql` binary
```

Prerequisites, provider setup, end-to-end examples, and the directive spec live in the
top-level docs rather than here, to avoid duplication:

- [Project README](../../README.md) — install, prerequisites, demos
- [`@mock` directive specification](../../docs/mock-specification.md)
- [CLI providers](../../docs/provider-cli.md) · [HTTP providers](../../docs/provider-http.md)
- Examples: [`swapi`](../../examples/swapi/README.md), [`countries`](../../examples/countries/README.md), [`pokemon`](../../examples/pokemon/README.md)
