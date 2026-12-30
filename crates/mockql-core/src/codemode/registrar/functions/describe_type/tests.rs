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

const SCHEMA: &str = r#"
  schema { query: Root }
  type Root { viewer: User }
  interface Node { id: ID! }
  interface Named { name: String }
  interface NamedNode implements Named { name: String }
  type User implements Node & Named { id: ID! name: String old: String @deprecated(reason: "legacy") }
  type Post implements Node { id: ID! title: String }
  union SearchResult = User | Post
  input Filter @oneOf { id: ID name: String old: String @deprecated legacy: String }
  input BigInput { a: String! b: String c: String! }
  input Defaulted { a: String! b: String! = "x" }
  enum Status { ACTIVE INACTIVE OLD @deprecated }
  scalar DateTime
"#;

fn runtime(sdl: &str) -> ScriptRuntime {
  ScriptRuntime::new(to_schema_with_mock_directive(sdl).unwrap())
}

fn eval(runtime: &mut ScriptRuntime, code: &str) -> Value {
  runtime.execute(code).result.unwrap()
}

fn sorted_names(value: &Value) -> Vec<&str> {
  let mut names = value
    .as_array()
    .unwrap()
    .iter()
    .map(|item| item.as_str().unwrap())
    .collect::<Vec<_>>();
  names.sort_unstable();
  names
}

