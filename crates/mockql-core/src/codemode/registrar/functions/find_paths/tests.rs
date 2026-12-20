// Copyright 2026 Expedia, Inc.
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     https://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

use crate::codemode::ScriptRuntime;
use crate::to_schema_with_mock_directive;
use serde_json::{Value, json};
use std::fmt::Write;

fn runtime(sdl: &str) -> ScriptRuntime {
  ScriptRuntime::new(to_schema_with_mock_directive(sdl).unwrap())
}

fn path_steps(value: &Value) -> Vec<Vec<String>> {
  value
    .as_array()
    .unwrap()
    .iter()
    .map(|path| {
      path["steps"]
        .as_array()
        .unwrap()
        .iter()
        .map(|step| match step.get("type_condition") {
          Some(condition) => format!("... on {}", condition.as_str().unwrap()),
          None => step["name"].as_str().unwrap().to_owned(),
        })
        .collect()
    })
    .collect()
}

#[test]
fn resolves_abstract_targets_through_interface_and_union_refinements() {
  let schema = r#"
    type Query { result: Result node: Node item: Item }
    interface Node { id: ID! }
    interface Named implements Node { id: ID! label: String }
    type User implements Named & Node { id: ID! label: String }
    type Post implements Node { id: ID! title: String }
    union Result = User | Post
    type Item { id: ID! }
  "#;
  let value = runtime(schema)
    .execute(
      r#"[
        find_paths("Result", "Node"),
        find_paths("Node", "Named"),
        find_paths("Named", "Node"),
        find_paths("Item", "Node")
      ]"#,
    )
    .result
    .unwrap();
  assert_eq!(path_steps(&value[0]), vec![vec!["... on Node"]]);
  assert_eq!(value[0][0]["depth"], 0);
  assert_eq!(value[0][0]["to"], "Node");
  assert_eq!(path_steps(&value[1]), vec![vec!["... on Named"]]);
  assert_eq!(path_steps(&value[2]), vec![vec!["... on Node"]]);
  assert_eq!(value[3], json!([]));
}

const CATALOG: &str = r#"
schema { query: Root }
input Filter { n: Int! }
type Root {
  primary(owner: ID!, name: String!): Repository
  mirror: Repository
  node(id: ID!): Node
  search: SearchResult
  label: String
}
interface Node { id: ID! }
type Repository implements Node { id: ID! forks(first: Int): ForkConnection }
type User implements Node { id: ID! login: String }
union SearchResult = Repository | User
type ForkConnection { nodes: [Fork] }
type Fork { name: String }
"#;

