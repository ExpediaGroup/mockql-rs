---
name: codemode
description: Use the MockQL Code Mode MCP server for semantic search across GraphQL types and fields, tracing relationships, and writing, validating or executing operations. Use when the answer depends on the connected schema, even if the user describes a business need without naming a field.
---

# Explore a GraphQL schema with MockQL Code Mode

**Aim for one `execute` call per question.** Pass values between functions in the same Rhai script. Make another call when the next step depends on your interpretation of the results.

Send the script as `code`. Its last expression is the result. If your client only needs JSON text, set `text_only: true` to skip the duplicate `structuredContent`. Each call starts with fresh variables.

## Choose a starting point

- For a question in everyday language, start with `slice_schema("repository forks owner login")` inside `execute`. It returns an SDL excerpt with paths from the query root. For multiple topics, pass up to four phrases: `slice_schema(["repository forks", "owner login"])`. Options: `#{operation: "query", max_bytes: 10000}`. A slice may omit fields or leave types empty. Check gaps with the helpers below and validate against the full schema.
- For an exact type summary, use `describe_type("Repository", #{limit: 10})`; use `get_type("Repository")` for the native definition or SDL, and `resolve_schema_coordinate("Repository.forks")` for one field.
- To find fields when you know only part of a name, use `get_fields_by_pattern("Repository", ["fork", "name"]).map(|f| f.signature)`. `get_fields` accepts either a type name or a type from `get_type`.
- For the possible concrete types of an interface or union, use `get_implementations(get_type("Node")).map(|t| t.name)` (alias: `get_possible_types`).
- If you know part of a root field name, use `get_root_fields_by_pattern("repo")`. Root type names vary by schema, so use `get_root_types()` instead of assuming `Query` or `Mutation`.
- For direct references, use `find_references("Repository", #{kinds: ["field"], limit: 5}).items`; `get_references("Repository")` returns grouped coordinate strings.
- For ranked matches with coordinates and definitions, use `search_schema`.

## Semantic search for types and fields

`search_schema` accepts one nonblank string of up to 500 UTF-8 bytes. For multiword queries, use `kinds: ["field"]` or `kinds: ["object", "interface"]` to follow return types for related results.

As you write the script, infer the GraphQL types, fields, and relationships needed to answer the question, even when it already uses domain terminology. Append the most relevant identifiers to the question in the same string, e.g. `"Who copied this repository? Repository forks owner login"`. Avoid redundant terms and extra calls for synonyms. Verify guesses against the returned definitions.

Use `kinds` to filter before MockQL applies `limit`. Omit it if you don't know which kinds to search. When you know the owner type, add `on: "Repository"` to search only that exact object or interface's fields before lexical ranking and `limit`; omit `kinds` or pass `["field"]`.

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

For "How can I page through a repository's forks?", inspect the field hits and follow the return type to `pageInfo`:

```rhai
let hits = search_schema(
	"How can I page through a repository's forks? Repository forks pageInfo",
	#{kinds: ["field"], limit: 5}
);
let connection = resolve_schema_coordinate("Repository.forks").type.named_type;
let page_info = follow_fields(connection, ["pageInfo"]);
#{
	forks: hits.map(|hit| [hit.coordinate, hit.signature]),
	pageInfo: page_info.steps,
	paging: describe_type(page_info.to, #{limit: 10}).fields
}
```

`Repository.forks` and `RepositoryOwner.repositories` both return `RepositoryConnection!`. Only `Repository.forks` lists forks of one repository. Use `first` for the page size and pass `endCursor` as `after` when `hasNextPage` is true. Use `find_paths` when you do not already know the path.

## Anti-patterns

| Avoid | Instead |
| --- | --- |
| Calling `search` before every script | Use `search` only for schema counts or the Rhai reference. Use `search_schema` inside `execute` to find fields. |
| Calling `execute` for each candidate | Loop over hits and inspect `hit.definition` directly or compose with `describe_type`, `follow_fields`, or `find_references`. |
| Repeated `get_fields(get_type(...))` calls | Use `describe_type("Type")` for a summary, `get_fields_by_pattern` for partial names, or `follow_fields`/`find_paths` for paths. |
| Assuming `get_references` includes definitions | `get_references` returns coordinate strings; use `find_references` for direct reference entries with `.definition`. |
| Returning raw definitions | Select JSON values such as `hit.coordinate` and `hit.signature`. Raw GraphQL nodes cannot be serialized. |
| Dumping the whole schema | Filter and summarize in Rhai. The result and logs share a 32 KiB limit. |
| Trusting the first hit | Check the owning type, arguments, and return type against the question. |

## Verify the answer

For schema questions, try different terms or follow references if a search misses. Once you have enough evidence, cite the relevant coordinates and stop. Report what you could not verify.

## Build and validate an operation

Find a path to the owning type with `find_paths(get_root_types().query, "Repository", #{limit: 3})` or `shortest_path(get_root_types().query, "Repository")`. `shortest_path` returns names and type conditions without arguments; `follow_fields` and `find_paths` return field signatures and `required_arguments`. Check each field's signature before writing the operation.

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

Omit `variables` if no values are needed. For multiple operations, set `operationName` on the map. Fix errors and rerun until the result is `[]`, or explain what remains unresolved. Validation alone does not verify live data or permissions.

## Run a live operation

When the user requests live data, use `execute_operation(request)` with the same map shape. It validates the request before sending it, so a separate validation call is optional. Check `response.errors` alongside `response.data`. `search` reports whether live operations are enabled.

Only run mutations the user explicitly requested. A timed-out mutation may have succeeded. Verify its outcome before retrying.
