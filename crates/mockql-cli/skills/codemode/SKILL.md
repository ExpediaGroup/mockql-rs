---
name: codemode
description: Use the MockQL Code Mode MCP server to find GraphQL types and fields, trace relationships, and write, validate or execute operations. Use when the answer depends on the connected schema, even if the user describes a business need without naming a field.
---

# Explore a GraphQL schema with MockQL Code Mode

If you already have the operation, skip discovery. Use `validate(source)` for the document or `validate_request(request)` to check variable values too. If the user requests live data and execution is enabled, call `execute_operation(request)` directly. It validates before sending. Run mutations only on explicit request.

If you have a question, start with one MCP `search` call such as `{"query":"Who owns the forks of a repository? Repository forks owner login"}`. For distinct topics, pass an array such as `{"query":["repository forks","owner login"]}`. The required `query` takes 1–4 nonblank phrases of up to 500 UTF-8 bytes each. The schema excerpt shows relevant fields, arguments and root paths. Call `reference` with `{}` for schema counts, execution mode and the full Rhai reference.

For details missing from the excerpt, pass a Rhai script as `code` to `execute`. Each call starts with fresh variables. Return JSON values in the last expression. The result and logs share a 40 KiB limit. Set `text_only: true` if you only need JSON text.

## Choose a lookup

- For 1–16 exact names or coordinates, use `inspect_schema(["Repository.forks", "RepositoryOrder", "OrderDirection"])`. Return the map directly. Each key holds a signature string, a type summary or `#{error: ...}`. If a type summary is truncated, search all matching field names with `get_fields_by_pattern("Repository", ["fork", "owner"]).map(|f| f.signature)`.
- For one field definition, use `get_field("Repository", "forks")`. Return its `.signature` or inspect its `.arguments`. Use `resolve_schema_coordinate("Repository.forks(first:)")` for an argument.
- For a type summary, use `describe_type("Repository", #{limit: 10})`. The limit is 1 to 50. Its `.fields` array contains signature strings, as does `inspect_schema(["Repository"]).Repository.fields`. For field objects, use `get_fields("Repository")`. For large definitions, page through `get_type("Repository").sdl.sub_string(0, 4000)`.
- For concrete types of an interface or union, use `describe_type("Node").possible_types`. If the summary is truncated, use `get_implementations(get_type("Node")).extract(0, 50).map(|t| t.name)` and advance the offset.
- For partial names, use `get_types_by_pattern("repo").extract(0, 5).map(|t| t.name)`, `get_fields_by_pattern("Repository", "fork").map(|f| f.signature)` or `get_root_fields_by_pattern("repo").query.map(|f| f.signature)`.
- For a known path, use `follow_fields("Repository", ["forks", "pageInfo"])`. To find routes to a type or field, use `find_paths(get_root_types().query, "Repository.forks", #{limit: 3})`. Both include required arguments. A `follow_fields` path can end with `"__typename"` on an object, interface or union. Use `get_root_types()` because root names vary by schema.
- For direct uses of a type, use `find_references("Repository", #{limit: 5}).items`. Each item exposes `.definition` in Rhai. `get_references` returns grouped coordinate strings instead.
- For a query from a short clue, try `query_examples("repository forks name")`. Each result has a `.coordinate` and a `.query` string. Use them directly. No query is sent.
- For ranked candidates, use `search_schema("repository forks owner", #{kinds: ["field"], limit: 5})`.

Use `slice_schema(["repository forks", "owner login"])` for multiple paths. A single query word made of ASCII letters defaults to 32 KiB. One phrase of 2–7 whitespace-separated words defaults to 38 KiB. Other requests, including batches of distinct phrases, default to 22 KiB. Pass a second argument such as `#{max_bytes: 6000}` to set the budget (1–38,912 bytes) or `#{operation: "mutation"}` to change the root. A slice can be empty or omit optional arguments, input fields, enum values or union members. Check the full signatures before retrying a failed validation.

## Rank candidates

`search_schema` accepts one phrase or an array of 1–4 phrases, each up to 500 UTF-8 bytes. For a vague term, try a second wording in the same call, such as `search_schema(["author", "created by"], #{kinds: ["field"], limit: 5})`. Repeated high ranks move a field up the combined list. Use `kinds: ["object", "interface"]` for records.

Try an abbreviation alongside its expansion, or give two related keywords together, such as `order total`. Short forms and alternate spellings can be ambiguous. Use an exact coordinate like `Order.total` to focus a slice. For longer questions, include likely identifiers in the same string. `search_schema` returns an array. For field matches, `hit.coordinate` includes the owner and field name. Check `hit.signature` for the arguments and return type.

