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

use super::{SharedIndex, definition::search_schema, index::SearchIndex, ranked_fields};
use crate::codemode::ScriptRuntime;
use crate::to_schema_with_mock_directive;
use rhai::{Dynamic, Map};
use serde_json::json;
use std::{cell::OnceCell, rc::Rc};

fn runtime(sdl: &str) -> ScriptRuntime {
  ScriptRuntime::new(to_schema_with_mock_directive(sdl).unwrap())
}

#[test]
fn owner_scope_matches_rhai_on_option_interfaces_and_unscoped_search() {
  let mut runtime = runtime(
    r#"interface Node { id: ID! label: String }
    type Project implements Node { id: ID! label: String "license title" licenseInfo: License }
    type User implements Node { id: ID! label: String } type License { title: String }
    type Query { project: Project node: Node }"#,
  );
  let result = runtime
    .execute(
      r#"
      let scoped = search_schema("license title", #{on: "Project"}).map(|h| [h.coordinate, h.kind]);
      let unscoped = search_schema("license title", #{kinds: ["field"]}).map(|h| h.coordinate);
      [scoped, search_schema("label", #{on: "Node"}).map(|h| h.coordinate),
       search_schema("label", #{on: "Project"}).map(|h| h.coordinate),
       search_schema("id", #{on: "Project", kinds: ["field"]}).map(|h| h.coordinate),
       unscoped.filter(|c| c == "License.title").len()]
      "#,
    )
    .result
    .unwrap();
  assert_eq!(result[0], json!([["Project.licenseInfo", "field"]]));
  assert_eq!(result[1], json!(["Node.label"]));
  assert_eq!(result[2], json!(["Project.label"]));
  assert_eq!(result[3], json!(["Project.id"]));
  assert_eq!(result[4], json!(1));
  assert!(crate::codemode::reference().contains("lexically (no return-type graph)"));
}

#[test]
fn owner_scope_filters_over_fifty_distractors_before_limit() {
  let mut sdl = String::from(r#"type Query { project: Project } type Project { "billing" billingRecord: String }"#);
  for n in 0..60 {
    sdl.push_str(&format!(
      r#" type Other{n} {{ "billing code billing code" billingCode: String }}"#
    ));
  }
  let mut runtime = runtime(&sdl);
  let result = runtime
    .execute(
      r#"
      let scoped = search_schema("billing code", #{on: "Project", limit: 1}).map(|h| h.coordinate);
      let unscoped = search_schema("billing code", #{kinds: ["field"], limit: 50}).map(|h| h.coordinate);
      [scoped, unscoped.len(), unscoped.filter(|c| c == "Project.billingRecord").len()]
      "#,
    )
    .result
    .unwrap();
  assert_eq!(result, json!([["Project.billingRecord"], 50, 0]));
}

#[test]
fn owner_scope_rejects_invalid_types_owners_and_kinds() {
  let mut runtime = runtime(
    r#"scalar Timestamp enum Status { ACTIVE }
    input Filter { id: ID } interface Node { id: ID! }
    type P implements Node { id: ID! } union Result = P
    type Query { p: P }"#,
  );
  let mut err = |code: &str| runtime.execute(code).result.unwrap_err();
  for owner in ["Status", "Timestamp", "Filter", "Result"] {
    let code = format!(r#"search_schema("q", #{{on:"{owner}"}})"#);
    assert!(err(&code).contains("must name an object or interface"), "{owner}");
  }
  assert!(err(r#"search_schema("q", #{on: 5})"#).contains("must be a type name string"));
  assert!(err(r#"search_schema("q", #{on: "Missing"})"#).contains("no type named `Missing`"));
  assert!(err(r#"search_schema("q", #{on: "p"})"#).contains("did you mean `P`"));
  assert!(err(r#"search_schema("q", #{on:"P",kinds:["object"]})"#).contains("output fields only"));
  assert!(err(r#"search_schema("q", #{on:"P",kinds:["field","argument"]})"#).contains("output fields only"));
  assert!(err(r#"search_schema("q", #{on:"P",kinds:["feild"]})"#).contains("unknown kind `feild`"));
}

#[test]
fn invalid_owner_requests_do_not_build_the_lazy_index() {
  let schema =
    Rc::new(to_schema_with_mock_directive("enum Status { ACTIVE } type Query { p: P } type P { id: ID }").unwrap());
  for options in [
    Map::from_iter([("kinds".into(), Dynamic::from_iter(["feild"]))]),
    Map::from_iter([("on".into(), Dynamic::from_int(1))]),
    Map::from_iter([("on".into(), Dynamic::from("Missing"))]),
    Map::from_iter([("on".into(), Dynamic::from("Status"))]),
    Map::from_iter([
      ("on".into(), Dynamic::from("P")),
      ("kinds".into(), Dynamic::from_iter(["object"])),
    ]),
  ] {
    let index: OnceCell<tantivy::Result<SearchIndex>> = OnceCell::new();
    assert!(search_schema(&schema, &index, Dynamic::from("id"), options).is_err());
    assert!(index.get().is_none());
  }
}

#[test]
fn ranked_fields_interleave_intents_and_keep_first_occurrence() {
  let schema = Rc::new(
    to_schema_with_mock_directive(
      "type Query { project: Project } type Project { owner: String ownerName: String license: String }",
    )
    .unwrap(),
  );
  let index = SharedIndex::default();
  let intents = ["owner", "license", "owner"].map(String::from);
  let impls = super::super::ImplementerIndex::new();
  let owners = super::super::shortest_path::predecessors(&schema, &impls, "Query", None);
  let fields = ranked_fields(&schema, &index, intents.into(), &owners).unwrap();
  assert_eq!(fields, ["Project.owner", "Project.license", "Project.ownerName"]);
  assert!(index.get().is_some_and(Result::is_ok));
}
