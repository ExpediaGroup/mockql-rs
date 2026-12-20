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

use super::super::ImplementerIndex;
use super::super::search_schema::SharedIndex;
use super::definition::slice_schema;
use crate::codemode::ScriptRuntime;
use crate::to_schema_with_mock_directive;
use apollo_compiler::validation::Valid;
use apollo_compiler::{ExecutableDocument, Schema};
use rhai::{Dynamic, Map};
use std::rc::Rc;

const TRAVEL: &str = r#"
  type Query { viewer: User hotel(id: ID!): Hotel }
  type User { name: String bookings(first: Int): [Booking!]! }
  type Booking { confirmationCode: String! status: BookingStatus }
  enum BookingStatus { CONFIRMED CANCELLED }
  type Hotel { name: String rating: Int }
  type Telemetry { sampledAt: String }
"#;

fn runtime(sdl: &str) -> ScriptRuntime {
  ScriptRuntime::new(to_schema_with_mock_directive(sdl).unwrap())
}

fn slice(runtime: &mut ScriptRuntime, code: &str) -> String {
  let value = runtime.execute(code).result.unwrap();
  value
    .as_str()
    .unwrap_or_else(|| panic!("expected SDL, got {value}"))
    .to_owned()
}

// Excerpts may hold bare stubs, so check operations without validating the excerpt itself.
fn accepts(excerpt: &str, operation: &str) -> bool {
  let schema = Valid::assume_valid(Schema::parse(excerpt, "slice.graphql").unwrap());
  ExecutableDocument::parse_and_validate(&schema, operation, "operation.graphql").is_ok()
}

