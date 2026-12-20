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
  schema { query: Catalog }

  interface Node { id: ID! name: String }

  type User implements Node {
    id: ID!
    name: String
    emailAddress: String
    createdAt: String
    updatedAt: String
  }

  type Catalog {
    currentUser: User
    userById(id: ID!): User
    node: Node
  }

  input UserInput { id: ID! }
  enum Role { ADMIN }
  union SearchResult = User
  scalar DateTime
"#;

fn run(code: &str) -> Result<Value, String> {
  ScriptRuntime::new(to_schema_with_mock_directive(SCHEMA).unwrap())
    .execute(code)
    .result
}

#[test]
fn matches_single_and_multiple_patterns_from_type_and_name_receivers() {
  let result = run(
    r#"
    [
      get_fields_by_pattern("User", "NAME").map(|f| f.name),
      get_fields_by_pattern(get_type("User"), "At").map(|f| f.name),
      get_fields_by_pattern("User", ["email", "id"]).map(|f| f.name),
      get_fields_by_pattern(get_type("User"), ["CREATED", "updated"]).map(|f| f.name),
      get_fields_by_pattern("Node", ["name", "id"]).map(|f| f.name),
      get_fields_by_pattern(get_type("Node"), "ID").map(|f| f.name)
    ]
    "#,
  )
  .unwrap();
  assert_eq!(
    result,
    json!([
      ["name"],
      ["createdAt", "updatedAt"],
      ["id", "emailAddress"],
      ["createdAt", "updatedAt"],
      ["id", "name"],
      ["id"]
    ])
  );
}

#[test]
fn empty_patterns_match_all_and_overlapping_patterns_do_not_duplicate_fields() {
  let result = run(
    r#"
    let all = get_fields_by_pattern("User", "").map(|f| f.name);
    [
      all,
      get_fields_by_pattern("User", [""]).map(|f| f.name) == all,
      get_fields_by_pattern("User", ["", "id"]).map(|f| f.name) == all,
      get_fields_by_pattern("User", ["id", "id", "ID"]).map(|f| f.name),
      get_fields_by_pattern("User", ["email", "mail", "EMAILADDRESS"]).map(|f| f.name)
    ]
    "#,
  )
  .unwrap();
  assert_eq!(
    result,
    json!([
      ["id", "name", "emailAddress", "createdAt", "updatedAt"],
      true,
      true,
      ["id"],
      ["emailAddress"]
    ])
  );
}

#[test]
fn non_object_and_interface_types_return_empty_arrays() {
  let result = run(
    r#"
    [
      get_fields_by_pattern("ID", ""),
      get_fields_by_pattern("Role", "ADMIN"),
      get_fields_by_pattern("UserInput", "id"),
      get_fields_by_pattern("SearchResult", ""),
      get_fields_by_pattern("DateTime", "time"),
      get_fields_by_pattern(get_type("Role"), [""])
    ]
    "#,
  )
  .unwrap();
  assert_eq!(result, json!([[], [], [], [], [], []]));
}

#[test]
fn returned_fields_are_native_field_definitions_for_composition() {
  let result = run(
    r#"
    let field = get_fields_by_pattern("Catalog", "userById")[0];
    [
      type_of(field),
      field.signature,
      field.arguments.map(|a| a.name),
      get_fields_by_pattern(field.type.named_type, "name").map(|f| f.signature),
      get_input_types(field).map(|t| t.name)
    ]
    "#,
  )
  .unwrap();
  assert_eq!(
    result,
    json!([
      "FieldDefinition",
      "userById(id: ID!): User",
      ["id"],
      ["name: String"],
      ["ID"]
    ])
  );
}

#[test]
fn unknown_names_report_the_caller_and_suggestion() {
  for (code, expected) in [
    (
      r#"get_fields_by_pattern("user", "id")"#,
      "get_fields_by_pattern: schema has no type named `user`; did you mean `User`?",
    ),
    (
      r#"get_fields_by_pattern("Missing", ["id"])"#,
      "get_fields_by_pattern: schema has no type named `Missing`; use get_types_by_pattern to find names",
    ),
  ] {
    let error = run(code).unwrap_err();
    assert!(error.contains(expected), "{code}: {error}");
  }
}

#[test]
fn validates_pattern_arrays_with_caller_errors() {
  for (code, expected) in [
    (
      r#"get_fields_by_pattern("User", [])"#,
      "patterns must contain 1 to 50 strings",
    ),
    (
      r#"get_fields_by_pattern(get_type("User"), [])"#,
      "patterns must contain 1 to 50 strings",
    ),
    (
      r#"get_fields_by_pattern("User", ["id", 42])"#,
      "every pattern must be a string",
    ),
    (
      r#"get_fields_by_pattern(get_type("User"), [["id"]])"#,
      "every pattern must be a string",
    ),
  ] {
    let error = run(code).unwrap_err();
    assert!(
      error.contains("get_fields_by_pattern") && error.contains(expected),
      "{code}: {error}"
    );
  }

  let at_limit = (0..50).map(|_| "\"id\"").collect::<Vec<_>>().join(", ");
  for code in [
    format!(r#"get_fields_by_pattern("User", [{at_limit}]).map(|f| f.name)"#),
    format!(r#"get_fields_by_pattern(get_type("User"), [{at_limit}]).map(|f| f.name)"#),
  ] {
    assert_eq!(run(&code).unwrap(), json!(["id"]));
  }

  let over_limit = (0..51).map(|_| "\"id\"").collect::<Vec<_>>().join(", ");
  for code in [
    format!(r#"get_fields_by_pattern("User", [{over_limit}])"#),
    format!(r#"get_fields_by_pattern(get_type("User"), [{over_limit}])"#),
  ] {
    let error = run(&code).unwrap_err();
    assert!(
      error.contains("get_fields_by_pattern") && error.contains("1 to 50"),
      "{error}"
    );
  }
}

#[test]
fn large_query_roots_return_every_matching_field_without_capping() {
  let fields = (0..267).map(|i| format!("f{i:03}: Int")).collect::<Vec<_>>().join(" ");
  let schema = to_schema_with_mock_directive(&format!("type Query {{ {fields} }}")).unwrap();
  let result = ScriptRuntime::new(schema)
    .execute(
      r#"
      let matched = get_fields_by_pattern("Query", "");
      let expected = get_fields("Query");
      [
        matched.len(),
        matched.map(|f| f.name) == expected.map(|f| f.name),
        matched[266].name,
        get_fields_by_pattern(get_type("Query"), "").len(),
        get_fields_by_pattern("Query", ["f000", "f266"]).map(|f| f.name)
      ]
      "#,
    )
    .result
    .unwrap();
  assert_eq!(result, json!([267, true, "f266", 267, ["f000", "f266"]]));
}
