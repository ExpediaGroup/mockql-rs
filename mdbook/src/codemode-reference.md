# Code Mode reference

`mockql codemode` starts an MCP server over standard input and output. The server loads the schema on the first tool call and reuses it until it exits. If loading fails, the call returns the error and the next call tries again. The examples use the [Star Wars API](commands/codemode.md#connect-an-mcp-client).

```bash
mockql codemode --graphql-url https://swapi-graphql.netlify.app/graphql
```

## Code Mode skill

Clients that support [Skills over MCP](https://modelcontextprotocol.io/extensions/skills/overview) can load the `codemode` skill from the server. If your client uses the server name `mockql` as a namespace, look for `mockql:codemode`.

The skill teaches the agent to combine schema lookups in one Rhai script, enrich questions with likely schema terms, and validate operations locally. It ships with the CLI. Clients without skill support can still call both tools directly.

## MCP tools

| Tool | Arguments | Result |
| --- | --- | --- |
| `search` | `{}` | Schema counts, execution mode, Rhai function signatures, descriptions and read-only properties. |
| `execute` | `code` and optional `text_only` | The last expression in the script as `result` and any `print` output as `logs`. |

By default, `execute` returns both JSON text and `structuredContent`. With `text_only` set to `true`, the response contains only the JSON text.

```json
{
	"code": "get_root_types()",
	"text_only": true
}
```

## Field names and signatures

Pattern searches match part of a name and ignore case. An empty string matches every name. `get_type` and `get_field` require an exact, case-sensitive name.

```json
{
	"code": "get_root_fields_by_pattern(\"film\").query.map(|f| f.signature)"
}
```

To inspect all three roots, map the result directly. Matches appear in query, mutation, then subscription order. `operation` distinguishes roots even when fields share a name, `coordinate` uses the schema's actual root type, and `definition` provides the full field definition.

`get_fields` accepts either an exact type name or a type from `get_type`. `get_fields_by_pattern` accepts the same receivers, plus one case-insensitive substring or an array of 1 to 50 substrings (OR). It returns native `FieldDefinition` values in declaration order without capping result fields, or `[]` for other kinds. Use it when you know the owner type but not the field name.

```rhai
get_fields_by_pattern("Film", ["title", "director"]).map(|f| f.signature)
```

`describe_type` summarizes one exact type as a JSON-ready map with `name`, `kind`, `total` (number of matches in the main member list before `limit`), and `truncated` (true if any list was cut). It adds `fields` and `interfaces` for objects and interfaces, `possible_types` for interfaces and unions, `input_fields`, `required_fields`, and `is_one_of` for input objects, and `values` for enums. Scalars have only the common keys.

Options: `pattern` filters member names case-insensitively without filtering `interfaces` or `possible_types`; `limit` is an integer from 1 to 50, default 20; `include_deprecated: true` keeps deprecated members, default `false`.

```rhai
get_root_fields_by_pattern("film").map(|f| #{
	operation: f.operation,
	coordinate: f.coordinate,
	field: f.signature,
	children: describe_type(f.type.named_type, #{limit: 5}).fields
})
```

## Schema slices

Schema slicing is optional. If you already know the operation, you can validate it directly. Use `slice_schema` when you need related fields and their paths from an operation root together. It returns a string of GraphQL schema definition language (SDL), not a query or data.

```rhai
slice_schema("film characters and their homeworlds")
```

When a question spans separate parts of the schema, pass one phrase per part: MockQL ranks each phrase separately and takes matches from each in turn.

```rhai
slice_schema(["film characters", "person homeworld"], #{max_bytes: 6000})
```

Pass one nonblank phrase or an array of 1–4 such phrases, each at most 500 UTF-8 bytes. MockQL interleaves ranked field matches, connects reachable fields to the root and adds nearby fields as space permits.

- `operation` selects the schema's `query` (default), `mutation` or `subscription` root. An unavailable root is an error. This only inspects the schema; it never runs an operation.
- `max_bytes` limits the SDL string to 1–16,000 UTF-8 bytes (default 10,000), not tokens. If no reachable match is found or no excerpt fits, the result is `""`.

Treat the slice as a guide, not a standalone schema. It can omit fields, including optional input fields, or show only a type name (for example, for a large enum). Use `get_type` for a full definition and `validate` to check a draft against the full schema.

## Schema search

The first `search_schema` or `slice_schema` call builds a shared Tantivy index in memory. The index covers names, descriptions, and related schema terms. Later calls in the same session reuse it.

```rhai
search_schema("film characters", #{kinds: ["field"], limit: 5})
```

For one multiword question, filter to `field` alone or to `object`, `interface`, or both. MockQL starts with BM25 matches and follows one step through declared return types, looking through Relay connections to their nodes. Related fields can appear without matching the question directly. A highly ranked parent can crowd out direct matches. With a limit of at least 10, the first ten field results retain the top two lexical field matches when available.

Identifiers, coordinates, unfiltered searches and other kind combinations use lexical search. Both paths run locally without embeddings or a model call.

Add `on` to search only output fields declared directly by one exact, case-sensitive object or interface type. MockQL filters by owner before ranking and applying `limit`, and uses lexical BM25 ranking without following return types. With `on`, omit `kinds` or pass `kinds: ["field"]`; other kinds are an error.

```rhai
search_schema("title", #{on: "Film", limit: 3}).map(|hit| hit.coordinate)
```

The graph ranking heuristics were developed on the GraphQL AI working group's public retrieval prompts, not a held-out evaluation. Those prompts exercise field-only and combined object/interface searches; single-kind type filters are covered by unit tests. English stemming can treat words such as `listing` as common words in a question.

| Input | Accepted values |
| --- | --- |
| Query | One nonblank string of up to 500 UTF-8 bytes. Append likely schema terms to the question in the same string. |
| `limit` | An integer from 1 to 50. The default is 10. |
| `kinds` | A nonempty array of kinds. MockQL filters results before applying the limit. The default includes all kinds. |
| `on` | An exact object or interface type name. Returns only that type's output fields, implies field-only results, and filters before the limit. |

`search_schema` returns an array of `SearchResult` objects in rank order, or `[]` if nothing matches. JSON results contain `coordinate`, `kind`, and `signature`. Rhai also exposes `name`, `description` when present, and `definition`.

`hit.definition` gives the same schema definition as `resolve_schema_coordinate(hit.coordinate)`.

```rhai
let hits = search_schema("homeworld", #{kinds: ["field"]});
hits.map(|hit| [hit.coordinate, hit.definition.type.named_type])
```

| Schema element | Values for `kinds` |
| --- | --- |
| Types | `scalar`, `object`, `interface`, `union`, `enum`, `input_object` |
| Fields and values | `field`, `argument`, `input_field`, `enum_value` |
| Directives | `directive`, `directive_argument` |

Aliases: `type` maps to `object`, and `enumValue` maps to `enum_value`.

## Return types

`type.text` preserves list and non-null markers. `type.named_type` strips them. For `FilmCharactersConnection.characters`, the two values are `[Person]` and `Person`.

Rhai also accepts `type.signature` for `type.text` and `.args` for `.arguments`. The getters `named_type`, `is_list`, `is_non_null`, `type_kind`, `is_required`, `has_default_value`, `default_value` and `deprecation_reason` also accept camelCase, for example `field.type.namedType`. These aliases apply only to native getters. Map keys, JSON output and the `search` reference keep their original names.

```rhai
let field = get_field(get_type("FilmCharactersConnection"), "characters");
describe_type(field.type.named_type, #{limit: 5}).fields
```

`get_implementations` (alias `get_possible_types`) lists the possible concrete types for both interfaces and unions:

```rhai
get_implementations(get_type("Node")).map(|t| t.name)
```

## Paths and references

`get_root_types()` returns the name of each root type in the schema. SWAPI calls its query root `Root` instead of `Query`.

```rhai
let root = get_root_types().query;
shortest_path(root, "Film")  // ["film"]
```

`shortest_path` returns the path with the fewest fields. For ties, it prefers fewer type conditions such as `... on Person`. The path omits field arguments; use `follow_fields` or `find_paths` for signatures, types, and required arguments.

An interface or union counts as a match if it shares a possible object type with the current selection.

| Case | `shortest_path` result |
| --- | --- |
| Both names identify the same type | `[]` |
| No path connects the types | `()` in Rhai, `null` in JSON |
| Either name is unknown | Error |

`follow_fields(from, steps)` validates one output path from an exact type name. Each step is a field name or a type condition such as `"... on Person"`; a condition refines the current object, interface, or union to an overlapping type. Paths allow at most 16 steps; unknown types or fields, impossible refinements, and aliases raise an error. It returns a field path map:

| Key | Value |
| --- | --- |
| `from`, `to` | Starting and ending type names. |
| `depth` | Number of field steps; type conditions do not increase it. |
| `steps` | Field and type condition steps in order. |
| `required_arguments` | Required arguments (non-null without defaults) of fields on the path, each `#{coordinate, type}`, for example hypothetical `#{coordinate: "Catalog.product(sku:)", type: "String!"}`. |

A field step contains `coordinate`, `name`, `signature`, `type`, and `named_type`. A type condition step contains `type_condition`. `type` preserves list and non-null markers; `named_type` strips them.

```rhai
let root = get_root_types().query;
follow_fields(root, ["film", "characterConnection", "characters", "homeworld"])
```

`find_paths(from, to, options)` returns an array of simple field path maps with the same signatures and required arguments as `follow_fields`. Results are ordered by fewest total path steps, then fewer type conditions, with deterministic ties. `to` is a named output type or an exact `Type.field` coordinate; a field target ends the path at that field. The same type returns one path with `depth: 0`; no route within `max_depth` returns `[]`. If the search exhausts its bounded traversal budget before reaching `limit`, `find_paths` raises an error; narrow `max_depth`, `avoid_fields`, or the endpoints.

| Option | Value |
| --- | --- |
| `limit` | An integer from 1 to 10. The default is 3. |
| `max_depth` | An integer from 1 to 6. The default is 4. Counts only field steps; type conditions do not count. |
| `avoid_fields` | An array of up to 64 exact `Type.field` coordinates to skip. |

```rhai
let root = get_root_types().query;
find_paths(root, "Person", #{limit: 3, max_depth: 4, avoid_fields: ["Film.planetConnection"]})
```

`get_references` lists only direct references. It groups them by `fields`, `arguments`, `input_fields`, and `directive_arguments`. Each entry is a coordinate string. A field that returns `[Person]` counts as a reference to `Person`.

```rhai
get_references("Person").fields.extract(0, 5)
```

`find_references(name, options)` returns direct uses as native `Reference` entries sorted by coordinate in `#{total, truncated, items}`, unlike ranked `SearchResult` results from `search_schema`. `total` counts matches after filtering, and `truncated` is true when `limit` cuts them. Each entry exposes `.coordinate`, `.kind`, `.signature`, and native `.definition`; JSON uses the same compact `coordinate`, `kind`, and `signature` keys.

| Option | Value |
| --- | --- |
| `pattern` | Case-insensitive substring of the reference coordinate. |
| `kinds` | Nonempty subset of `field`, `argument`, `input_field`, `directive_argument`. |
| `limit` | An integer from 1 to 50. The default is 20. |

```rhai
find_references("Person", #{kinds: ["field"], pattern: "characters", limit: 5}).items
```

`resolve_schema_coordinate` looks up a definition by its exact location in the schema, such as `Root.film(filmID:)`. The lookup skips the search index. Invalid or unknown coordinates raise an error.

The function accepts coordinates for types, fields, arguments, input fields, enum values, directives, and directive arguments.

```rhai
resolve_schema_coordinate("Root.film(filmID:)").type.text  // "ID"
```

`get_input_types` starts at a field, directive, argument, or input field. It follows required and optional inputs breadth-first, ignoring list and non-null markers. It returns each input object, scalar, and enum once, even when types refer back to each other.

```rhai
get_input_types(resolve_schema_coordinate("Film.characterConnection")).map(|t| t.name)
```

## Introspection

`get_types()` omits introspection types whose names start with `__`. `get_types_by_pattern("")` includes them.

```rhai
get_types_by_pattern("__").map(|t| t.name)
```

Introspection reports directive definitions but not every place the schema applies a directive. Older servers may omit deprecated inputs and `@oneOf` metadata.

| Schema detail | Source |
| --- | --- |
| `is_injected` | MockQL supplied the directive definition. |
| `is_builtin` | GraphQL defines the directive, such as `@oneOf`. Its signature may differ from the server's schema text. |
| Descriptions of `ID`, `String`, `Int`, `Float`, and `Boolean` | Apollo supplies these descriptions instead of the server. |

## Operation validation

`validate(source)` returns a list of errors or `[]` for a valid operation. `parse(source)` runs the same checks and returns a document or throws a detailed error. Neither function sends the operation to the server.

```rhai
validate(`{ film(filmID: "1") { title } }`)  // []
```

`validate(source)` checks the document, including literal `@oneOf` choices, without requiring runtime values. `validate_request(request)` also selects an operation and checks the supplied values. Both work offline.

```rhai
let source = `query Film($id: ID!) { film(filmID: $id) { title } }`;
let request = #{query: source, variables: #{id: "1"}};
validate_request(request)  // []
```

The request map accepts `query` (required GraphQL source), `variables` (optional map) and `operationName` (required for multiple operations). Omitted variables are treated as an empty map, so missing required inputs produce errors.

`validate_request` checks the entire document and the selected operation's inputs. You can check a mutation without enabling writes. Subscriptions are valid documents but unsupported as requests. An empty error list does not guarantee permissions or server-specific custom scalar rules.

## Live operations

With `--graphql-url`, `execute_operation(request)` performs the same checks as `validate_request` before sending the original inputs to the endpoint with the `--header` values used for introspection. `--schema` stays offline.

```rhai
let source = `query Film($id: ID!) { film(filmID: $id) { title } }`;
execute_operation(#{query: source, variables: #{id: "1"}})
```

Use `execute_operation(#{query: source})` without variables. For multiple operations, select one by name: `execute_operation(#{query: source, variables: #{id: "1"}, operationName: "Film"})`. The result is a map with `data`, `errors`, and `extensions` when present. Check `errors` even when you receive data. Validation, HTTP and transport failures throw script errors.

Queries work by default. `--allow-mutations` lets scripts change live data using the configured headers. A timeout does not mean a mutation failed: verify its outcome before retrying. Subscriptions are not supported.

## Operation visitors

The callback names select how `visit` walks a document. A single call cannot mix the two styles.

| Callback | What `visit` sees | Return value |
| --- | --- | --- |
| `Field` | Syntax nodes in source order. Each fragment definition appears once. | A syntax tree or a computed value. |
| `field` | Fields with their schema definitions. Each fragment spread expands where it appears. | `()` |

### Syntax tree callbacks

GraphQL.js names such as `Field`, `Name`, and `FragmentDefinition` select a depth-first walk of the syntax tree. This example collects each field's name, alias, and path.

```rhai
let doc = parse(`
	{ film(filmID: "1") { ...Details } }
	fragment Details on Film { display: title }
`);
let fields = [];
visit(doc, #{
	Field: |node, key, parent, path, ancestors| {
		fields.push([node.name.value, node.alias?.value, path]);
	}
});
fields
```

Callbacks can omit trailing arguments. At the root, `key` and `parent` are `()`. Both `path` and `ancestors` are empty arrays.

| Argument | Value |
| --- | --- |
| `node` | A GraphQL.js syntax tree node as a map without `loc`. |
| `key` | The property name or array index in `parent`. |
| `parent` | The map or array that contains the node. |
| `path` | The keys leading from the root to the node. |
| `ancestors` | The maps and arrays above `parent`, excluding `parent` itself. |

`Field: #{ enter: ..., leave: ... }` defines callbacks before and after the children. A handler for a specific kind overrides both top-level callbacks. A top-level callback can test `node.kind == Kind.FIELD`.

The optional third argument to `visit(root, visitor, visitorKeys)` replaces the default child keys for each specified kind.

| Return value | Effect |
| --- | --- |
| `()` | The walk continues without edits. |
| `false` on entry | The visitor skips the children and the node's leave callback. |
| `BREAK` | The walk stops. |
| `REMOVE` | The visitor deletes the node. |
| Replacement node | The visitor walks the replacement's children. |
| Computed value on leave | The value replaces the subtree in the result. |

### Edits and validation

Edits produce a new map, not a validated `ExecutableDocument`. The original document stays unchanged. `print_ast` converts a parsed document, a syntax tree map, or a subtree to GraphQL source.

This script removes `id`, collects the remaining field names, and checks the edited query with `validate`.

```rhai
let doc = parse(`{ film(filmID: "1") { title id } }`);
let edited = visit(doc, #{
	Field: |node| {
		if node.name.value == "id" { REMOVE } else { () }
	}
});
let names = [];
visit(edited, #{ Field: |node| names.push(node.name.value) });
let source = print_ast(edited);
#{ names: names, errors: validate(source) }
```

```json
{
	"result": {
		"names": ["film", "title"],
		"errors": []
	},
	"logs": []
}
```

### Typed callbacks

Lowercase callbacks are read-only. A `field` callback receives the parent type, response key, and field definition for each selection.

```rhai
let doc = parse(`
	{ film(filmID: "1") { ...Details } }
	fragment Details on Film { display: title }
`);
let fields = [];
visit(doc, #{
	field: |f| { fields.push([f.parent_type, f.response_key, f.definition.signature]); }
});
fields
```

On entry, `false` skips a subtree and `BREAK` stops the walk. On leave, only `BREAK` affects the walk. A leave callback can end with `stack.pop()` without changing the result.

## Results and limits

`execute` accepts JSON-compatible results such as `f.name` or `f.signature`, not raw GraphQL nodes. If a script fails, `execute` sets `isError` to `true` and returns the error and logs. The session stays open.

```rhai
print("First five fields");
describe_type("Film", #{limit: 5}).fields
```

Scripts cannot import files or choose a network destination. `--timeout` applies to introspection and live requests. Live requests also share the script's five-second deadline. `search` shows the active script limits.

| Resource | Limit |
| --- | --- |
| Script | MockQL allows 1,000,000 Rhai operations and checks a five-second deadline between operations. |
| Call depth | Debug builds allow 8 calls and release builds allow 64. Closures count toward the limit. |
| `visit` | 100,000 traversal events per call. GraphQL.js-style AST paths allow 128 steps, including array indices. |
| `print` | 64 KiB of captured output. |
| MCP response | The result and logs share a 32 KiB limit. Larger responses produce an error instead of a partial result. `.extract(offset, count)` returns a page of results. |