#[test]
fn returns_a_bounded_excerpt_that_reaches_ranked_fields_from_the_root() {
  let mut runtime = runtime(TRAVEL);
  let sdl = slice(&mut runtime, r#"slice_schema("booking confirmation code")"#);
  for name in ["viewer", "bookings", "confirmationCode"] {
    assert!(sdl.contains(name), "{name} missing from\n{sdl}");
  }
  assert!(!sdl.contains("Telemetry"), "{sdl}");
  assert!(sdl.len() <= 10_000);
  assert!(accepts(&sdl, "{ viewer { bookings { confirmationCode } } }"), "{sdl}");
  for code in [
    r#"slice_schema(["booking confirmation code"])"#,
    r#"slice_schema(" booking confirmation code ", #{max_bytes: 10000, operation: "query"})"#,
  ] {
    assert_eq!(slice(&mut runtime, code), sdl, "{code}");
  }
  for max in [40, 120, 400] {
    let code = format!(r#"slice_schema("booking confirmation code", #{{max_bytes: {max}}})"#);
    assert!(slice(&mut runtime, &code).len() <= max, "{max}");
  }
  let reference = crate::codemode::reference();
  assert!(reference.contains("slice_schema(intent: String|[String]) -> String"));
  assert!(reference.contains("round robin"));
}

#[test]
fn slices_custom_query_and_mutation_roots_and_rejects_missing_roots() {
  let mut runtime = runtime(
    r#"schema { query: Root mutation: Commands }
    type Root { hotel(id: ID!): Hotel }
    type Commands { cancelBooking(code: String!): Hotel }
    type Hotel { name: String rating: Int }"#,
  );
  let query = slice(&mut runtime, r#"slice_schema("hotel name")"#);
  assert!(accepts(&query, r#"{ hotel(id: "1") { name } }"#), "{query}");
  assert!(!query.contains("cancelBooking"), "{query}");
  let mutation = slice(
    &mut runtime,
    r#"slice_schema("cancel booking", #{operation: "mutation"})"#,
  );
  assert!(
    accepts(&mutation, r#"mutation { cancelBooking(code: "x") { __typename } }"#),
    "{mutation}"
  );
  let error = runtime
    .execute(r#"slice_schema("hotel", #{operation: "subscription"})"#)
    .result
    .unwrap_err();
  assert!(error.contains("schema has no subscription root type"), "{error}");
}

#[test]
fn rejects_bad_intents_and_options() {
  let mut runtime = runtime(TRAVEL);
  let long = "a".repeat(501);
  let shape = "intent must be a string or an array of 1 to 4 strings";
  let blank = "each intent must be nonblank and at most 500 UTF-8 bytes";
  let bytes = "max_bytes must be an integer from 1 to 16000";
  let operation = r#"operation must be "query", "mutation" or "subscription""#;
  for (code, message) in [
    ("slice_schema(5)".to_owned(), shape),
    ("slice_schema([])".to_owned(), shape),
    (r#"slice_schema(["a", "b", "c", "d", "e"])"#.to_owned(), shape),
    ("slice_schema([5])".to_owned(), "every intent must be a string"),
    (r#"slice_schema("   ")"#.to_owned(), blank),
    (r#"slice_schema(["hotel", ""])"#.to_owned(), blank),
    (format!(r#"slice_schema("{long}")"#), blank),
    (format!(r#"slice_schema(" {}")"#, "é".repeat(250)), blank),
    (r#"slice_schema("hotel", #{max_bytes: 0})"#.to_owned(), bytes),
    (r#"slice_schema("hotel", #{max_bytes: 16001})"#.to_owned(), bytes),
    (r#"slice_schema("hotel", #{max_bytes: "100"})"#.to_owned(), bytes),
    (r#"slice_schema("hotel", #{operation: "Query"})"#.to_owned(), operation),
    (r#"slice_schema("hotel", #{operation: 1})"#.to_owned(), operation),
    (
      r#"slice_schema("hotel", #{limit: 5})"#.to_owned(),
      "unknown option `limit`",
    ),
  ] {
    let error = runtime.execute(&code).result.unwrap_err();
    assert!(error.contains(message), "{code}: {error}");
  }
  let code = format!(r#"slice_schema(["{}", "hotel", "hotel", "hotel"])"#, "é".repeat(250));
  assert!(runtime.execute(&code).result.is_ok());
}

#[test]
fn invalid_requests_do_not_build_the_lazy_index() {
  let schema = Rc::new(to_schema_with_mock_directive(TRAVEL).unwrap());
  let option = |key: &str, value: Dynamic| Map::from_iter([(key.into(), value)]);
  for (intent, options) in [
    (Dynamic::from_int(1), Map::new()),
    (Dynamic::from(" "), Map::new()),
    (Dynamic::from("hotel"), option("max_bytes", Dynamic::from_int(0))),
    (Dynamic::from("hotel"), option("operation", Dynamic::from("mutation"))),
    (Dynamic::from("hotel"), option("on", Dynamic::from("Hotel"))),
  ] {
    let index = SharedIndex::default();
    assert!(slice_schema(&schema, &index, &ImplementerIndex::new(), intent, options).is_err());
    assert!(index.get().is_none());
  }
}

#[test]
fn returns_empty_sdl_when_nothing_matches_or_fits() {
  let mut runtime = runtime(TRAVEL);
  assert_eq!(slice(&mut runtime, r#"slice_schema("zzzz qqqq")"#), "");
  assert_eq!(slice(&mut runtime, r#"slice_schema(["zzzz", "qqqq"])"#), "");
  let code = r#"slice_schema("booking confirmation code", #{max_bytes: 1})"#;
  assert_eq!(slice(&mut runtime, code), "");
}

#[test]
fn reaches_interface_only_hits_without_switching_runtime_objects() {
  for target in ["Hotel", "Result", "Place"] {
    let mut mode = runtime(&format!(
      r#"type Query {{ stay: {target} }}
      union Result = Hotel | Cabin
      type Cabin {{ bunks: Int }}
      interface Place {{ name: String }}
      interface Availability {{ "raresecret" vacancy: Int }}
      type Hotel implements Place & Availability {{ name: String vacancy: Int }}
      type Unrelated implements Availability {{ vacancy: Int freight: Int }}"#
    ));
    let sdl = slice(&mut mode, r#"slice_schema("raresecret")"#);
    assert!(accepts(&sdl, "{ stay { ... on Availability { vacancy } } }"), "{sdl}");
    assert!(
      sdl.contains("interface Availability") && !sdl.contains("Unrelated"),
      "{sdl}"
    );
    assert_eq!(slice(&mut mode, r#"slice_schema("freight")"#), "");
  }
}

#[test]
fn shorter_interface_witness_does_not_rewire_other_implementers() {
  let mut mode = runtime(&format!(
    r#"type Query {{ hotel: Hotel wrapper(arg: String = "{}"): Wrapper }}
    type Wrapper {{ nested: Availability }}
    interface Availability {{ "raresecret" vacancy: Int }}
    type Hotel implements Availability {{ vacancy: Int }}
    type Cabin implements Availability {{ vacancy: Int berths: Int }}"#,
    "x".repeat(180)
  ));
  let short = slice(&mut mode, r#"slice_schema("raresecret", #{max_bytes:160})"#);
  assert!(
    accepts(&short, "{ hotel { ... on Availability { vacancy } } }"),
    "{short}"
  );
  let both = slice(&mut mode, r#"slice_schema(["raresecret", "berths"])"#);
  assert!(
    accepts(&both, "{ wrapper { nested { ... on Cabin { berths } } } }"),
    "{both}"
  );
}

#[test]
fn direct_root_field_beats_equally_short_abstract_routes_in_either_order() {
  for roots in [
    "search: Result hotel: Hotel node: Node",
    "hotel: Hotel node: Node search: Result",
  ] {
    let mut mode = runtime(&format!(
      "type Query {{ {roots} }} union Result = Hotel | Flight type Flight {{ price: Int }}
       interface Node {{ id: ID! }} type Hotel implements Node {{ id: ID! vacancy: Int }}"
    ));
    let sdl = slice(&mut mode, r#"slice_schema("vacancy", #{max_bytes:80})"#);
    assert!(accepts(&sdl, "{ hotel { vacancy } }"), "{sdl}");
  }
}

#[test]
fn backfills_common_fields_when_other_roots_dominate_the_global_ranking() {
  let mut sdl = String::from("type Query { all: [A0] } type Mutation { save: Saved } type Saved { id: ID }");
  for n in 0..60 {
    sdl.push_str(&format!(" type A{n} {{ id: ID next: A{} }}", (n + 1) % 60));
  }
  let mut mode = runtime(&sdl);
  let sdl = slice(&mut mode, r#"slice_schema("id", #{operation:"mutation"})"#);
  assert!(accepts(&sdl, "mutation { save { id } }"), "{sdl}");
}

#[test]
fn multiple_intents_share_a_small_budget_round_robin() {
  let mut sdl = String::from("type Query { hotel: Hotel flight: Flight } type Hotel {");
  for n in 0..30 {
    sdl.push_str(&format!(r#" "hotel amenity" amenity{n}: String"#));
  }
  sdl.push_str(" } type Flight {");
  for n in 0..30 {
    sdl.push_str(&format!(r#" "flight departure" departure{n}: String"#));
  }
  sdl.push_str(" }");
  let mut runtime = runtime(&sdl);
  let single = slice(&mut runtime, r#"slice_schema("hotel amenity", #{max_bytes: 300})"#);
  assert!(single.contains("amenity") && !single.contains("departure"), "{single}");
  for code in [
    r#"slice_schema(["hotel amenity", "flight departure"], #{max_bytes: 300})"#,
    r#"slice_schema(["flight departure", "hotel amenity"], #{max_bytes: 300})"#,
  ] {
    let paired = slice(&mut runtime, code);
    assert!(paired.len() <= 300, "{paired}");
    assert!(
      paired.contains("amenity") && paired.contains("departure"),
      "{code}\n{paired}"
    );
  }
}
