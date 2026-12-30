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
| `search` | `{"query":"film characters and their homeworlds"}` | A [schema slice](#schema-slices) as plain SDL text, starting at the query root. |
| `search` | `{}` | Schema counts, execution mode, Rhai function signatures, descriptions and read-only properties. |
| `execute` | `code` and optional `text_only` | The last expression in the script as `result` and any `print` output as `logs`. |

For `search`, pass one nonblank question or up to four topics, each at most 500 UTF-8 bytes. For example, `{"query":["film characters","planet climate"]}` searches both topics and returns a single excerpt. Include likely field names if you know them. The server treats the strings as data. SDL comments give guidance or explain when no matching path fits. Use `slice_schema` in a script for the excerpt alone or to change the root or size limit.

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

`get_field` and `get_fields` accept either an exact type name or a type from `get_type`. For a single field, `get_field("Film", "title").signature` returns its signature and raises an error if the type or field is unknown.

`get_fields_by_pattern` accepts the same receivers, plus one case-insensitive substring or an array of 1 to 50 substrings (OR). It returns native `FieldDefinition` values in declaration order without capping result fields, or `[]` for other kinds. Use it when you know the owner type but not the field name.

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

## Batch lookups

`inspect_schema` looks up 1–16 exact, case-sensitive type names or schema coordinates in one call. Each entry must be a nonblank string of at most 500 UTF-8 bytes. MockQL checks these limits before trimming names and combining duplicates.

```rhai
inspect_schema(["Root.film", "Root.film(filmID:)", "Film", "Person.homeworld"])
```

Return the map directly or index it by trimmed name, such as `results["Person.homeworld"]`. A type name yields the default `describe_type` summary. Its `.fields` entries are signature strings. If `truncated` is true, search all matching names with `get_fields_by_pattern("Film", ["title", "director"]).map(|f| f.signature)`. Use `get_fields("Film")` for every field definition, including deprecated fields. Members and directives yield signature strings. An invalid or unknown coordinate yields `#{error: ...}` for that key while other lookups still succeed.

## Schema slices

If you already know the operation, you can validate it directly. Otherwise, use `search` with a question or call `slice_schema` from a Rhai script. Both show related fields and paths from an operation root in GraphQL schema definition language (SDL).

```rhai
slice_schema("film characters and their homeworlds")
```

For several paths, pass one phrase per path. MockQL considers the leading match for each phrase first, then favors fields that rank highly for several phrases. For explicit coordinates, mutations and subscriptions, it takes turns across the lists.

```rhai
slice_schema(["film characters", "person homeworld"], #{max_bytes: 6000})
```

Pass one nonblank phrase or an array of 1–4 such phrases, each at most 500 UTF-8 bytes. MockQL connects reachable fields to the root and adds nearby fields as space permits. One or two keywords can also identify an argument, a nested input field or an enum value. When a word has no direct match, an unambiguous alternate spelling or a clue in an argument or input description can identify a field. Use `inspect_schema` to check its full signature. If there are no hits, try an alternative phrase or browse the first 40 query fields with `get_fields(get_root_types().query).map(|f| f.name).extract(0, 40)`. These are entry points for the entire API.

- `operation` selects the schema's `query` (default), `mutation` or `subscription` root. An unavailable root is an error. Slicing never runs an operation.
- `max_bytes` sets a budget of 1–38,912 UTF-8 bytes for the SDL string. A single query word made of ASCII letters defaults to 32 KiB. One phrase of 2–7 whitespace-separated words defaults to 38 KiB. Other requests, including batches of distinct phrases, default to 22 KiB. MockQL trims each phrase and removes duplicates before choosing the budget. If no reachable match is found or no excerpt fits, the result is `""`.

A slice preserves required arguments on the fields it shows and marks deprecated fields. It can omit optional arguments, input fields, enum values and union members. A type can appear by name without any of its fields. Treat the excerpt as a guide to writing the operation. Running it as a standalone schema can silently skip fields behind an interface. Check missing details with [`inspect_schema`](#batch-lookups) or `get_type("Film").sdl`. Use `validate_request` with the operation and its variables to check them against the full schema.

## Schema search

The first text search builds a local Tantivy index of names, descriptions and related terms. Later calls in the same session reuse it. A slice requested entirely by reachable field coordinates, such as `slice_schema(["Root.film", "Film.title"])`, can skip the index.

```rhai
search_schema("film characters", #{kinds: ["field"], limit: 5})
```

For an abbreviation, include the expanded name in the same call. For a vague term, add an alternative wording. MockQL combines the ranks from each phrase and, when the joined text fits in 500 bytes, a search for that text. One limit applies to the merged list.

```rhai
search_schema(["homeworld", "birth planet"], #{kinds: ["field"], limit: 5})
    .map(|hit| [hit.coordinate, hit.signature])
```

For short searches, try a type and a field together, such as `"film title"`. MockQL considers both `Film.title` and names such as `filmTitle`. A phrase without a kind filter can return related fields and types alongside arguments, input fields and other lexical matches.

Use `kinds: ["field"]` to find output fields, or `kinds: ["object", "interface"]` to find records. MockQL uses BM25 scores and declared field relationships, including the items behind Relay connections. A field name can help identify its owner or the type returned by a root field. For a short lookup, MockQL can suggest records by their initials or a three- or four-letter prefix. For example, `PO` can suggest `PurchaseOrder` and `Query.purchaseOrders`. Literal hits keep priority and `on` disables these suggestions. Confirm the name and signature before using a match. All ranking runs locally without model calls.

To restrict the search to a known owner, set `on` to the exact, case-sensitive name of an object or interface. MockQL ranks its declared output fields lexically and then applies `limit`. With `on`, omit `kinds` or pass `kinds: ["field"]`. Other kinds produce an error.

```rhai
search_schema("title", #{on: "Film", limit: 3}).map(|hit| hit.coordinate)
```

The GraphQL AI working group's public retrieval prompts were used during development. The benchmark guide in the repository distinguishes results on those prompts from additional short searches written for evaluation.

| Input | Accepted values |
| --- | --- |
| Query | One nonblank string or an array of 1–4 nonblank strings, each up to 500 UTF-8 bytes. MockQL trims the strings and combines duplicates. |
| `limit` | An integer from 1 to 50. The default is 10. |
| `kinds` | A nonempty array of kinds. MockQL filters results before applying the limit. The default includes all kinds. |
| `on` | An exact object or interface type name. Returns only that type's output fields, implies field-only results, and filters before the limit. |
| `fuzzy` | Set to `true` to suggest similar output field names. Defaults to `false`. |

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

The kind aliases `type`, `input` and `enumValue` map to `object`, `input_object` and `enum_value` respectively.

### Recover a misspelled field

For a likely typo, set `fuzzy: true`. Supply a field name of 4–64 ASCII letters. MockQL can suggest a missing, extra or substituted letter, or two adjacent letters in the wrong order.

```rhai
search_schema("releaseDte", #{on: "Film", fuzzy: true}).map(|hit| hit.signature)
```

If you don't know the owner, return the coordinates and check which type you can reach with [`find_paths`](#paths-and-references).

```rhai
search_schema("releaseDte", #{kinds: ["field"], fuzzy: true}).map(|hit| hit.coordinate)
```

Exact matches take priority. Spelling suggestions skip deprecated fields and require an explicit owner for mutation and subscription roots. Normal search matches can still appear in the list. Confirm the name and path before using a field.

## Return types

`type.text` preserves list and non-null markers. `type.named_type` strips them. For `FilmCharactersConnection.characters`, the two values are `[Person]` and `Person`.

Rhai also accepts `type.signature` for `type.text` and `.args` for `.arguments`. The getters `named_type`, `is_list`, `is_non_null`, `type_kind`, `is_required`, `has_default_value`, `default_value` and `deprecation_reason` also accept camelCase, for example `field.type.namedType`. These aliases apply only to native getters. Map keys, JSON output and the `search` reference keep their original names.

```rhai
let field = get_field("FilmCharactersConnection", "characters");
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

A field step contains `coordinate`, `name`, `signature`, `type`, and `named_type`. A type condition step contains `type_condition`. On objects, interfaces and unions, `"__typename"` can be the last step. `type` preserves list and non-null markers; `named_type` strips them.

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

The function accepts coordinates for types, fields, arguments, input fields, enum values, directives and directive arguments. A meta-field such as `__typename` has no declared schema coordinate. To check it on a composite type, use `follow_fields("Film", ["__typename"])`.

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

## Query drafts

`draft_query(source)` accepts one GraphQL query, fills in missing required field arguments with typed variables and returns the validated query as a string. It runs locally. You choose the fields, optional filters and pagination.

For example, given `product(id: ID!): Product` and `Product.title: String`, this script adds `$id: ID!` and checks the supplied value.

```rhai
let source = draft_query("{ product { title } }");
let request = #{query: source, variables: #{id: "A"}};
[source, validate_request(request)]
```

```json
["query($id: ID!) { product(id: $id) { title } }", []]
```

Existing arguments, aliases, variables and fragments are preserved. If you repeat a field at the same response path, MockQL fills missing arguments from other occurrences, including optional arguments, and reuses generated variables. Conflicting values remain errors. For example, `draft_query("{ product { title } product { __typename } }")` uses one `$id`. Arguments added to a shared fragment apply everywhere you spread it. Use separate aliases and fragments for independent lookups. Read the generated variable names before supplying values. A composite field with no selection gets `{ __typename }`. Replace that placeholder with the fields you need. The helper throws if the result is invalid or too large, or the document contains a mutation, subscription or multiple operations.

### Draft a query from keywords

Pass a phrase, 1–4 clues or an exact `Owner.field` to `query_examples`. Word order helps identify relationships. Exact coordinates are case sensitive. For a known path, try `query_examples(["Query.repository", "Repository.forks", "Repository.name"])`. When the exact coordinates form one path ending at a leaf, MockQL tries to include them in one draft. For independent roots or disconnected fields, check each suggestion separately. MockQL ignores invalid or deprecated coordinates. If other clues still match, a draft can omit the invalid coordinate. Check the entire selection before you execute it.

You get up to three maps with a `coordinate` and a complete `query` string. Each query passes local validation against the full schema. This helper never executes a query or proposes a mutation. It returns `[]` when it cannot find a usable query path.

```rhai
query_examples("repository forks name")
```

On GitHub, the first proposal selects `Repository.name` through `repository → forks → nodes`. Supply values for `$owner` and `$name`. Add pagination if you need it. The exact coordinate `Repository.name` by itself can also lead through `node(id:)`, so include the relationship when it matters.

A filter name between the relationship and the result can request an argument, including a member of an input object. For example, suppose `orders(status: Status, first: Int)` returns a list of `Order` objects with `code` and `total` fields.

```rhai
query_examples("orders status total")
```

The draft makes the variable required so that leaving it out cannot silently drop the requested filter.

```graphql
query($status_1: Status!) { orders(status: $status_1) { total } }
```

Supply a value for every variable the draft declares. If you want to pass `null` to an optional argument, use a nullable declaration in your own query. You can pass it to `draft_query` to complete other required arguments.

For an exact path with a few keywords, try `query_examples(["Query.orders", "code and total by status"])`. The word `by` marks `status` as a filter. When a word is both an argument and an output, use an exact coordinate such as `Order.code` for the output.

For several outputs, try `query_examples("show code and total for orders with status set")`. A compact form such as `query_examples("orders status first code total")` can bind two filters on the same path. For nested fields, put each filter after its relationship. For one- or two-letter filters, include the field that accepts the filter and use the exact spelling. When a word could name an output or a filter, check the alternatives. The helper tries up to four named relationships and two filters within six field or filter names. Use actual identifiers when possible. It can also recognize some names written with spaces, such as `recent orders` for `recentOrders`.

If the enum has a `SHIPPED` value, `query_examples("orders SHIPPED total")` can put it directly in the argument. Always check the selected path, variable names and types. A draft can omit requested fields or use `__typename` for a composite result. Edit it and call `validate_request` with the actual values before relying on it.

## Operation validation

`validate(source)` returns a list of errors or `[]` for a valid operation. `parse(source)` runs the same checks and returns a document or throws a detailed error. Neither function sends the operation to the server. When editing a query string in Rhai, `source.replace(old, new)` changes it in place. Then call `validate(source)`. Assigning the return value of `replace` loses the string.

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

Scripts cannot import files or choose a network destination. `--timeout` applies to introspection and live requests. Live requests also share the script's five-second deadline. Call `search` with `{}` to see the active script limits.

| Resource | Limit |
| --- | --- |
| Script | MockQL allows 1,000,000 Rhai operations and checks a five-second deadline between operations. |
| Call depth | Debug builds allow 8 calls and release builds allow 64. Closures count toward the limit. |
| `visit` | 100,000 traversal events per call. GraphQL.js-style AST paths allow 128 steps, including array indices. |
| `print` | 64 KiB of captured output. |
| MCP response | The result and logs share a 40 KiB limit. Larger responses produce an error instead of a partial result. `.extract(offset, count)` returns a page of results. |
