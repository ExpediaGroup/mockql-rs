# Build a GraphQL query with Code Mode

Build a query that lists the characters in *A New Hope* and each character's homeworld. Use the public [Star Wars API](https://swapi-graphql.netlify.app/) (SWAPI). You don't need a schema file or an API token.

## Connect an MCP client

Add this server to your MCP client. The client starts `mockql codemode`, which reads the SWAPI schema once at startup.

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

Call the `execute` tool with these arguments. The [Rhai](https://rhai.rs/book/) script finds query fields with `film` in their names and returns their types.

```json
{
	"code": "get_root_fields_by_pattern(\"film\").query.map(|f| [f.name, f.type.text])"
}
```

SWAPI returns two matches. Use `film` for a single film.

```json
{
	"result": [
		["allFilms", "FilmsConnection"],
		["film", "Film"]
	],
	"logs": []
}
```

## From a question to a validated query

> Which characters appear in *A New Hope*, and what are their homeworlds?

The film lists planets and characters separately. To pair each character with their homeworld, select `homeworld` on the character.

```text
film(filmID: "1")
├── planetConnection → planets       Planets in the film
└── characterConnection → characters
    ├── name                         Character's name
    └── homeworld → name             Character's homeworld
```

### Search the schema

Pass each script below as the `code` argument to a separate `execute` call. An agent can suggest several phrases for the same question. MockQL [ranks the matches locally with BM25](../codemode-reference.md#schema-search).

```rhai
let hits = search_schema(
	["film characters", "people in a movie", "character homeworld"],
	#{kinds: ["field"], limit: 10}
);
hits.map(|hit| [hit.coordinate, hit.definition.type.named_type])
```

Look for these pairs in the results. `characters` returns a list of `Person` objects. Each `Person` has a `homeworld` field of type `Planet`.

```json
[
	["FilmCharactersConnection.characters", "Person"],
	["Person.homeworld", "Planet"],
	["Film.characterConnection", "FilmCharactersConnection"]
]
```

### Find the path to each character

SWAPI calls its query root `Root`, so `Root.film` identifies the field we found earlier. Find the shortest path from its return type to `Person`. A path to `Planet` would go through `planetConnection` and skip the characters.

```rhai
let film = resolve_schema_coordinate("Root.film");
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

Start with `name` and `homeworld { name }`. Wrap that selection in `characters`, then in `characterConnection`. The script reads both names from the path. It supplies `filmID: "1"` because `shortest_path` omits arguments.

```rhai
let film = resolve_schema_coordinate("Root.film");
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
