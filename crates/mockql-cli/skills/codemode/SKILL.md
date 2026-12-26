---
name: codemode
description: Use the MockQL Code Mode MCP server for semantic search across GraphQL types and fields, tracing relationships, and writing, validating or executing operations. Use when the answer depends on the connected schema, even if the user describes a business need without naming a field.
---

# Explore a GraphQL schema with MockQL Code Mode

If you already have the operation, skip discovery. Use `validate(source)` for the document or `validate_request(request)` to check variable values too. If the user requests live data and execution is enabled, call `execute_operation(request)` directly. It validates before sending. Run mutations only on explicit request.

Pass a Rhai script as `code` to `execute`. Combine related lookups in one script. Each call starts with fresh variables. Return JSON values in the last expression, not raw GraphQL nodes. The result and logs share a 32 KiB limit. Set `text_only: true` if you only need JSON text.

## Choose a lookup

If you only have a question, start with `slice_schema` and the whole question. It returns the relevant fields, their arguments and root paths in one call. Look up only what the slice is missing, then validate the operation before running it.

Otherwise, choose by the result you need. Use the MCP `search` tool only for schema counts, execution mode or the Rhai reference.

- If you know the exact field, use `resolve_schema_coordinate("Repository.forks").signature`. If you're guessing the name, use a pattern or ranked search instead.
- For a type summary, use `describe_type("Repository", #{limit: 10})`. The limit is 1 to 50. Its `.fields` array already contains signature strings. For large definitions, page through `get_type("Repository").sdl.sub_string(0, 4000)`.
- For concrete types of an interface or union, use `describe_type("Node").possible_types`. If the summary is truncated, use `get_implementations(get_type("Node")).extract(0, 50).map(|t| t.name)` and advance the offset.
- For partial names, use `get_types_by_pattern("repo").extract(0, 5).map(|t| t.name)`, `get_fields_by_pattern("Repository", "fork").map(|f| f.signature)` or `get_root_fields_by_pattern("repo").query.map(|f| f.signature)`.
- For a known path, use `follow_fields("Repository", ["forks", "pageInfo"])`. To find routes to a type or field, use `find_paths(get_root_types().query, "Repository.forks", #{limit: 3})`. Both include required arguments. Use `get_root_types()` because root names vary by schema.
- For direct uses of a type, use `find_references("Repository", #{limit: 5}).items`. Each item exposes `.definition` in Rhai. `get_references` returns grouped coordinate strings instead.
- For ranked candidates, use `search_schema("repository forks owner", #{kinds: ["field"], limit: 5})`.
- For related fields and root paths together in SDL, use `slice_schema("repository forks owner login")`.

For a slice spanning multiple topics, pass up to four phrases in one array: `slice_schema(["repository forks", "owner login"])`. The default is 10,000 UTF-8 bytes from the query root. Set `max_bytes` up to 16,000 or select another root with `operation`. A slice may omit fields or be empty. Validate against the full schema.

## Rank candidates

`search_schema` accepts one nonblank string of up to 500 UTF-8 bytes. For multiword queries, use `kinds: ["field"]` or `kinds: ["object", "interface"]` to follow return types for related results.

Include likely identifiers in the same string as the question. `search_schema` returns an array. For field matches, `hit.coordinate` includes the owner and field name. Check `hit.signature` for the arguments and return type.

Use `kinds` to filter before MockQL applies `limit`. Omit it to search all kinds. For ranked fields on a known object or interface, use `search_schema("fork", #{on: "Repository", limit: 5})`. With `on`, omit `kinds` or pass `["field"]`.

| Target | Kinds |
| --- | --- |
| Types | `object`, `interface`, `union`, `enum`, `input_object`, `scalar` |
| Members | `field`, `argument`, `input_field`, `enum_value` |
| Directives | `directive`, `directive_argument` |

Kind aliases: `type` maps to `object`; `enumValue` maps to `enum_value`.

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
let forks = resolve_schema_coordinate("Repository.forks");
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

Omit `variables` if no values are needed. For multiple operations, set `operationName` on the map. If validation fails, inspect the affected type with `describe_type` or check a known field with `resolve_schema_coordinate`. Correct the operation and validate again. An empty error list does not verify live data or permissions.

## Run a live operation

Pass the same request map to `execute_operation(request)`. Check `response.errors` alongside `response.data`. A timed-out mutation may have succeeded. Verify its outcome before retrying.
