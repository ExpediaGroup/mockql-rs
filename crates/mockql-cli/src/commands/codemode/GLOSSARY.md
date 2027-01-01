# Code Mode

In Code Mode, an agent can inspect a GraphQL schema on demand through three MCP tools. `search` requires one to four **search phrases** in `query` and returns a **schema slice**. `reference` takes no arguments and returns schema counts, execution mode and the Rhai API reference as plain text. With `execute`, the MockQL server runs the agent's **script**.

The following GitHub query asks for a repository's name and the names of up to five forks in alphabetical order.

```graphql
query Forks {
  repository(owner: "facebook", name: "react") {
    ...RepoName
    copies: forks(first: 5, orderBy: {field: NAME, direction: ASC}) {
      nodes { ...RepoName }
    }
  }
}

fragment RepoName on Repository { name }
```

## Language

### What runs and what gets checked

**Server instance**:
One running Code Mode process. It exposes a single GraphQL schema over stdio or **Streamable HTTP** with execution permissions fixed at startup.
_Avoid_: Session

**Streamable HTTP**:
The MCP transport that uses one HTTP endpoint. Clients send JSON-RPC requests over HTTP, and the server can stream responses as Server-Sent Events.
_Avoid_: MCP SSE, legacy HTTP+SSE

**Offline mode**:
A **server instance** with a local schema file. **Scripts** can inspect the schema and validate **requests** without contacting an upstream service.

**Live mode**:
A **server instance** with a schema loaded through upstream introspection. **Scripts** can send validated queries to that service and can send mutations only when the server operator enables writes.

**Script**:
A Rhai program the agent writes and the MockQL server runs. A script can inspect the schema, check a **request** or, in **live mode**, call `execute_operation` to send a **request** to the upstream service.

**Script output**:
The value of the **script**'s last expression in `result` and anything it printed in `logs`. On failure, the tool sets `isError` and returns `error` and `logs`.

**Document**:
GraphQL source containing **operations** and any named fragments they use. The example contains one **operation**, `Forks`, and one fragment, `RepoName`.

**Operation**:
A GraphQL query, mutation, or subscription. `Forks` is the operation name, while `forks` is a field name.
_Avoid_: Script

**Request**:
A map containing a **document** in `query`, optional `variables`, and an `operationName` to select one **operation** when the document contains several.

**Query draft**:
A locally validated query. `query_examples(intent)` proposes up to three drafts from field names or keywords. `draft_query(source)` completes an existing query. A draft can contain typed variables for missing required arguments and requested filters. The caller checks the selection and supplies the values.

**Validation**:
`validate(source)` checks that a **document** follows GraphQL rules and agrees with the schema. `validate_request(request)` also checks operation selection and variable values. Neither sends a request or proves the caller can access the data.

### Schema inspection

**Schema element**:
A named part of a schema, such as a type, field, argument, enum value, or directive. A field and the type it returns are separate elements.

**Schema coordinate**:
An exact, case-sensitive identifier for one **schema element**. `Repository.forks` identifies the field and `Repository.forks(first:)` identifies the `first` argument, regardless of its value in the query.
_Avoid_: Field path, response key

**Kind**:
The category of a **schema element**. `Repository.forks` has kind `field`, while `RepositoryConnection` has kind `object`.

**Definition**:
The schema's declaration of a **schema element**. For `Repository.forks`, it describes which arguments the field accepts and what it returns, not which arguments a particular query supplies.

**Required argument**:
An argument whose type is non-null and has no default value. It describes what the caller must supply, not a value supplied in a **document**.

**Signature**:
A short form of a **definition**, such as `nodes: [Repository]`. A field signature includes the name, any arguments and their defaults, and the return type.

**Type summary**:
A filtered, bounded view of a type, not its full **definition**; it may include only part of the type's fields or details.

**Schema slice**:
A size-limited excerpt showing relevant **field paths** from an operation root. A slice can omit fields, optional arguments, input fields, enum values and union members. Validate the resulting **request** against the full schema.

**Named type**:
The underlying type without list or non-null markers. `RepositoryConnection.nodes` returns `[Repository]`, so its named type is `Repository`.

**Possible type**:
A concrete object type that implements an interface or belongs to a union. `Repository` is a possible type for both the `Node` interface and the `SearchResultItem` union.

### Relationships between types

**Root field**:
A field on the type where an **operation** starts. In `Forks`, `Query.repository` is the root field and `Repository.forks` is a nested field.

**Reference**:
A direct use of a **named type** by a field, input field, field argument, or directive argument. `Repository.forks` refers to `RepositoryConnection` because it returns that type, even though `Repository` declares the field. A reference is not a ranked **search result**.

**Field path**:
A route from a type to a field or another type through output fields and any necessary **type conditions**. From `Query`, the field names `repository` then `forks` reach `RepositoryConnection` without specifying arguments or values.
_Avoid_: Schema coordinate

**Path step**:
A field or **type condition** in a **field path**. The path from `Query` through `repository`, `defaultBranchRef`, `target` and `... on Commit` to `changedFilesIfAvailable` has five steps and depth four because only fields count toward depth.

**Input type**:
A scalar, enum, or input object that describes an accepted value. The `orderBy` argument accepts a `RepositoryOrder` input object whose `direction` field uses the `OrderDirection` enum.

### Schema search

**Name pattern**:
A substring of a **schema element**'s name, ignoring ASCII letter case. `repo` matches the types `Repository` and `RepositoryOwner` as well as the field `repository` on `Query`.
_Avoid_: Regular expression

**Search phrase**:
Plain text that can match names, descriptions and related terms. For example, `"repository forks"` can identify a field on `Repository`. The `intent` parameter of `query_examples` accepts one or more search phrases or exact **schema coordinates**.
_Avoid_: Intent, query word

**Kind filter**:
A restriction on the **kinds** of **schema elements** eligible for a search. A field-only search excludes `RepositoryConnection` itself but can still find `Repository.forks`.

**Candidate**:
A **schema element** eligible under the **kind filter** that matches a **search phrase** or is related to a match through a parent or return type.

**Rank**:
The position of a **candidate** in the results. A search can use field names, descriptions and relationships between types. A field that ranks highly for several phrases can move up the combined list. A **kind filter** restricts which results compete for the available places.

**Search result**:
A **candidate** that ranks high enough to appear in the returned list. Its **schema coordinate** identifies the match, and its **definition** lets the agent check whether it answers the question.
_Avoid_: Answer, prediction

### Operation inspection

**Selection**:
A field, **fragment spread**, or inline fragment in an **operation** or fragment. The `forks` selection supplies `first` and `orderBy` and uses `copies` as an alias without changing the field **definition**.

**Response key**:
The alias of a field **selection**, or the field name when there is no alias. The query requests `forks` under the key `copies`, but `nodes` keeps its own name.

**Type condition**:
The type that determines where a fragment applies, such as `on Repository` in `fragment RepoName on Repository`. In a **field path**, a **path step** such as `... on Commit` narrows the selection to that type.

**Fragment spread**:
A **selection** that uses a named fragment at a particular point in an **operation** or another fragment. The two `...RepoName` spreads request the original repository's name and each fork's name.

**Syntax walk**:
A traversal of the **document** as written that can produce an edited copy. The example contains two **fragment spreads** but only one `name` **selection**, inside `RepoName`.

**Typed walk**:
A read-only traversal of every **operation** in a validated **document**, linking field **selections** to their schema **definitions**. It follows each **fragment spread**, so it visits `Repository.name` twice in the example, regardless of how many forks exist.
