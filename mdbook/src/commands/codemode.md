# Build a GraphQL query with Code Mode

Build a query that lists the characters in *A New Hope* and each character's homeworld. Use the public [Star Wars API](https://swapi-graphql.netlify.app/) (SWAPI). You don't need a schema file or an API token.

## Connect an MCP client

Add this server to your MCP client. The client starts `mockql codemode`, which reads the SWAPI schema on the first tool call and keeps it until the server exits.

```json
{
	"mcpServers": {
		"mockql": {
			"command": "mockql",
			"args": [
				"codemode",
				"--graphql-url",
				"https://swapi-graphql.netlify.app/graphql"
			]
		}
	}
}
```

## From a question to a validated query

Start with one MCP `search` call. You can use short keywords such as `{"query":"film characters homeworld"}`, split separate topics into `{"query":["film characters","person homeworld"]}` or send the whole question.

```json
{
	"query": "Which characters appear in the film A New Hope, and what are their homeworlds?"
}
```

The [schema slice](../codemode-reference.md#schema-slices) shows fields and their return types. Use `film` for a single film. The film lists planets and characters separately. To pair each character with their homeworld, select `homeworld` on the character.

```text
film(filmID: "1")
├── planetConnection → planets       Planets in the film
└── characterConnection → characters
    ├── name                         Character's name
    └── homeworld → name             Character's homeworld
```

### Check missing details

If the slice leaves out a field or type, check several exact names at once. Call `execute` with this [Rhai](https://rhai.rs/book/) script.

```json
{
	"code": "inspect_schema([\"Root.film\", \"Film.characterConnection\", \"FilmCharactersConnection.characters\", \"Person.homeworld\"])"
}
```

The [result map](../codemode-reference.md#batch-lookups) pairs each coordinate with its field signature. `characters` returns a list of `Person` objects. Each `Person` has a `homeworld` field of type `Planet`. If you don't know the exact names, use [ranked search](../codemode-reference.md#schema-search) to get the best matches and their signatures.

```rhai
search_schema("person homeworld", #{kinds: ["field"], limit: 5})
  .map(|hit| [hit.coordinate, hit.signature])
```

### Find the path to each character

Pass each script below as `code` to a separate `execute` call. SWAPI calls its query root `Root`. Get the `film` field definition and find the shortest path from its return type to `Person`. A path to `Planet` would go through `planetConnection` and skip the characters.

```rhai
let film = get_field("Root", "film");
shortest_path(film.type.named_type, "Person")
```

The result lists the fields to select under `film`, in order:

```json
[
	"characterConnection",
	"characters"
]
```

### Build and validate the query

If you know the fields, [`draft_query`](../codemode-reference.md#query-drafts) adds typed variables for any missing required field arguments. Keep optional arguments such as `filmID` in the query to specify which record you want.

```rhai
draft_query(`{ film(filmID: "1") { characterConnection { characters { name homeworld { name } } } } }`)
```

Start with `name` and `homeworld { name }`. Wrap that selection in `characters`, then in `characterConnection`. The script reads both names from the path. It supplies `filmID: "1"` because `shortest_path` omits arguments.

```rhai
let film = get_field("Root", "film");
let path = shortest_path(film.type.named_type, "Person");
let selection = "name homeworld { name }";
path.reverse();
for step in path {
	selection = `${step} { ${selection} }`;
}
let source = `query CharacterHomeworlds {
	${film.name}(filmID: "1") { title ${selection} }
}`;
print_ast(parse(source))
```

`parse` checks the query against the schema. `print_ast` returns the query below. Neither function sends the query to SWAPI.

```graphql
query CharacterHomeworlds {
	film(filmID: "1") {
		title
		characterConnection {
			characters {
				name
				homeworld {
					name
				}
			}
		}
	}
}
```
