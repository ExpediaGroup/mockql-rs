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
use serde_json::json;

fn runtime(sdl: &str) -> ScriptRuntime {
  ScriptRuntime::new(to_schema_with_mock_directive(sdl).unwrap())
}

fn assert_errors(mode: &mut ScriptRuntime, cases: &[(&str, &[&str])]) {
  for (script, expected) in cases {
    let error = mode.execute(script).result.unwrap_err();
    for &part in *expected {
      assert!(error.contains(part), "{script}: {error}");
    }
  }
}

const CATALOG: &str = r#"
schema { query: Catalog }
input Filter { n: Int! }
type Catalog {
  search(filter: Filter!, ids: [ID!]!, limit: Int = 10, tenant: ID! = "default", note: String = null, cursor: ID): [Result!]!
}
union Result = User | Post
type User { id: ID!, name: String }
type Post { id: ID!, title: String }
"#;

#[test]
fn resolves_custom_roots_wrappers_and_required_arguments() {
  let result = runtime(CATALOG)
    .execute(r#"[follow_fields("Catalog", []), follow_fields("Catalog", ["search"]), follow_fields("User", ["name"])]"#)
    .result
    .unwrap();
  assert_eq!(
    result,
    json!([
      {"from": "Catalog", "to": "Catalog", "depth": 0, "steps": [], "required_arguments": []},
      {
        "from": "Catalog",
        "to": "Result",
        "depth": 1,
        "steps": [{
          "coordinate": "Catalog.search",
          "name": "search",
          "signature": "search(filter: Filter!, ids: [ID!]!, limit: Int = 10, tenant: ID! = \"default\", note: String = null, cursor: ID): [Result!]!",
          "type": "[Result!]!",
          "named_type": "Result"
        }],
        "required_arguments": [
          {"coordinate": "Catalog.search(filter:)", "type": "Filter!"},
          {"coordinate": "Catalog.search(ids:)", "type": "[ID!]!"}
        ]
      },
      {
        "from": "User",
        "to": "String",
        "depth": 1,
        "steps": [{
          "coordinate": "User.name",
          "name": "name",
          "signature": "name: String",
          "type": "String",
          "named_type": "String"
        }],
        "required_arguments": []
      }
    ])
  );
}

#[test]
fn reports_invalid_steps_with_step_and_owner_context() {
  assert_errors(
    &mut runtime(CATALOG),
    &[
      (
        r#"follow_fields("Catalog", ["missing"])"#,
        &["step 1", "Catalog", "missing"],
      ),
      (
        r#"follow_fields("Catalog", ["search", "name"])"#,
        &["step 2", "Result", "name"],
      ),
      (
        r#"follow_fields("Catalog", ["search", "... on User", "title"])"#,
        &["step 3", "User", "title"],
      ),
      (
        r#"follow_fields("User", ["label:name"])"#,
        &["step 1", "User", "label:name"],
      ),
      (
        r#"follow_fields("User", ["name", "extra"])"#,
        &["step 2", "String", "extra"],
      ),
      (r#"follow_fields("User", ["  "])"#, &["step 1", "User", "nonblank"]),
      (r#"follow_fields("Missing", [])"#, &["Missing"]),
    ],
  );
}

const ABSTRACT: &str = r#"
type Query { result: Result node: Node item: Item }
interface Node { id: ID! }
interface Named implements Node { id: ID! label: String }
type User implements Named & Node { id: ID! label: String friend(id: ID!): User }
type Post implements Node { id: ID! title: String }
union Result = User | Post
type Item { id: ID! }
"#;

#[test]
fn resolves_type_conditions_without_counting_them_as_depth() {
  let result = runtime(ABSTRACT)
    .execute(
      r#"
      let repeated = follow_fields("User", ["friend", "friend"]);
      [
        follow_fields("Query", ["result", "... on User", "friend"]),
        follow_fields("Result", ["... on Node"]),
        follow_fields("Node", ["... on Named"]),
        follow_fields("Result", ["... on Named"]),
        follow_fields("Named", ["... on Node", "... on User"]),
        follow_fields("Node", ["id"]),
        [repeated.depth, repeated.required_arguments.len()]
      ]"#,
    )
    .result
    .unwrap();
  assert_eq!(
    result[0],
    json!({
      "from": "Query",
      "to": "User",
      "depth": 2,
      "steps": [
        {
          "coordinate": "Query.result",
          "name": "result",
          "signature": "result: Result",
          "type": "Result",
          "named_type": "Result"
        },
        {"type_condition": "User"},
        {
          "coordinate": "User.friend",
          "name": "friend",
          "signature": "friend(id: ID!): User",
          "type": "User",
          "named_type": "User"
        }
      ],
      "required_arguments": [{"coordinate": "User.friend(id:)", "type": "ID!"}]
    })
  );
  assert_eq!(
    result[1],
    json!({
      "from": "Result",
      "to": "Node",
      "depth": 0,
      "steps": [{"type_condition": "Node"}],
      "required_arguments": []
    })
  );
  assert_eq!(result[2]["steps"], json!([{"type_condition": "Named"}]));
  assert_eq!(result[3]["to"], "Named");
  assert_eq!(result[4]["to"], "User");
  assert_eq!(
    result[4]["steps"],
    json!([{"type_condition": "Node"}, {"type_condition": "User"}])
  );
  assert_eq!(result[5]["steps"][0]["coordinate"], "Node.id");
  assert_eq!(result[6], json!([2, 1]));
}

#[test]
fn rejects_infeasible_refinements_and_unsupported_edges() {
  let mut mode = runtime(ABSTRACT);
  let ok = mode
    .execute(r#"follow_fields("Node", ["... on User", "... on Node", "... on User"])"#)
    .result
    .unwrap();
  assert_eq!(ok["to"], "User");
  assert_errors(
    &mut mode,
    &[
      (
        r#"follow_fields("Node", ["... on User", "... on Post"])"#,
        &["step 2", "User", "Post"],
      ),
      (
        r#"follow_fields("Node", ["... on User", "... on Node", "... on Post"])"#,
        &["step 3", "Node", "Post"],
      ),
      (
        r#"follow_fields("Node", ["... on Named", "... on Post"])"#,
        &["step 2", "Named", "Post"],
      ),
      (r#"follow_fields("Result", ["id"])"#, &["step 1", "Result", "id"]),
      (
        r#"follow_fields("Node", ["... on String"])"#,
        &["step 1", "Node", "String"],
      ),
      (
        r#"follow_fields("Node", ["... on Missing"])"#,
        &["step 1", "Node", "Missing"],
      ),
      (
        r#"follow_fields("User", ["...on Node"])"#,
        &["step 1", "User", "...on Node"],
      ),
      (r#"follow_fields("Item", ["id", "... on Query"])"#, &["step 2", "ID"]),
    ],
  );
}

#[test]
fn bounds_steps_and_requires_string_entries() {
  let mut mode = runtime("type Query { next: Query ok: Boolean }");
  let result = mode
    .execute(
      r#"
      let ok = [];
      for i in 0..16 { ok.push("next"); }
      let path = follow_fields("Query", ok);
      [path.depth, path.to, path.steps.len()]
      "#,
    )
    .result
    .unwrap();
  assert_eq!(result, json!([16, "Query", 16]));
  assert_errors(
    &mut mode,
    &[
      (
        r#"let s=[]; for i in 0..17 { s.push("next"); } follow_fields("Query", s)"#,
        &["17", "16"],
      ),
      (r#"follow_fields("Query", [1])"#, &["step 1", "string"]),
    ],
  );
}

#[test]
fn refinements_respect_narrowed_return_types_across_fields() {
  let mut mode = runtime(
    "type Query { shop: Store vendor: Vendor }
     interface Vendor { goods: Product }
     type Store implements Vendor { goods: Apple }
     type Market implements Vendor { goods: Product }
     interface Product { id: ID! }
     type Apple implements Product { id: ID! }
     type Pear implements Product { id: ID! }",
  );
  assert_errors(
    &mut mode,
    &[(
      r#"follow_fields("Query", ["shop", "... on Vendor", "goods", "... on Pear"])"#,
      &["step 4", "no overlapping concrete types"],
    )],
  );
  for steps in [
    r#""shop", "... on Vendor", "goods", "... on Apple""#,
    r#""vendor", "... on Market", "... on Vendor", "goods", "... on Pear""#,
  ] {
    let path = mode
      .execute(&format!(r#"follow_fields("Query", [{steps}, "id"])"#))
      .result
      .unwrap();
    assert_eq!(path["to"], "ID");
  }
}

#[test]
fn typename_is_a_leaf_on_every_composite() {
  let mut mode = runtime(ABSTRACT);
  for owner in ["User", "Node", "Result"] {
    let path = mode
      .execute(&format!(r#"follow_fields("{owner}", ["__typename"])"#))
      .result
      .unwrap();
    assert_eq!(path["steps"][0]["coordinate"], format!("{owner}.__typename"));
    assert_eq!(path["steps"][0]["type"], "String!");
  }
  assert_errors(
    &mut mode,
    &[
      (r#"follow_fields("ID", ["__typename"])"#, &["ID", "__typename"]),
      (r#"follow_fields("Query", ["__schema"])"#, &["Query", "__schema"]),
    ],
  );
}
