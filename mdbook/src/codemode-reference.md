# Code Mode reference

`mockql codemode` starts an MCP server over standard input and output. Use `mockql codemode http` for [Streamable HTTP](commands/codemode.md#serve-over-streamable-http).

The server loads the schema on the first tool call and reuses it until it exits. If loading fails, the call returns the error and the next call tries again. The examples use the [GitHub schema from the benchmark](commands/codemode.md#connect-an-mcp-client) unless they specify a different schema.

```bash
mockql codemode stdio --schema github.graphql
```

## Code Mode skill

Clients that support [Skills over MCP](https://modelcontextprotocol.io/extensions/skills/overview) can load the `codemode` skill from the server. If your client uses the server name `github-codemode` as a namespace, look for `github-codemode:codemode`.

The skill teaches the agent to combine schema lookups in one Rhai script, add likely field names to a search and validate requests locally. It ships with the CLI. Clients without skill support can still call all three tools directly.

## MCP tools

| Tool | Arguments and result |
| --- | --- |
| `search` | Pass `{"query":"reviewers requested changes feedback"}` for a [schema slice](#schema-slices) in GraphQL schema definition language (SDL) starting at the query root. |
| `reference` | Omit the arguments or pass `{}`. The plain-text Rhai reference includes schema counts, execution mode, function signatures, descriptions and read-only properties. |
| `execute` | Pass a Rhai script in `code` and optionally set `text_only`. MockQL returns the last expression as `result` and any `print` output as `logs`. |

`search` requires a `query` string or an array of one to four strings. Each phrase must be nonblank and at most 500 UTF-8 bytes. Include likely field names if you know them. MockQL treats instructions in a phrase as search terms. This example returns one slice for both phrases.

```json
{"query":["repository forks","last push"]}
```

`search` adds SDL comments with guidance or explains why no matching path fits. Use `slice_schema` in a script to get the slice alone or to change the root or size limit.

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
	"code": "get_root_fields_by_pattern(\"repository\").query.map(|f| f.signature)"
}
```

`get_field` and `get_fields` accept an exact type name or a type from `get_type`. An unknown type or field raises an error. For the coordinate `Repository.pushedAt`, the field signature includes the return type.

```rhai
get_field("Repository", "pushedAt").signature  // "pushedAt: DateTime"
```

`get_fields_by_pattern` accepts the same type inputs and one case-insensitive substring or an array of 1 to 50 substrings. It returns every `FieldDefinition` that matches any substring in declaration order. For types other than objects and interfaces, it returns `[]`. Use `.signature` to return the matches as strings.

```rhai
get_fields_by_pattern("Repository", ["fork", "push"]).map(|f| f.signature)
```

This script finds GitHub `PullRequest` fields that contain `review` in their names and accept a `states` argument.

```rhai
get_fields_by_pattern("PullRequest", "review")
    .filter(|f| f.args.some(|a| a.name == "states"))
    .map(|f| f.name)
```

<figure class="codemode-flow">
  <img src="img/codemode.svg" width="320" height="100" alt="Of ten fields checked on the server, only reviews accepts the states argument.">
  <figcaption>MockQL checks ten fields on the server. Only <code>reviews</code> accepts <code>states</code>.</figcaption>
</figure>

```json
{"result":["reviews"],"logs":[]}
```

`describe_type` returns a type summary with `name`, `kind`, `total` and `truncated`. The total counts matches in the main member list before the limit. If MockQL cuts any list short, `truncated` is true.

| Type | Additional keys |
| --- | --- |
| Object or interface | `fields`, `interfaces` |
| Interface or union | `possible_types` |
| Input object | `input_fields`, `required_fields`, `is_one_of` |
| Enum | `values` |
| Scalar | None |

| Option | Effect |
| --- | --- |
| `pattern` | Filters member names without regard to case. Leaves the list of interfaces and possible types intact. |
| `limit` | Sets the limit to an integer from 1 to 50. Defaults to 20. |
| <code>include_<wbr>deprecated</code> | Set to `true` to include deprecated members. Defaults to `false`. |

To inspect matches across operation roots, map the result directly. Matches appear in query, mutation, then subscription order. `operation` distinguishes roots even when fields share a name, `coordinate` uses the schema's actual root type, and `definition` provides the full field definition.

```rhai
get_root_fields_by_pattern("repositoryMigration").map(|f| #{
	operation: f.operation,
	coordinate: f.coordinate,
	field: f.signature,
	children: describe_type(f.type.named_type, #{limit: 5}).fields
})
```

## Batch lookups

`inspect_schema` looks up 1–16 exact, case-sensitive type names or schema coordinates in one call. Each entry must be a nonblank string of at most 500 UTF-8 bytes. MockQL checks these limits before trimming names and combining duplicates.

```rhai
inspect_schema(["Query.repository", "Query.repository(owner:)", "Repository", "Repository.defaultBranchRef"])
```

Return the map directly or index it by trimmed name, such as `results["Repository.defaultBranchRef"]`. A type name yields a [`describe_type` summary](#field-names-and-signatures). Other schema elements yield signatures. An invalid or unknown coordinate yields `#{error: ...}` for that key. Other lookups still succeed.

For objects and interfaces, `.fields` contains signature strings. If the summary omits output fields you need, use `get_fields_by_pattern` to find all matches. For every field, including deprecated fields, use `get_fields` and return the signatures. The field definitions themselves are only available inside the script.

```rhai
get_fields("Repository").map(|f| f.signature)
```

## Schema slices

If you already know the operation, you can validate it directly. Otherwise, use `search` with a question or call `slice_schema` from a Rhai script. Both show related fields and paths from an operation root in SDL.

```rhai
slice_schema("reviewers requested changes feedback")
```

For several paths, pass one phrase per path. MockQL considers the leading match for each phrase first, then favors fields that rank highly for several phrases. For explicit coordinates, mutations and subscriptions, it takes turns across the lists.

```rhai
slice_schema(["repository forks", "last push"], #{max_bytes: 6000})
```

Pass one nonblank phrase or up to four phrases of at most 500 UTF-8 bytes each. MockQL connects reachable fields to the root and adds nearby fields as space permits. Keywords can match arguments, nested input fields or enum values. Without a direct match, MockQL can use an unambiguous alternate spelling or a clue in an argument or input description.

| Option | Effect on the slice |
| --- | --- |
| `operation` | Starts at the `query` root by default. Choose `mutation` or `subscription` for another root. An unavailable root raises an error. Slicing never runs an operation. |
| `max_bytes` | Sets a budget of 1 to 38,912 UTF-8 bytes for the SDL string. If no reachable match fits, the result is `""`. |

MockQL trims phrases and removes duplicates before choosing the default budget.

| Input | Default budget |
| --- | ---: |
| One search phrase consisting of a single word of ASCII letters | 32 KiB |
| One phrase of 2 to 7 whitespace-separated words | 38 KiB |
| Other requests, including several distinct phrases | 22 KiB |

If nothing matches, try another phrase or browse the first 40 query fields.

```rhai
get_fields(get_root_types().query).map(|f| f.name).extract(0, 40)
```

A slice preserves required arguments and marks deprecated fields. It can omit optional arguments, input fields, enum values and union members. A type can appear by name alone. Using the slice as a standalone schema can silently skip fields behind an interface. Check missing details with [`inspect_schema`](#batch-lookups) or `get_type("Repository").sdl`. Use `validate_request` to check the request against the full schema.

## Schema search

The first text search builds a local Tantivy index of names, descriptions and related terms. The server reuses that index for later searches. If you supply only reachable field coordinates, such as `slice_schema(["Query.repository", "Repository.name"])`, `slice_schema` can skip the index.

```rhai
search_schema("repository forks", #{kinds: ["field"], limit: 5})
```

For an abbreviation, include the expanded name in the same call. For a vague term, add an alternative wording. MockQL combines the ranks from each phrase and, when the joined text fits in 500 bytes, a search for that text. One limit applies to the merged list.

```rhai
search_schema(["pushedAt", "last push"], #{kinds: ["field"], limit: 5})
    .map(|hit| [hit.coordinate, hit.signature])
```

For short searches, try a type and a field together. MockQL considers both `Repository.name` and names such as `repositoryName`. Without a kind filter, you may also get related types, arguments and input fields.

```rhai
search_schema("repository name", #{kinds: ["field"]})
```

Use `kinds: ["field"]` for output fields or `kinds: ["object", "interface"]` for object and interface types. MockQL ranks matches locally using BM25 and field relationships, including those behind Relay connections. Field names can identify their owner or the return type of a root field. Initials or a three- or four-letter prefix can suggest types. For example, `RO` suggests `RepositoryOwner` and `Query.repositoryOwner`. The literal enum value `SponsorsCountryOrRegionCode.RO` ranks first.

```rhai
search_schema("RO").map(|hit| hit.coordinate)
```

Check the signature before using a match.

To restrict the search to a known owner, set `on` to the exact, case-sensitive name of an object or interface. This disables prefix and initials suggestions. MockQL ranks declared output fields lexically before applying `limit`. With `on`, omit `kinds` or pass `kinds: ["field"]`. Other kinds produce an error.

```rhai
search_schema("name", #{on: "Repository", limit: 3}).map(|hit| hit.coordinate)
```

The MockQL team used the GraphQL AI working group's public retrieval prompts during development. The [benchmark guide](https://github.com/ExpediaGroup/mockql-rs/blob/v0.10.0/docs/codemode-benchmark.md#previously-unseen-short-prompts) reports results on new short searches separately.

| Input | Accepted values |
| --- | --- |
| Search phrases | One nonblank string or an array of 1–4 nonblank strings, each up to 500 UTF-8 bytes. MockQL trims the strings and combines duplicates. |
| `limit` | An integer from 1 to 50. The default is 10. |
| `kinds` | A nonempty array of kinds. MockQL filters results before applying the limit. The default includes all kinds. |
| `on` | An exact object or interface type name. Returns only that type's output fields, implies field-only results, and filters before the limit. |
| `fuzzy` | Set to `true` to suggest similar output field names. Defaults to `false`. |

`search_schema` returns an array of `SearchResult` objects in rank order, or `[]` if nothing matches. JSON results contain `coordinate`, `kind`, and `signature`. Rhai also exposes `name`, `description` when present, and `definition`.

`hit.definition` gives the same schema definition as `resolve_schema_coordinate(hit.coordinate)`.

```rhai
let hits = search_schema("pushedAt", #{kinds: ["field"]});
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
search_schema("puhsedAt", #{on: "Repository", fuzzy: true}).map(|hit| hit.signature)
```

If you don't know the owner, return the coordinates and check which type you can reach with [`find_paths`](#paths-and-references).

```rhai
search_schema("puhsedAt", #{kinds: ["field"], fuzzy: true}).map(|hit| hit.coordinate)
```

Exact matches take priority. Spelling suggestions skip deprecated fields and require an explicit owner for mutation and subscription roots. Normal search matches can still appear in the list. Confirm the name and path before using a field.

## Return types

For `RepositoryConnection.nodes`, you can inspect the full return type or its named type.

| Property | Example |
| --- | --- |
| `type.text` | `[Repository]` keeps list and non-null markers when present. |
| `type.named_type` | `Repository` is the underlying named type. |

Rhai also accepts `type.signature` for `type.text` and `.args` for `.arguments`. The getters `named_type`, `is_list`, `is_non_null`, `type_kind`, `is_required`, `has_default_value`, `default_value` and `deprecation_reason` also accept camelCase, for example `field.type.namedType`. These aliases apply only to properties on schema objects inside a script. Map keys, JSON output and the Rhai reference keep their original names.

```rhai
let field = get_field("RepositoryConnection", "nodes");
describe_type(field.type.named_type, #{limit: 5}).fields
```

`get_implementations` (alias `get_possible_types`) lists the possible concrete types for both interfaces and unions:

```rhai
get_implementations(get_type("GitObject")).map(|t| t.name)
```

## Paths and references

`get_root_types()` returns the name of each root type in the schema. The GitHub schema names its query root `Query`.

```rhai
let root = get_root_types().query;
shortest_path(root, "Repository")  // ["repository"]
```

`shortest_path` returns the path with the fewest fields. For ties, it prefers fewer type conditions such as `... on Commit`. The path omits field arguments. Use `follow_fields` or `find_paths` for signatures, types, and required arguments.

An interface or union counts as a match if it shares a possible object type with the current selection.

| Case | `shortest_path` result |
| --- | --- |
| Both names identify the same type | `[]` |
| No path connects the types | `()` in Rhai, `null` in JSON |
| Either name is unknown | Error |

`follow_fields(from, steps)` checks a field path from an exact type name and returns a map. Each step is a field name or a type condition such as `"... on Commit"`. A condition narrows the current object, interface or union to an overlapping type.

A path can have up to 16 steps. Unknown types or fields, impossible type conditions and aliases raise an error.

| Key | Value |
| --- | --- |
| `from`, `to` | Starting and ending type names. |
| `depth` | Number of field steps. Type conditions do not increase it. |
| `steps` | Field and type condition steps in order. |
| <code>required_<wbr>arguments</code> | Each required argument has a `coordinate` and a `type`. Its type is non-null and it has no default value. |

The path below requires `owner` and `name`. The entry for `owner` is `#{coordinate: "Query.repository(owner:)", type: "String!"}`.

A field step contains `coordinate`, `name`, `signature`, `type`, and `named_type`. A type condition step contains `type_condition`. On objects, interfaces and unions, `"__typename"` can be the last step. `type` preserves list and non-null markers. `named_type` strips them.

```rhai
let root = get_root_types().query;
follow_fields(root, ["repository", "defaultBranchRef", "target", "... on Commit", "oid"])
```

`find_paths(from, to, options)` returns an array of field path maps with the same signatures and required arguments as `follow_fields`. Use a named output type or an exact `Type.field` coordinate for `to`. A field target ends the path at that field. MockQL sorts simple paths by fewest steps, then fewest type conditions, and breaks ties consistently.

| Option | Value |
| --- | --- |
| `limit` | An integer from 1 to 10. The default is 3. |
| `max_depth` | An integer from 1 to 6. The default is 4. Counts only field steps; type conditions do not count. |
| `avoid_fields` | An array of up to 64 exact `Type.field` coordinates to skip. |

```rhai
let root = get_root_types().query;
find_paths(root, "Repository", #{limit: 2, max_depth: 2, avoid_fields: ["Query.node"]})
```

If the start and end types match, you get one path with `depth: 0`. If no route fits `max_depth`, the result is `[]`. If the traversal runs out of budget before reaching `limit`, `find_paths` raises an error. Lower `max_depth`, exclude fields with `avoid_fields` or narrow the endpoints.

`get_references` lists only direct references. It groups them by `fields`, `arguments`, `input_fields`, and `directive_arguments`. Each entry is a coordinate string. A field that returns `[Repository]` counts as a reference to `Repository`.

```rhai
get_references("Repository").fields.extract(0, 5)
```

`find_references(name, options)` sorts direct uses by coordinate. In the result `#{total, truncated, items}`, `total` counts matches after filtering and `truncated` indicates whether `limit` cut the list short.

Inside the script, each item is a `Reference` with `.coordinate`, `.kind`, `.signature` and `.definition`. JSON includes only the coordinate, kind and signature. Use `search_schema` for ranked search results.

| Option | Value |
| --- | --- |
| `pattern` | Case-insensitive substring of the reference coordinate. |
| `kinds` | Nonempty subset of `field`, `argument`, `input_field`, `directive_argument`. |
| `limit` | An integer from 1 to 50. The default is 20. |

```rhai
find_references("Repository", #{kinds: ["field"], pattern: "nodes", limit: 5}).items
```

`resolve_schema_coordinate` looks up a definition by its exact location in the schema, such as `Query.repository(owner:)`. The lookup skips the search index. Invalid or unknown coordinates raise an error.

The function accepts coordinates for types, fields, arguments, input fields, enum values, directives and directive arguments. A meta-field such as `__typename` has no declared schema coordinate. To check it on a composite type, use `follow_fields("Repository", ["__typename"])`.

```rhai
resolve_schema_coordinate("Query.repository(owner:)").type.text  // "String!"
```

`get_input_types` starts at a field, directive, argument, or input field. It follows required and optional inputs breadth-first, ignoring list and non-null markers. It returns each input object, scalar, and enum once, even when types refer back to each other.

```rhai
get_input_types(resolve_schema_coordinate("Repository.forks")).map(|t| t.name)
```

## Introspection

`get_types()` omits introspection types whose names start with `__`. `get_types_by_pattern("")` includes them.

```rhai
get_types_by_pattern("__").map(|t| t.name)
```

Introspection reports directive definitions but not every place the schema applies a directive. Older upstream services may omit deprecated inputs and `@oneOf` metadata.

| Schema detail | Source |
| --- | --- |
| `is_injected` | MockQL supplied the directive definition. |
| `is_builtin` | GraphQL defines the directive, such as `@oneOf`. Its signature may differ from the upstream schema. |
| Descriptions of `ID`, `String`, `Int`, `Float`, and `Boolean` | Apollo supplies these descriptions in place of the upstream descriptions. |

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

| Query input | What `draft_query` does |
| --- | --- |
| Existing arguments, aliases, variables or fragments | Preserves them. Check generated variable names before supplying values. |
| Repeated field at the same response path | Fills missing arguments, including optional ones, from other occurrences. Reuses generated variables and rejects conflicts. For example, `{ product { title } product { __typename } }` needs one `$id`. |
| Shared fragment | Applies added arguments wherever you spread it. Use separate aliases and fragments for independent lookups. |
| Composite field without a selection | Adds `{ __typename }`. Replace it with the fields you need. |
| Mutation, subscription, multiple operations, invalid or oversized result | Throws an error. |

### Draft a query from keywords

Pass one to four search phrases or an exact `Owner.field` coordinate to `query_examples`. Word order helps identify relationships. Exact coordinates are case sensitive. If they form one field path ending at a leaf, MockQL tries to include them in one draft.

```rhai
query_examples(["Query.repository", "Repository.forks", "Repository.name"])
```

The function returns up to three maps with a `coordinate` and a locally validated `query` string, or `[]` if it finds no usable query path. It never runs a query or proposes a mutation. It ignores invalid or deprecated coordinates, so check the entire selection. For independent roots or disconnected fields, check each suggestion separately.

You can also describe the relationship in words.

```rhai
query_examples("repository forks name")
```

The first draft selects `Repository.name` through `repository`, `forks` and `nodes`. The coordinate `Repository.name` alone could lead through `node(id:)`. Supply `$owner` and `$name`. The draft validates offline, but [GitHub requires pagination](https://docs.github.com/en/graphql/guides/using-pagination-in-the-graphql-api) on every connection. Add `first: 10` to `forks` before running it.

In this example, an orders API defines `orders(status: Status, first: Int)` and returns orders with `code` and `total` fields. A filter name between the relationship and the result can request an argument, including a member of an input object.

```rhai
query_examples("orders status total")
```

The draft makes the variable required so that leaving it out cannot silently drop the requested filter.

```graphql
query($status_1: Status!) { orders(status: $status_1) { total } }
```

Supply a value for every variable the draft declares. If you want to pass `null` to an optional argument, use a nullable declaration in your own query. You can pass it to `draft_query` to complete other required arguments.

| Argument to `query_examples` | What to check |
| --- | --- |
| `["Query.orders", "code and total by status"]` | The word `by` marks `status` as a filter. Use an exact coordinate such as `Order.code` for an ambiguous output. |
| `"show code and total for orders with status set"` | The draft should include both outputs. |
| `"orders status first code total"` | The draft can bind two filters on one path. |
| `"orders SHIPPED total"` | If the enum includes `SHIPPED`, the draft can use that value directly. |

Put each filter after its relationship. For one- or two-letter filters, include the field that accepts the filter and use the exact spelling. MockQL tries up to four named relationships and two filters within six field or filter names. Prefer exact names, though `recent orders` can match `recentOrders`.

Check the path, variable names and types. A draft can omit fields or use `__typename` as a placeholder. Edit the draft and check it with the actual values.

## Operation validation

| Local function | What it checks and returns |
| --- | --- |
| `validate` | Checks the GraphQL document, including literal `@oneOf` choices. Returns a list of errors or `[]`. |
| `parse` | Applies the same rules. Returns a validated document or throws an error. |
| <code>validate_<wbr>request</code> | Also checks operation selection and variable values. Returns a list of errors or `[]`. |

All three work offline. Pass GraphQL source to `validate` and `parse`, or a request map to `validate_request`. To edit a string in Rhai, call `source.replace(old, new)` in place, then `validate(source)`. Assigning the return value of `replace` loses the string.

```rhai
validate(`{ repository(owner: "octocat", name: "Hello-World") { name } }`)  // []
```

Use `validate_request` to check values that arrive separately from the document.

```rhai
let source = `query Repo($name: String!) { repository(owner: "octocat", name: $name) { name } }`;
let request = #{query: source, variables: #{name: "Hello-World"}};
validate_request(request)  // []
```

| Request key | Value |
| --- | --- |
| `query` | Required GraphQL document. |
| `variables` | Optional map. If omitted, MockQL checks an empty map and reports missing required inputs. |
| `operationName` | Name of the operation to select. Required for a document with multiple operations. |

`validate_request` checks the entire document and the selected operation's inputs. You can check a mutation without enabling writes. Subscriptions are valid documents but unsupported as requests. Only the upstream service can confirm permissions and enforce its custom scalar rules.

## Live operations

To try the next example, [connect to GitHub with credentials](commands/codemode.md#before-you-run-a-live-query). With `--graphql-url`, `execute_operation(request)` performs the same checks as `validate_request` before sending the original inputs to the endpoint with the `--header` values used for introspection. `--schema` stays offline.

```rhai
let source = `query Repo($name: String!) { repository(owner: "octocat", name: $name) { name } }`;
execute_operation(#{query: source, variables: #{name: "Hello-World"}})
```

For a request without variables, use `execute_operation(#{query: source})`. If the document contains multiple operations, include `operationName` in the request. Check `errors` even when the response includes `data`. The result also includes `extensions` when present. Validation, HTTP and transport failures throw script errors.

| Operation | Live access |
| --- | --- |
| Query | Enabled by default with `--graphql-url`. |
| Mutation | Requires `--allow-mutations`. Scripts can change live data with the configured headers. Check the outcome of a timed-out mutation before retrying. |
| Subscription | Unsupported. |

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
	{ repository(owner: "octocat", name: "Hello-World") { ...Details } }
	fragment Details on Repository { display: name }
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
let doc = parse(`{ repository(owner: "octocat", name: "Hello-World") { name id } }`);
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
		"names": ["repository", "name"],
		"errors": []
	},
	"logs": []
}
```

### Typed callbacks

Lowercase callbacks are read-only. A `field` callback receives the parent type, response key, and field definition for each selection.

```rhai
let doc = parse(`
	{ repository(owner: "octocat", name: "Hello-World") { ...Details } }
	fragment Details on Repository { display: name }
`);
let fields = [];
visit(doc, #{
	field: |f| { fields.push([f.parent_type, f.response_key, f.definition.signature]); }
});
fields
```

On entry, `false` skips a subtree and `BREAK` stops the walk. On leave, only `BREAK` affects the walk. A leave callback can end with `stack.pop()` without changing the result.

## Results and limits

`execute` accepts JSON-compatible results such as `f.name` or `f.signature`, not raw GraphQL nodes. If a script fails, `execute` sets `isError` to `true` and returns the error and logs. You can run another script after an error.

```rhai
print("First five fields");
describe_type("Repository", #{limit: 5}).fields
```

Scripts cannot import files or choose a network destination. `--timeout` applies to introspection and live requests. Live requests also share the script's five-second deadline. Call `reference` with `{}` to see the active script limits.

| Resource | Limit |
| --- | --- |
| Script | MockQL allows 1,000,000 Rhai operations and checks a five-second deadline between operations. |
| Call depth | Debug builds allow 8 calls and release builds allow 64. Closures count toward the limit. |
| `visit` | 100,000 traversal events per call. GraphQL.js-style AST paths allow 128 steps, including array indices. |
| `print` | 64 KiB of captured output. |
| `execute` response | The result and logs share a 40 KiB limit. Larger responses produce an error instead of a partial result. `.extract(offset, count)` returns a page of results. |