#[test]
fn inspects_types_and_exact_coordinates_in_one_script() {
  let mut runtime = runtime(&format!(
    "{SCHEMA}
     directive @tag(level: Int = 2) repeatable on FIELD | OBJECT
     extend type Root {{ users(status: Status = ACTIVE): [User!]! }}"
  ));
  let batch = eval(
    &mut runtime,
    r#"inspect_schema(["User", "Node", "SearchResult", "Filter", "Status", "DateTime",
      "Root.users", "Root.users(status:)", "Node.id", "Defaulted.b", "Status.OLD", "@tag", "@tag(level:)"])"#,
  );
  for name in ["User", "Node", "SearchResult", "Filter", "Status", "DateTime"] {
    assert_eq!(batch[name], eval(&mut runtime, &format!(r#"describe_type("{name}")"#)));
  }
  assert_eq!(batch["Root.users"], "users(status: Status = ACTIVE): [User!]!");
  assert_eq!(batch["Root.users(status:)"], "status: Status = ACTIVE");
  assert_eq!(batch["Node.id"], "id: ID!");
  assert_eq!(batch["Defaulted.b"], r#"b: String! = "x""#);
  assert_eq!(batch["Status.OLD"], "OLD");
  assert_eq!(
    batch["@tag"],
    "directive @tag(level: Int = 2) repeatable on FIELD | OBJECT"
  );
  assert_eq!(batch["@tag(level:)"], "level: Int = 2");
}

#[test]
fn inspection_keeps_successes_and_reports_each_bad_coordinate() {
  let mut runtime = runtime(SCHEMA);
  let batch = eval(
    &mut runtime,
    r#"inspect_schema(["user", " User.name ", "User.name", "User.unknown", "Root.viewer(id)", "Status"])"#,
  );
  assert_eq!(batch.as_object().unwrap().len(), 5);
  assert_eq!(batch["User.name"], "name: String");
  assert_eq!(batch["Status"]["values"], json!(["ACTIVE", "INACTIVE"]));
  assert!(batch["user"]["error"].as_str().unwrap().contains("did you mean `User`"));
  for key in ["User.unknown", "Root.viewer(id)"] {
    assert!(batch[key]["error"].as_str().unwrap().contains(key), "{batch}");
  }
}

#[test]
fn inspection_bounds_input_before_trimming_or_deduplicating() {
  let mut runtime = runtime(SCHEMA);
  let repeated = |n| format!("inspect_schema([{}])", vec![r#""User""#; n].join(", "));
  assert_eq!(eval(&mut runtime, &repeated(16))["User"]["kind"], "object");
  for (code, expected) in [
    ("inspect_schema([])".to_owned(), "1 to 16"),
    (repeated(17), "1 to 16"),
    (r#"inspect_schema(["User", 1])"#.to_owned(), "string"),
    (r#"inspect_schema([" "])"#.to_owned(), "nonblank"),
    (
      format!(r#"inspect_schema(["{} "])"#, "é".repeat(250)),
      "500 UTF-8 bytes",
    ),
  ] {
    let error = runtime.execute(&code).result.unwrap_err();
    assert!(error.contains("inspect_schema") && error.contains(expected), "{error}");
  }
}

#[test]
fn describes_every_kind_with_compact_defaults() {
  let mut runtime = runtime(SCHEMA);
  assert_eq!(
    eval(&mut runtime, r#"describe_type("User")"#),
    json!({
      "name": "User",
      "kind": "object",
      "total": 2,
      "truncated": false,
      "fields": ["id: ID!", "name: String"],
      "interfaces": ["Node", "Named"]
    })
  );

  let node = eval(&mut runtime, r#"describe_type("Node")"#);
  assert_eq!(node["name"], "Node");
  assert_eq!(node["kind"], "interface");
  assert_eq!(node["total"], 1);
  assert_eq!(node["truncated"], false);
  assert_eq!(node["fields"], json!(["id: ID!"]));
  assert_eq!(node["interfaces"], json!([]));
  assert_eq!(sorted_names(&node["possible_types"]), vec!["Post", "User"]);

  assert_eq!(
    eval(&mut runtime, r#"describe_type("NamedNode")"#),
    json!({
      "name": "NamedNode",
      "kind": "interface",
      "total": 1,
      "truncated": false,
      "fields": ["name: String"],
      "interfaces": ["Named"],
      "possible_types": []
    })
  );

  let union = eval(&mut runtime, r#"describe_type("SearchResult")"#);
  assert_eq!(union["name"], "SearchResult");
  assert_eq!(union["kind"], "union");
  assert_eq!(union["total"], 2);
  assert_eq!(union["truncated"], false);
  assert!(union.get("fields").is_none());
  assert_eq!(sorted_names(&union["possible_types"]), vec!["Post", "User"]);

  assert_eq!(
    eval(&mut runtime, r#"describe_type("Filter")"#),
    json!({
      "name": "Filter",
      "kind": "input_object",
      "total": 3,
      "truncated": false,
      "input_fields": ["id: ID", "name: String", "legacy: String"],
      "required_fields": [],
      "is_one_of": true
    })
  );

  assert_eq!(
    eval(&mut runtime, r#"describe_type("BigInput")"#),
    json!({
      "name": "BigInput",
      "kind": "input_object",
      "total": 3,
      "truncated": false,
      "input_fields": ["a: String!", "b: String", "c: String!"],
      "required_fields": ["a: String!", "c: String!"],
      "is_one_of": false
    })
  );

  assert_eq!(
    eval(&mut runtime, r#"describe_type("Status")"#),
    json!({
      "name": "Status",
      "kind": "enum",
      "total": 2,
      "truncated": false,
      "values": ["ACTIVE", "INACTIVE"]
    })
  );

  assert_eq!(
    eval(&mut runtime, r#"describe_type("DateTime")"#),
    json!({
      "name": "DateTime",
      "kind": "scalar",
      "total": 0,
      "truncated": false
    })
  );
}

#[test]
fn include_deprecated_adds_deprecated_fields_input_fields_and_values() {
  let mut runtime = runtime(SCHEMA);
  let user = eval(&mut runtime, r#"describe_type("User", #{include_deprecated: true})"#);
  assert_eq!(user["fields"], json!(["id: ID!", "name: String", "old: String"]));
  assert_eq!(user["total"], 3);
  assert_eq!(
    eval(&mut runtime, r#"describe_type("Filter", #{include_deprecated: true})"#),
    json!({
      "name": "Filter",
      "kind": "input_object",
      "total": 4,
      "truncated": false,
      "input_fields": ["id: ID", "name: String", "old: String", "legacy: String"],
      "required_fields": [],
      "is_one_of": true
    })
  );
  assert_eq!(
    eval(&mut runtime, r#"describe_type("Status", #{include_deprecated: true})"#),
    json!({
      "name": "Status",
      "kind": "enum",
      "total": 3,
      "truncated": false,
      "values": ["ACTIVE", "INACTIVE", "OLD"]
    })
  );
}

#[test]
fn pattern_filters_members_case_insensitively_and_keeps_related_type_lists() {
  let mut runtime = runtime(SCHEMA);
  assert_eq!(
    eval(&mut runtime, r#"describe_type("User", #{pattern: "NAME"})"#),
    json!({
      "name": "User",
      "kind": "object",
      "total": 1,
      "truncated": false,
      "fields": ["name: String"],
      "interfaces": ["Node", "Named"]
    })
  );
  assert_eq!(
    eval(&mut runtime, r#"describe_type("Status", #{pattern: "in"})"#),
    json!({
      "name": "Status",
      "kind": "enum",
      "total": 1,
      "truncated": false,
      "values": ["INACTIVE"]
    })
  );
  assert_eq!(
    eval(&mut runtime, r#"describe_type("BigInput", #{pattern: "A"})"#),
    json!({
      "name": "BigInput",
      "kind": "input_object",
      "total": 1,
      "truncated": false,
      "input_fields": ["a: String!"],
      "required_fields": ["a: String!"],
      "is_one_of": false
    })
  );
}

#[test]
fn pattern_does_not_filter_unions_and_defaults_make_non_null_inputs_optional() {
  let mut runtime = runtime(SCHEMA);
  let union = eval(&mut runtime, r#"describe_type("SearchResult", #{pattern: "user"})"#);
  assert_eq!(sorted_names(&union["possible_types"]), vec!["Post", "User"]);

  let defaulted = eval(&mut runtime, r#"describe_type("Defaulted")"#);
  assert_eq!(defaulted["input_fields"], json!(["a: String!", "b: String! = \"x\""]));
  assert_eq!(defaulted["required_fields"], json!(["a: String!"]));
}

#[test]
fn rejects_invalid_options_strictly() {
  let mut runtime = runtime(SCHEMA);
  for (code, expected) in [
    (r#"describe_type("User", #{limit: 0})"#, "limit"),
    (r#"describe_type("User", #{limit: 51})"#, "limit"),
    (r#"describe_type("User", #{limit: -1})"#, "limit"),
    (r#"describe_type("User", #{limit: "5"})"#, "limit"),
    (r#"describe_type("User", #{pattern: 1})"#, "pattern must be a string"),
    (
      r#"describe_type("User", #{include_deprecated: "yes"})"#,
      "include_deprecated must be a boolean",
    ),
    (r#"describe_type("User", #{extra: true})"#, "unknown option `extra`"),
  ] {
    let error = runtime.execute(code).result.unwrap_err();
    assert!(error.contains("describe_type"), "{code}: {error}");
    assert!(error.contains(expected), "{code}: {error}");
  }
}

#[test]
fn bounds_every_member_list_with_default_and_custom_limits() {
  let fields = (0..55)
    .map(|index| format!("f{index:02}: String"))
    .collect::<Vec<_>>()
    .join(" ");
  let mut runtime = runtime(&format!(
    "type Query {{ wide: Wide }} type Wide {{ {fields} }} type Small {{ a: String b: String c: String }}"
  ));

  let default = eval(&mut runtime, r#"describe_type("Wide")"#);
  assert_eq!(default["total"], 55);
  assert_eq!(default["truncated"], true);
  let default_fields = default["fields"].as_array().unwrap();
  assert_eq!(default_fields.len(), 20);
  assert_eq!(default_fields[0], "f00: String");
  assert_eq!(default_fields[19], "f19: String");
  let batch = eval(&mut runtime, r#"inspect_schema(["Wide", "Wide.f54"])"#);
  assert_eq!(batch["Wide"], default);
  assert_eq!(batch["Wide.f54"], "f54: String");

  let limited = eval(&mut runtime, r#"describe_type("Wide", #{limit: 5})"#);
  assert_eq!(limited["total"], 55);
  assert_eq!(limited["truncated"], true);
  assert_eq!(
    limited["fields"],
    json!([
      "f00: String",
      "f01: String",
      "f02: String",
      "f03: String",
      "f04: String"
    ])
  );

  let max = eval(&mut runtime, r#"describe_type("Wide", #{limit: 50})"#);
  assert_eq!(max["total"], 55);
  assert_eq!(max["truncated"], true);
  assert_eq!(max["fields"].as_array().unwrap().len(), 50);

  let partial = eval(&mut runtime, r#"describe_type("Small", #{limit: 3})"#);
  assert_eq!(partial["total"], 3);
  assert_eq!(partial["truncated"], false);
  assert_eq!(partial["fields"].as_array().unwrap().len(), 3);
}

#[test]
fn limits_related_lists_independently_and_reports_any_truncation() {
  let mut runtime = runtime(
    r#"
      type Query { node: OneFieldNode }
      interface OneFieldNode { id: ID }
      type A implements OneFieldNode { id: ID }
      type B implements OneFieldNode { id: ID }
      type C implements OneFieldNode { id: ID }
      union Choice = A | B | C
      input BigInput { a: String! b: String c: String! }
      input RequiredLater { note: String a: String! c: String! }
    "#,
  );
  let node = eval(&mut runtime, r#"describe_type("OneFieldNode", #{limit: 1})"#);
  assert_eq!(node["fields"], json!(["id: ID"]));
  assert_eq!(node["total"], 1);
  assert_eq!(node["possible_types"].as_array().unwrap().len(), 1);
  assert_eq!(node["truncated"], true);

  let choice = eval(&mut runtime, r#"describe_type("Choice", #{limit: 2})"#);
  assert_eq!(choice["total"], 3);
  assert_eq!(choice["truncated"], true);
  assert_eq!(choice["possible_types"].as_array().unwrap().len(), 2);

  let input = eval(&mut runtime, r#"describe_type("BigInput", #{limit: 1})"#);
  assert_eq!(input["total"], 3);
  assert_eq!(input["truncated"], true);
  assert_eq!(input["input_fields"], json!(["a: String!"]));
  assert_eq!(input["required_fields"], json!(["a: String!"]));

  let required = eval(&mut runtime, r#"describe_type("RequiredLater", #{limit: 1})"#);
  assert_eq!(required["total"], 3);
  assert_eq!(required["truncated"], true);
  assert_eq!(required["input_fields"], json!(["note: String"]));
  assert_eq!(required["required_fields"], json!(["a: String!"]));
}

#[test]
fn describes_custom_root_types_and_rejects_unknown_names() {
  let mut runtime = runtime(
    r#"
      schema { query: CustomQuery mutation: CustomMutation }
      type CustomQuery { ping: String }
      type CustomMutation { reset: Boolean! }
    "#,
  );
  assert_eq!(
    eval(&mut runtime, r#"describe_type("CustomQuery")"#),
    json!({
      "name": "CustomQuery",
      "kind": "object",
      "total": 1,
      "truncated": false,
      "fields": ["ping: String"],
      "interfaces": []
    })
  );
  assert_eq!(
    eval(&mut runtime, r#"describe_type("CustomMutation")"#),
    json!({
      "name": "CustomMutation",
      "kind": "object",
      "total": 1,
      "truncated": false,
      "fields": ["reset: Boolean!"],
      "interfaces": []
    })
  );
  let error = runtime.execute(r#"describe_type("Query")"#).result.unwrap_err();
  assert!(error.contains("describe_type"), "{error}");
  assert!(error.contains("schema has no type named `Query`"), "{error}");
}