Use `kinds` to filter before applying `limit` (1–50, default 10). Omit `kinds` for all kinds. For fields on one object or interface, set `on` to its exact name and omit `kinds`. For a possible typo, try `search_schema("forkCont", #{on: "Repository", fuzzy: true})`. Confirm the spelling and signature. If a short term has no match, try other words together or browse the entry points with `get_fields(get_root_types().query).map(|f| f.name).extract(0, 40)`.

| Target | Kinds |
| --- | --- |
| Types | `object`, `interface`, `union`, `enum`, `input_object`, `scalar` |
| Members | `field`, `argument`, `input_field`, `enum_value` |
| Directives | `directive`, `directive_argument` |

The kind aliases `type`, `input` and `enumValue` map to `object`, `input_object` and `enum_value` respectively.

On GitHub, "report a bug" can mean "create an issue". Inspect each candidate's required fields and up to three arguments that accept it:

```rhai
let hits = search_schema(
	"Which input lets me report a bug? createIssue CreateIssueInput",
	#{kinds: ["input_object"], limit: 3}
);
hits.map(|hit| #{
	input: hit.name,
	used_by: find_references(hit.name, #{kinds: ["argument"], limit: 3}).items.map(|r| r.coordinate),
	summary: describe_type(hit.name, #{limit: 5})
})
```

Choose `CreateIssueInput` because `Mutation.createIssue(input:)` accepts it. Its summary lists required fields, including `repositoryId` and `title`.

## Follow return types in the same script

Unlike summary strings, field definitions expose `.signature`, `.arguments` and `.type.named_type`. If you know `Repository.forks`, follow its return type to `pageInfo` without searching again:

```rhai
let forks = get_field("Repository", "forks");
let page_info = follow_fields(forks.type.named_type, ["pageInfo"]);
#{
	forks: forks.signature,
	pageInfo: page_info.steps,
	paging: describe_type(page_info.to, #{limit: 10}).fields
}
```

Use `first` for the page size and pass `endCursor` as `after` when `hasNextPage` is true.

For schema questions, stop when you can cite the relevant coordinates. Report what you could not verify.

## Build and validate an operation

For up to three validated suggestions, call `query_examples` with a phrase, 1–4 clues or an exact `Owner.field`. Try `query_examples("orders status code total")` for `code` and `total` on orders filtered by `status`. Put a filter right after its relationship, or name it with `by` as in `query_examples(["Query.orders", "code and total by status"])`. Check that the draft includes every requested coordinate. Invalid or deprecated coordinates are skipped. If you know the exact coordinates on a path, pass them together, for example `query_examples(["Query.orders", "Order.code", "Order.total"])`. Check for `[]` before indexing. Inspect the path and arguments, supply every variable, add any missing selections or pagination and replace `__typename` placeholders. A filter variable can be required in the draft even when the argument is optional in the schema. To pass an intentional `null`, write a query with a nullable variable when the schema allows it.

When you know the fields, `draft_query("{ repository { forks(first: 5) { nodes { name } } } }")` adds typed variables for the required `owner` and `name` arguments. Read the variable names from the result and supply their values. The helper accepts one query and never sends it. Choose optional filters and pagination yourself.

Use `validate(source)` to check a document without supplying variable values. This script checks a GitHub query for the next page of forks:

```rhai
let source = `query Forks($owner: String!, $name: String!, $after: String) {
	repository(owner: $owner, name: $name) {
		forks(first: 5, after: $after) {
			nodes { name }
			pageInfo { hasNextPage endCursor }
		}
	}
}`;
validate(source)
```

To check variable values offline, replace the last line with:

```rhai
let request = #{query: source, variables: #{owner: "facebook", name: "react"}};
validate_request(request)
```

In Rhai, `source.replace(old, new)` edits the string in place. Keep using `source` after the call.

Omit `variables` if no values are needed. For multiple operations, set `operationName` on the map. If validation fails, inspect the affected type with `describe_type` or check a known field with `resolve_schema_coordinate`. Correct the operation and validate again. An empty error list does not verify live data or permissions.

## Run a live operation

Pass the same request map to `execute_operation(request)`. Check `response.errors` alongside `response.data`. For a failed read, fix the selection or inputs and retry. Drop optional fields that cause errors. If a required field stays unavailable, say so. Keep values such as `null` and `[]` intact. A timed-out mutation may have succeeded. Verify its outcome before retrying.
