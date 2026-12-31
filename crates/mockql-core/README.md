# mockql-core

The library behind the `mockql` binary. It takes a GraphQL operation that may carry
`@mock` directives, decides what to fetch for real and what to hallucinate, asks an
LLM provider for the mocked parts, and stitches everything back into one GraphQL
response.

If you're new here, this is the layer that does all the actual work — the
[`mockql-cli`](../mockql-cli) crate is just an entry point that wires up arguments and
calls into this crate.

## Code mode

Enable the `code-mode` feature to inspect a validated schema without `MockService`.
The [Code Mode glossary](../mockql-cli/src/commands/codemode/GLOSSARY.md) distinguishes schema coordinates, definitions, and search results.
Create one `ScriptRuntime` per schema. Call `runtime.slice_schema(vec![question])` with one to four strings to bind questions as data, or `runtime.execute(code)` for Rhai scripts.
In a script, [`inspect_schema`](../../mdbook/src/codemode-reference.md#batch-lookups) batches exact names and coordinates. Use `get_field("User", "name")` for a native field definition.
The [Rhai sandbox](src/codemode/tools/execute/mod.rs) resets variables, logs and execution limits on every call.
[`search_schema`](../../mdbook/src/codemode-reference.md#schema-search) and [`slice_schema`](../../mdbook/src/codemode-reference.md#schema-slices) share one local Tantivy index of GraphQL coordinates. The first text search builds the index and later scripts reuse it. Both accept a phrase or up to four phrases. `search_schema` ranks matches across the phrases. `slice_schema` reserves space for each topic before filling in nearby fields. A slice of reachable, exact field coordinates can bypass indexing.

The [registrar](src/codemode/registrar/mod.rs) builds the Rhai module.

- In [`functions/`](src/codemode/registrar/functions), each folder pairs a Rhai registration in `mod.rs` with its implementation in `definition.rs`. For example, see [`get_fields/`](src/codemode/registrar/functions/get_fields). Small predicates share `utilities.rs`.
- In [`types/`](src/codemode/registrar/types), each type has its own file under `schema/`, `executable/`, `shared/` or `projections/`. Register getters with `FuncRegistration::new_getter`.
- The MCP `reference` tool returns the [Rhai API](src/codemode/tools/reference/mod.rs) generated from Rhai registrations. Keep each function's signature and description together with `.with_params_info(...)` and `.with_comments(...)`.

### Following a schema search

Start in [`search_schema/`](src/codemode/registrar/functions/search_schema). `mod.rs` registers `search_schema` and `query_examples`. The implementation is split across these files.

- `request.rs` checks the query, kinds, and limit before the first index build.
- `coordinates.rs` collects searchable names and descriptions from GraphQL definitions.
- `index.rs` builds the index and ranks lexical matches with BM25. `index/graph.rs` follows field return types and combines lexical and graph scores for keyword searches.
- `paths.rs` caches routes from the query root and finds arguments, input fields and enum values that match a clue.
- `examples.rs` turns ranked fields and relationships into `query_examples` drafts. Each draft goes through the same completion and validation as `draft_query`.
- [`slice_schema/`](src/codemode/registrar/functions/slice_schema) connects ranked fields to the requested operation root. Its renderer fits field paths and input declarations into a byte limit. Validate operations against the original schema.

Only the final matches need a [coordinate lookup](src/codemode/registrar/functions/resolve_schema_coordinate/definition.rs).
The [search result projection](src/codemode/registrar/types/projections/search_result.rs) keeps the definition available to the script.
When the script returns a result, the [executor](src/codemode/tools/execute/mod.rs) serializes only its coordinate, kind, and signature.

## The request lifecycle

Every request flows through the same four stages (the same ones described in the
top-level README's *How it works*):

```
parse → split (plan) → prompt → merge
```

`MockService` (`service.rs`) is the front door. Give it a validated schema and an HTTP
client, then call `execute(MockServiceRequest)`. Internally it delegates planning to
the `MockPlanner` (`planner.rs`) and then acts on the resulting **plan**.

## Glossary

The vocabulary used throughout the codebase:

| Term                       | What it means                                                                                                                        |
|----------------------------|--------------------------------------------------------------------------------------------------------------------------------------|
| **`@mock` directive**      | The annotation users put on operations/fields to request generated data                                                              |
| **Scenario**               | The shape of the request after extraction: `NoMocks`, `Introspection`, `OperationMocked`, `AllTopLevelFieldsMocked`, `PartialMocked` |
| **Split / Plan**           | Deciding *how* to satisfy a request — the bridge from "scenario" to an executable strategy                                           |
| **Passthrough / Upstream** | Real fields forwarded to the actual GraphQL server                                                                                   |
| **Mocked fields**          | Fields tagged `@mock`, separated out to be generated                                                                                 |
| **Prompt**                 | The structured ask sent to a provider: operation + mocked fields + hints + minimized schema                                          |
| **Provider**               | The LLM backend that generates mock data (CLI or HTTP)                                                                               |
| **Merge**                  | Stitching upstream data and generated mock data into one response                                                                    |
| **Schema filter / Minify** | Trimming the schema down to just what the operation touches, then compressing it for the prompt                                      |
| **Schema extension**       | Caller-supplied SDL applied before planning, so you can `@mock` fields that don't exist upstream yet                                 |
| **Serialization format**   | How generated data is asked for and parsed — JSON or TOON                                                                            |

## The plan is the pivot

`MockPlan` is the single most important type to understand — it's the decision that
determines everything downstream. `MockService::execute` is essentially a `match` over it:

- **`NoMocks`** → forward the operation upstream untouched.
- **`Introspection`** → answer from the local schema, no network, no provider.
- **`FullMock`** → the whole operation is generated by the provider; no upstream call.
- **`PartialMock`** → execute the passthrough operation upstream, feed that real data
  into the prompt as context, generate the mocked fields, then **merge**.

The planner produces a `SplitResult`; `service.rs` converts it 1:1 into a `MockPlan`.
They're kept as separate types so planning stays free of execution concerns.

## Providers

A **provider** is anything that can turn a prompt into a response. Two families ship
in-tree:

- **CLI providers** shell out to a tool already on your `PATH` and authenticated:
  `claude`, `codex`, `opencode`.
- **HTTP providers** call an API with a credential from the environment:
  `github-copilot`, `gemini`.

## Further reading

The deep documentation lives outside this README so it isn't duplicated:

- [`@mock` directive specification](../../docs/mock-specification.md)
- [CLI providers](../../docs/provider-cli.md) · [HTTP providers](../../docs/provider-http.md)
- [Prompt example](../../docs/prompt-example.md)
- API docs: <https://opensource.expediagroup.com/mockql-rs>
