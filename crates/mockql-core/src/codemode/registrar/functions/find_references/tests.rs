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

const DIRECT_REFERENCES: &str = r#"
directive @test(value: ID!) on FIELD
type Query { ids(values: [ID!], filter: Filter): [ID!]! }
input Filter { id: ID }
type Unused { ok: Boolean }
"#;

#[test]
fn returns_compact_json_and_native_definitions() {
  let mut runtime = runtime(DIRECT_REFERENCES);
  let compact = runtime.execute(r#"find_references("ID")"#).result.unwrap();
  assert_eq!(compact["total"], json!(4));
  assert_eq!(compact["truncated"], json!(false));
  assert_eq!(
    compact["items"],
    json!([
      {"coordinate": "@test(value:)", "kind": "directive_argument", "signature": "value: ID!"},
      {"coordinate": "Filter.id", "kind": "input_field", "signature": "id: ID"},
      {"coordinate": "Query.ids", "kind": "field", "signature": "ids(values: [ID!], filter: Filter): [ID!]!"},
      {"coordinate": "Query.ids(values:)", "kind": "argument", "signature": "values: [ID!]"}
    ])
  );
  assert_eq!(
    runtime.execute(r#"find_references("Unused")"#).result.unwrap(),
    json!({"total": 0, "truncated": false, "items": []})
  );
  let native = runtime
    .execute(
      r#"
      let references = find_references("ID").items;
      [type_of(references[0].definition), type_of(references[2].definition), references[2].definition.name, references[1].definition.name]
      "#,
    )
    .result
    .unwrap();
  assert_eq!(native, json!(["InputValueDefinition", "FieldDefinition", "ids", "id"]));
}

#[test]
fn defaults_to_twenty_and_filters_before_limiting() {
  let fields = (0..25)
    .map(|i| format!("f{i:02}: String"))
    .collect::<Vec<_>>()
    .join(" ");
  let mut runtime = runtime(&format!("type Query {{ {fields} }}"));
  let result = runtime
    .execute(
      r#"
      let all = find_references("String", #{pattern: "query.f"});
      let five = find_references("String", #{pattern: "QUERY.f", limit: 5});
      let max = find_references("String", #{pattern: "query.f", limit: 50});
      let last = find_references("String", #{pattern: "F24", limit: 1});
      [[all.total, all.truncated, all.items.len(), all.items[0].coordinate, all.items[19].coordinate],
       [five.truncated, five.items.len(), five.items[4].coordinate],
       [max.total, max.truncated, max.items.len()],
       [last.total, last.truncated, last.items[0].coordinate]]
      "#,
    )
    .result
    .unwrap();
  assert_eq!(result[0], json!([25, true, 20, "Query.f00", "Query.f19"]));
  assert_eq!(result[1], json!([true, 5, "Query.f04"]));
  assert_eq!(result[2], json!([25, false, 25]));
  assert_eq!(result[3], json!([1, false, "Query.f24"]));
}

#[test]
fn includes_directives_and_recursive_inputs() {
  let mut runtime = runtime(
    r#"
    directive @pick(filter: Filter, id: ID) on FIELD
    input Filter { id: ID next: [Filter!] children: [Nested!] }
    input Nested { filter: Filter }
    type Query { search(filter: Filter): String }
    "#,
  );
  let result = runtime
    .execute(
      r#"
      [find_references("Filter").items.map(|reference| reference.coordinate),
       find_references("Nested").items.map(|reference| reference.coordinate)]
      "#,
    )
    .result
    .unwrap();
  assert_eq!(
    result[0],
    json!([
      "@pick(filter:)",
      "Filter.next",
      "Nested.filter",
      "Query.search(filter:)"
    ])
  );
  assert_eq!(result[1], json!(["Filter.children"]));
}

#[test]
fn rejects_unknown_types_options_and_invalid_values() {
  let mut runtime = runtime(
    "enum Mode { FULL } input Filter { mode: Mode }
     directive @pick(mode: Mode) on FIELD type Query { search(mode: Mode): Mode }",
  );
  let error = runtime.execute(r#"find_references("Typo")"#).result.unwrap_err();
  assert!(error.contains("no type named `Typo`"), "{error}");
  for (options, expected) in [
    ("#{kinds: []}", "nonempty array"),
    (r#"#{kinds: "field"}"#, "kinds must be an array"),
    ("#{kinds: [1]}", "every kind must be a string"),
    (r#"#{kinds: ["type"]}"#, "unknown kind `type`"),
    (r#"#{kinds: ["union"]}"#, "unknown kind `union`"),
    ("#{pattern: 1}", "pattern must be a string"),
    ("#{limit: 0}", "limit must be an integer from 1 to 50"),
    ("#{limit: 51}", "limit must be an integer from 1 to 50"),
    ("#{unknown: 1}", "unknown option `unknown`"),
  ] {
    let code = format!(r#"find_references("Mode", {options})"#);
    let error = runtime.execute(&code).result.unwrap_err();
    assert!(error.contains(expected), "{code}\n{error}");
  }
}

#[test]
fn old_get_references_keeps_shape_order_and_custom_names_work() {
  let mut runtime = runtime(
    r#"
    schema { query: Catalog }
    scalar UUID
    directive @tag(id: UUID) on FIELD
    input ItemFilter { id: UUID next: [ItemFilter!] }
    type Catalog { z: UUID a(id: UUID, filter: ItemFilter): UUID }
    type Unused { ok: Boolean }
    "#,
  );
  let result = runtime
    .execute(
      r#"
      let old = get_references("UUID");
      old.fields.clear();
      [get_references("UUID"), get_references("Unused").fields,
       find_references("UUID").items.map(|reference| reference.coordinate),
       find_references("UUID", #{kinds: ["argument", "directive_argument"]}).items.map(|reference| reference.coordinate),
       find_references("UUID", #{kinds: ["field", "input_field"], pattern: "CATALOG."}).items.map(|reference| reference.coordinate)]
      "#,
    )
    .result
    .unwrap();
  assert_eq!(
    result,
    json!([
      {
        "fields": ["Catalog.z", "Catalog.a"],
        "arguments": ["Catalog.a(id:)"],
        "input_fields": ["ItemFilter.id"],
        "directive_arguments": ["@tag(id:)"]
      },
      [],
      ["@tag(id:)", "Catalog.a", "Catalog.a(id:)", "Catalog.z", "ItemFilter.id"],
      ["@tag(id:)", "Catalog.a(id:)"],
      ["Catalog.a", "Catalog.z"]
    ])
  );
}

#[test]
fn reference_items_are_distinct_from_search_results_and_keep_native_definitions() {
  let mut runtime = runtime(DIRECT_REFERENCES);
  let result = runtime
    .execute(
      r#"
      let reference = find_references("ID").items[0];
      let search_entry = search_schema("Query.ids", #{kinds: ["field"], limit: 1})[0];
      [type_of(reference), type_of(search_entry), reference.coordinate, reference.kind, reference.name,
       reference.signature, reference.description, type_of(reference.definition), reference.definition.name]
      "#,
    )
    .result
    .unwrap();
  assert_eq!(
    result,
    json!([
      "Reference",
      "SearchResult",
      "@test(value:)",
      "directive_argument",
      "value",
      "value: ID!",
      null,
      "InputValueDefinition",
      "value"
    ])
  );
}

#[test]
fn compacts_reference_projections_nested_and_in_arrays() {
  let mut runtime = runtime(DIRECT_REFERENCES);
  let result = runtime
    .execute(
      r#"
      let reference = find_references("ID").items[0];
      let search_entry = search_schema("Query.ids", #{kinds: ["field"], limit: 1})[0];
      [#{reference: reference, nested: [#{search: search_entry}]}, [reference, search_entry]]
      "#,
    )
    .result
    .unwrap();
  let reference = json!({
    "coordinate": "@test(value:)",
    "kind": "directive_argument",
    "signature": "value: ID!"
  });
  let search_result = json!({
    "coordinate": "Query.ids",
    "kind": "field",
    "signature": "ids(values: [ID!], filter: Filter): [ID!]!"
  });
  assert_eq!(
    result,
    json!([
      {"reference": reference.clone(), "nested": [{"search": search_result.clone()}]},
      [reference, search_result]
    ])
  );
}

#[test]
fn generated_reference_lists_both_find_signatures_and_reference_type() {
  let reference = crate::codemode::reference();
  assert!(reference.contains("find_references(name: String) -> Map"));
  assert!(reference.contains("find_references(name: String, options: Map) -> Map"));
  let reference_properties = reference
    .lines()
    .find(|line| line.trim_start().starts_with("Reference {"))
    .expect("Reference properties in generated reference");
  assert!(reference_properties.contains("kind: field|argument|input_field|directive_argument,"));
  assert!(reference_properties.contains("definition: FieldDefinition|InputValueDefinition,"));
  assert!(!reference_properties.contains("ExtendedType"));
  assert!(reference.contains("SearchResult {"));
}