#[test]
fn finds_custom_root_concrete_and_via_abstract_alternatives_with_arguments() {
  let value = runtime(CATALOG)
    .execute(r#"find_paths("Root", "Repository.forks", #{limit: 4})"#)
    .result
    .unwrap();
  assert_eq!(
    path_steps(&value),
    vec![
      vec!["mirror", "forks"],
      vec!["primary", "forks"],
      vec!["node", "... on Repository", "forks"],
      vec!["search", "... on Repository", "forks"],
    ]
  );
  let paths = value.as_array().unwrap();
  assert_eq!(
    paths[1],
    json!({
      "from": "Root",
      "to": "ForkConnection",
      "depth": 2,
      "steps": [
        {
          "coordinate": "Root.primary",
          "name": "primary",
          "signature": "primary(owner: ID!, name: String!): Repository",
          "type": "Repository",
          "named_type": "Repository"
        },
        {
          "coordinate": "Repository.forks",
          "name": "forks",
          "signature": "forks(first: Int): ForkConnection",
          "type": "ForkConnection",
          "named_type": "ForkConnection"
        }
      ],
      "required_arguments": [
        {"coordinate": "Root.primary(owner:)", "type": "ID!"},
        {"coordinate": "Root.primary(name:)", "type": "String!"}
      ]
    })
  );
  let scalar = runtime(CATALOG)
    .execute(r#"find_paths("Root", "String", #{limit: 1})"#)
    .result
    .unwrap();
  assert_eq!(path_steps(&scalar), vec![vec!["label"]]);
}

#[test]
fn avoids_fields_and_keeps_exact_field_coordinate_owners() {
  let value = runtime(CATALOG)
    .execute(r#"find_paths("Root", "Repository.forks", #{limit: 4, avoid_fields: ["Root.primary"]})"#)
    .result
    .unwrap();
  assert_eq!(
    path_steps(&value),
    vec![
      vec!["mirror", "forks"],
      vec!["node", "... on Repository", "forks"],
      vec!["search", "... on Repository", "forks"],
    ]
  );
  let owners = r#"
    type Query { first: OwnerA second: OwnerB }
    type OwnerA { target: Leaf }
    type OwnerB { target: Leaf }
    type Leaf { value: String }
  "#;
  let value = runtime(owners)
    .execute(r#"find_paths("Query", "OwnerA.target", #{limit: 5})"#)
    .result
    .unwrap();
  assert_eq!(path_steps(&value), vec![vec!["first", "target"]]);
  let value = runtime(owners)
    .execute(r#"find_paths("Query", "OwnerA.target", #{avoid_fields: ["Query.first"]})"#)
    .result
    .unwrap();
  assert_eq!(value, json!([]));
}

#[test]
fn resolves_a_coordinate_through_a_root_list_field() {
  let schema = "type Query { hello: String! myTrips(first: Int = 3): [Trip!]! } type Trip { id: ID! }";
  let value = runtime(schema)
    .execute(r#"find_paths("Query", "Trip.id", #{limit: 1})"#)
    .result
    .unwrap();
  assert_eq!(path_steps(&value), vec![vec!["myTrips", "id"]]);
  assert_eq!(value[0]["steps"][0]["coordinate"], "Query.myTrips");
  assert_eq!(value[0]["steps"][1]["coordinate"], "Trip.id");
}

#[test]
fn handles_empty_routes_cycles_and_unreachable_targets() {
  let schema = r#"
    schema { query: Start }
    type Start { loop: Loop value: String }
    type Loop { next: Loop leaf: Leaf }
    type Leaf { value: String }
    type Island { self: Island }
  "#;
  let mut mode = runtime(schema);
  assert_eq!(
    mode.execute(r#"find_paths("Loop", "Loop")"#).result.unwrap(),
    json!([{
      "from": "Loop",
      "to": "Loop",
      "depth": 0,
      "steps": [],
      "required_arguments": []
    }])
  );
  assert_eq!(
    path_steps(&mode.execute(r#"find_paths("Start", "Leaf")"#).result.unwrap()),
    vec![vec!["loop", "leaf"]]
  );
  assert_eq!(
    mode.execute(r#"find_paths("Start", "Island")"#).result.unwrap(),
    json!([])
  );
  assert_eq!(
    mode
      .execute(r#"find_paths("Start", "Leaf", #{max_depth: 1})"#)
      .result
      .unwrap(),
    json!([])
  );
}

#[test]
fn rejects_invalid_options_and_unknown_names() {
  let mut mode = runtime(CATALOG);
  for (script, expected) in [
    (r#"find_paths("Root", "Repository", #{limit: 0})"#, "limit"),
    (r#"find_paths("Root", "Repository", #{limit: 11})"#, "limit"),
    (r#"find_paths("Root", "Repository", #{limit: "3"})"#, "limit"),
    (r#"find_paths("Root", "Repository", #{max_depth: 0})"#, "max_depth"),
    (r#"find_paths("Root", "Repository", #{max_depth: 7})"#, "max_depth"),
    (r#"find_paths("Root", "Repository", #{max_depth: 1.5})"#, "max_depth"),
    (
      r#"find_paths("Root", "Repository", #{avoid_fields: "Root.mirror"})"#,
      "avoid_fields",
    ),
    (r#"find_paths("Root", "Repository", #{avoid_fields: [1]})"#, "string"),
    (
      r#"find_paths("Root", "Repository", #{avoid_fields: ["Root.missing"]})"#,
      "not an exact output field coordinate",
    ),
    (
      r#"find_paths("Root", "Repository", #{avoid_fields: ["Root"]})"#,
      "Type.field",
    ),
    (
      r#"find_paths("Root", "Repository", #{bogus: true})"#,
      "unknown option `bogus`",
    ),
    (r#"find_paths("Nope", "Repository")"#, "Nope"),
    (r#"find_paths("Root", "Nope")"#, "Nope"),
    (r#"find_paths("Root", "Root.missing")"#, "Root.missing"),
    (r#"find_paths("Root", "Root.mirror.extra")"#, "Type.field"),
    (r#"find_paths("Root", "Filter")"#, "input type"),
  ] {
    let error = mode.execute(script).result.unwrap_err();
    assert!(error.contains(expected), "{script}: {error}");
  }
}

#[test]
fn explores_alternative_fields_without_exhausting_the_budget() {
  let schema = r#"
    type Query { a: X b: X c: X }
    type X { p: Y }
    type Y { x: Z }
    type Z { a: Int }
  "#;
  let value = runtime(schema)
    .execute(r#"find_paths("Query", "Z", #{limit: 1})"#)
    .result
    .unwrap();
  assert_eq!(path_steps(&value), vec![vec!["a", "p", "x"]]);
}

#[test]
fn counts_zero_cost_abstract_refinements_regardless_of_schema_order() {
  let schema = r#"
    type Query { get: A }
    union A = B
    type B { y: C }
    union C = D
    type D { y: E }
    union E = F
    type F { id: ID }
  "#;
  let mut mode = runtime(schema);
  let target = mode.execute(r#"find_paths("Query", "F")"#).result.unwrap();
  assert_eq!(
    path_steps(&target),
    vec![vec!["get", "... on B", "y", "... on D", "y", "... on F"]]
  );
  let coordinate = mode.execute(r#"find_paths("Query", "F.id")"#).result.unwrap();
  assert_eq!(
    path_steps(&coordinate),
    vec![vec!["get", "... on B", "y", "... on D", "y", "... on F", "id"]]
  );
}

#[test]
fn expands_sibling_members_when_terminal_refinement_exists() {
  let schema = r#"
    type Query { search: SearchResult }
    union SearchResult = User | Organization
    type User { id: ID! }
    type Organization { owner: User }
  "#;
  let value = runtime(schema)
    .execute(r#"find_paths("Query", "User")"#)
    .result
    .unwrap();
  assert_eq!(
    path_steps(&value),
    vec![
      vec!["search", "... on User"],
      vec!["search", "... on Organization", "owner"],
    ]
  );
}

#[test]
fn ranks_by_total_steps_before_conditions_and_keeps_ranked_prefixes() {
  let schema = r#"
    type Query { node: Node a: Target b: Target c: Target }
    interface Node { id: ID }
    type Target implements Node { id: ID }
  "#;
  let mut mode = runtime(schema);
  let value = mode
    .execute(r#"find_paths("Query", "Target", #{limit: 3})"#)
    .result
    .unwrap();
  assert_eq!(path_steps(&value), vec![vec!["a"], vec!["b"], vec!["c"]]);
  let prefix = mode
    .execute(r#"find_paths("Query", "Target", #{limit: 1})"#)
    .result
    .unwrap();
  assert_eq!(path_steps(&prefix), vec![vec!["a"]]);
}

#[test]
fn reports_an_explicit_search_budget_error_when_states_exhaust_budget() {
  let mut sdl = String::from("type Query {");
  for field in 0..5_001 {
    write!(sdl, "f{field}: X ").unwrap();
  }
  sdl.push_str("z: Leaf } type X { leaf: Leaf } type Leaf { value: String }");
  let error = runtime(&sdl)
    .execute(r#"find_paths("Query", "Leaf")"#)
    .result
    .unwrap_err();
  assert!(error.contains("find_paths: search budget exceeded"), "{error}");
}
