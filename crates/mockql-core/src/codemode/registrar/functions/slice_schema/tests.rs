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
  assert!(sdl.len() <= super::MAX_BYTES);
  assert!(accepts(&sdl, "{ viewer { bookings { confirmationCode } } }"), "{sdl}");
  for code in [
    r#"slice_schema(["booking confirmation code"])"#,
    r#"slice_schema(" booking confirmation code ", #{operation: "query"})"#,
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
fn short_searches_get_room_for_alternatives_unless_the_caller_sets_a_budget() {
  use super::request::SliceRequest;

  let phrase = "flights  with\tseats available from this afternoon";
  let parse = |query, options| SliceRequest::parse(query, options).unwrap();
  let short = parse(Dynamic::from(phrase), Map::new());
  assert_eq!(short.max_bytes, 38 * 1024);
  let long = parse(Dynamic::from(format!("{phrase} tomorrow")), Map::new());
  assert_eq!(long.max_bytes, 22 * 1024);
  assert_eq!(parse(Dynamic::from("flights"), Map::new()).max_bytes, 32 * 1024);
  assert_eq!(
    parse(Dynamic::from("Trip.flights"), Map::new()).max_bytes,
    long.max_bytes
  );
  let mutation = Map::from_iter([("operation".into(), Dynamic::from("mutation"))]);
  assert_eq!(parse(Dynamic::from("flights"), mutation).max_bytes, long.max_bytes);
  assert_eq!(
    parse(Dynamic::from("flights today"), Map::new()).max_bytes,
    short.max_bytes
  );
  let many = parse(Dynamic::from_array(vec!["flights".into(), "hotels".into()]), Map::new());
  assert_eq!(many.max_bytes, long.max_bytes);
  let opts = Map::from_iter([("max_bytes".into(), Dynamic::from_int(256))]);
  assert_eq!(parse(Dynamic::from(phrase), opts).max_bytes, 256);
}

#[test]
fn escaped_defaults_do_not_overflow_a_standalone_execute_response() {
  let mut mode = runtime(&format!(
    r#"type Query {{ node(value:String = "{}"):Int }}"#,
    r"\".repeat(22_000)
  ));
  let sdl = slice(&mut mode, r#"slice_schema("Query.node")"#);
  assert!(accepts(&sdl, "{node}"), "{sdl}");
  let payload = serde_json::json!({"logs": [], "result": sdl});
  assert!(payload.to_string().len() <= crate::codemode::MAX_RESPONSE_BYTES);
}

#[test]
fn rejects_bad_intents_and_options() {
  let mut runtime = runtime(TRAVEL);
  let long = "a".repeat(501);
  let shape = "intent must be a string or an array of 1 to 4 strings";
  let blank = "each intent must be nonblank and at most 500 UTF-8 bytes";
  let bytes = "max_bytes must be an integer from 1 to 38912";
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
    (r#"slice_schema("hotel", #{max_bytes: 38913})"#.to_owned(), bytes),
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
    assert!(slice_schema(&schema, &index, intent, options).is_err());
    assert!(index.paths.get().is_none());
    assert!(index.text.get().is_none());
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

#[test]
fn exposes_the_connection_path_and_matching_nested_filters_without_sending_a_request() {
  for (page, selection) in [
    ("nodes: [Product!]!", "nodes { name }"),
    ("edges: [Edge!]!", "edges { node { name } }"),
  ] {
    let mut mode = runtime(&format!(
      r#"schema {{ query: Catalog }}
      type Catalog {{ products(filter: Filter, first: Int): Products! }}
      type Products {{ {page} pageInfo: PageInfo! totalCount: Int! }}
      type PageInfo {{ endCursor: String }}
      type Edge {{ node: Product! }}
      type Product {{ id: ID! name: String! }}
      input Filter {{ color: ColorFilter parent: Filter }}
      input ColorFilter {{ eq: Color }}
      enum Color {{ LIGHT_BLUE RED }}"#
    ));
    let sdl = slice(&mut mode, r#"slice_schema("products by color", #{max_bytes: 500})"#);
    let operation =
      format!("{{ products(first: 5, filter: {{color: {{eq: LIGHT_BLUE}}}}) {{ totalCount {selection} }} }}");
    assert!(accepts(&sdl, &operation), "{sdl}");
    assert!(!sdl.contains("parent:"), "{sdl}");
  }
}

#[test]
fn a_multiword_enum_value_can_locate_the_corresponding_object() {
  let mut mode = runtime(
    "type Query { orders: [Order!]! } type Order { status: OrderStatus! }
     enum OrderStatus { AWAITING_PICKUP DELIVERED }",
  );
  for phrase in ["awaiting pickup", "AWAITING_PICKUP"] {
    let sdl = slice(&mut mode, &format!(r#"slice_schema("{phrase}")"#));
    assert!(accepts(&sdl, "{ orders { status } }"), "{sdl}");
    assert!(sdl.contains("AWAITING_PICKUP"), "{sdl}");
  }
}

#[test]
fn prefers_named_lookups_and_keeps_a_relation_next_to_its_foreign_key() {
  let mut mode = runtime(
    "type Query { allBookings: [Booking!]! booking(id: ID!): Booking }
     type Booking { guestId: ID guest: Guest } type Guest { name: String! }",
  );
  let sdl = slice(&mut mode, r#"slice_schema("Booking.guestId", #{max_bytes: 160})"#);
  assert!(
    accepts(&sdl, r#"{ booking(id: "A") { guestId guest { name } } }"#),
    "{sdl}"
  );
}

#[test]
fn prefers_the_union_with_the_requested_member_when_only_one_root_fits() {
  let mut mode = runtime(
    "type Query { archive: [Writing!]! archivedRecords: [Material!]! }
     union Writing = Letter | Novel
     union Material = Stamp | Coin
     type Letter { author: String } type Novel { title: String }
     type Stamp { price: Int } type Coin { year: Int }",
  );
  let sdl = slice(&mut mode, r#"slice_schema("archived coins", #{max_bytes: 125})"#);
  assert!(sdl.len() <= 125 && !sdl.contains("Writing"), "{sdl}");
  assert!(accepts(&sdl, "{ archivedRecords { ... on Coin { year } } }"), "{sdl}");
  let sdl = slice(
    &mut mode,
    r#"slice_schema("archived coins by year", #{max_bytes: 125})"#,
  );
  assert!(accepts(&sdl, "{ archivedRecords { ... on Coin { year } } }"), "{sdl}");
}

#[test]
fn a_union_that_cannot_fit_does_not_evict_usable_arguments() {
  let mut mode = runtime(
    "type Query { find(q:String state:State):Result } enum State { ACTIVE PAUSED }
     union Result = Hotel | AdditionalResult | AnotherLongRecord | AlternativeResult | RemainingCandidate
     type Hotel { rating:Float } type AdditionalResult { city:String } type AnotherLongRecord {city:String}
     type AlternativeResult {city:String} type RemainingCandidate {city:String}",
  );
  let sdl = slice(&mut mode, r#"slice_schema("Hotel.rating",#{max_bytes:160})"#);
  assert!(
    accepts(&sdl, r#"{find(q:"a",state:PAUSED){...on Hotel{rating}}}"#),
    "{sdl}"
  );
}

#[test]
fn compact_unions_keep_concrete_targets_and_inline_fragments() {
  let mut mode = runtime(
    "type Query { find:Result }
     union Result = UnrelatedRecord | Hotel | Cabin | OtherResult
     type UnrelatedRecord { name:String } type OtherResult { name:String }
     type Hotel { rating:Float } type Cabin { berths:Int }",
  );
  for query in [r#""Hotel.rating""#, r#""hotel rating""#] {
    let sdl = slice(&mut mode, &format!("slice_schema({query}, #{{max_bytes:95}})"));
    assert!(accepts(&sdl, "{ find { ... on Hotel { rating } } }"), "{sdl}");
  }
  let sdl = slice(
    &mut mode,
    r#"slice_schema(["Hotel.rating","Cabin.berths"], #{max_bytes:125})"#,
  );
  assert!(
    accepts(&sdl, "{ find { ... on Hotel { rating } ... on Cabin { berths } } }"),
    "{sdl}"
  );
}

#[test]
fn keeps_recursive_inputs_and_matching_optional_fields_within_the_utf8_budget() {
  let mut mode = runtime(
    r#"type Query { measure(set: Sample!): Int }
       input Sample { groups: [Sample!]! shade: Shade note: String = "Café" region: Region }
       enum Shade { LIGHT DARK }
       input Region { code: String! }"#,
  );
  let sdl = slice(&mut mode, r#"slice_schema("measure by region")"#);
  assert!(sdl.contains(r#"note: String = "Café""#), "{sdl}");
  let operation = r#"{ measure(set: {groups: [{groups: []}], shade: DARK, region: {code: "A"}}) }"#;
  assert!(accepts(&sdl, operation), "{sdl}");
  let mut bounded = |n| {
    slice(
      &mut mode,
      &format!(r#"slice_schema("measure by region", #{{max_bytes: {n}}})"#),
    )
  };
  assert_eq!(bounded(sdl.len()), sdl);
  let reduced = bounded(sdl.len() - 1);
  assert!(reduced.len() < sdl.len());
  assert!(accepts(&reduced, "{ measure(set: {groups: []}) }"), "{reduced}");
}

#[test]
fn includes_the_sibling_named_as_a_replacement_for_a_deprecated_field() {
  let mut mode = runtime(
    r#"type Query {
      legacyCode: String @deprecated(reason: "Use referenceCode instead.")
      moreInformationAboutTheLegacyCode: String
      referenceCode: ID!
    }"#,
  );
  let sdl = slice(&mut mode, r#"slice_schema("Query.legacyCode", #{max_bytes: 82})"#);
  assert!(sdl.contains("legacyCode:String @deprecated"), "{sdl}");
  assert!(accepts(&sdl, "{ referenceCode }"), "{sdl}");
}

#[test]
fn short_forms_can_reach_a_compound_type_without_an_exact_field_match() {
  let mut mode = runtime(
    "type Query { invoices: [Invoice] orders: [PurchaseOrder] }
     type Invoice { name: String } type PurchaseOrder { number: Int }",
  );
  for phrase in ["PO details", "PO", "POs", "PurchaseOrder"] {
    let sdl = slice(&mut mode, &format!(r#"slice_schema("{phrase}", #{{max_bytes: 90}})"#));
    assert!(accepts(&sdl, "{ orders { number } }"), "{sdl}");
  }
}

#[test]
fn narrowed_return_types_do_not_open_unrelated_branches_or_depend_on_prior_searches() {
  for variants in [
    "interface Product { id: ID! } type Apple implements Product { id: ID! } type Pear implements Product { id: ID! ripeness: Int }",
    "union Product = Apple | Pear type Apple { id: ID! } type Pear { ripeness: Int }",
  ] {
    let mut mode = runtime(&format!(
      r#"type Query {{ shop: Store }} type Mutation {{ change: Vendor }}
         interface Vendor {{ "rareproduct" goods: Product }}
         type Store implements Vendor {{ goods: Apple }} {variants}"#
    ));
    let exact = slice(&mut mode, r#"slice_schema("Vendor.goods")"#);
    assert!(
      accepts(&exact, "{ shop { goods { id } } }") && !exact.contains("ripeness"),
      "{exact}"
    );
    let request = r#"slice_schema("rareproduct")"#;
    let before = slice(&mut mode, request);
    assert!(accepts(&before, "{ shop { goods { id } } }"), "{before}");
    assert!(!before.contains("ripeness"), "{before}");
    let mutation = slice(&mut mode, r#"slice_schema("goods", #{operation:"mutation"})"#);
    assert!(mutation.contains("ripeness"), "{mutation}");
    assert_eq!(before, slice(&mut mode, request));
    assert!(!slice(&mut mode, r#"slice_schema(["rareproduct", "goods"])"#).contains("ripeness"));

    // The full schema reaches Pear, but the selected path through Store still returns only Apple.
    let mut mode = runtime(&format!(
      r#"type Query {{ shop: Store browse: Directory }} type Directory {{ goods: Product }}
         interface Vendor {{ goods: Product }} type Store implements Vendor {{ goods: Apple }} {variants}"#
    ));
    let exact = slice(&mut mode, r#"slice_schema("Vendor.goods")"#);
    assert!(!exact.contains("ripeness"), "{exact}");
    let both = slice(&mut mode, r#"slice_schema(["Vendor.goods","Pear.ripeness"])"#);
    assert!(
      accepts(&both, "{ browse { goods { ... on Pear { ripeness } } } }"),
      "{both}"
    );
  }
}

#[test]
fn small_budgets_keep_explicit_hits_ahead_of_siblings_and_description_matches() {
  let mut mode = runtime(
    "type Query { read: Measurement }
     interface Measurement { id: ID! }
     type Alpha implements Measurement { id: ID! previousMeasurement: String anotherMeasurement: String }
     type Beta implements Measurement { id: ID! targetValue: Float! }",
  );
  for query in ["Beta.targetValue", "target value"] {
    let sdl = slice(&mut mode, &format!(r#"slice_schema("{query}", #{{max_bytes:160}})"#));
    assert!(accepts(&sdl, "{ read { ... on Beta { targetValue } } }"), "{sdl}");
  }
  for old in ["", "@deprecated"] {
    let mut mode = runtime(&format!(
      r#"type Query {{ textile: Textile "Textile station" old: Archive {old} }}
         type Textile {{ tension: Float! }}
         type Archive {{ "The tension value." sample: Float! {old} }}"#
    ));
    let sdl = slice(&mut mode, r#"slice_schema("textile tension", #{max_bytes:92})"#);
    assert!(accepts(&sdl, "{ textile { tension } }"), "{sdl}");
  }
}

#[test]
fn finds_collapsed_compounds_and_current_user_lookups() {
  let mut mode = runtime(
    "type Query { viewer: Profile }
     type Profile { deliveryDate: String apiURL: String loyalty_points: Int }
     type Hidden { deliveryDate: Int }",
  );
  for field in ["deliveryDate", "apiURL", "loyalty_points"] {
    let term = field.to_ascii_lowercase().replace('_', "");
    let sdl = slice(&mut mode, &format!(r#"slice_schema("{term}")"#));
    assert!(accepts(&sdl, &format!("{{ viewer {{ {field} }} }}")), "{sdl}");
    assert!(!sdl.contains("Hidden"));
    let code = format!(r#"search_schema("{term}", #{{on:"Profile"}})[0].coordinate"#);
    assert_eq!(mode.execute(&code).result.unwrap(), format!("Profile.{field}"));
  }
  assert!(slice(&mut mode, r#"slice_schema("whoami")"#).contains("viewer:Profile"));
}

#[test]
fn includes_one_of_input_choices_and_required_children() {
  let mut mode = runtime(
    "input Choice @oneOf { email: EmailAddress phone: PhoneNumber }
     input EmailAddress { addr: String! } input PhoneNumber { number: String! }
     type Query { customer(by: Choice!): String }",
  );
  let sdl = slice(&mut mode, r#"slice_schema("customer")"#);
  assert!(
    sdl.contains("input Choice @oneOf { email: EmailAddress phone: PhoneNumber }"),
    "{sdl}"
  );
  assert!(
    accepts(&sdl, r#"{ customer(by: { email: { addr: "mail" } }) }"#),
    "{sdl}"
  );
  let stub = slice(&mut mode, r#"slice_schema("customer", #{max_bytes: 80})"#);
  assert!(stub.contains("input Choice @oneOf"), "{stub}");
}

#[test]
fn introspection_outputs_do_not_require_indexed_coordinates() {
  let mut mode = runtime(
    "type Query { meta: __Type revision: Int data: Result }
     type Memo { id: ID } union Result = Memo | __Type",
  );
  assert!(slice(&mut mode, r#"slice_schema("document revision")"#).contains("revision:Int"));
  assert!(slice(&mut mode, r#"slice_schema("revision")"#).contains("revision:Int"));
}

#[test]
fn optional_arguments_preserve_the_requested_path_as_the_budget_grows() {
  let mut mode = runtime(
    "type Query { reports(filter: Filter): Report } type Report { summary: String }
     input Filter { unrelatedOption0: String unrelatedOption1: String unrelatedOption2: String
                    unrelatedOption3: String unrelatedOption4: String unrelatedOption5: String }",
  );
  for budget in (90..=300).step_by(10) {
    let code = format!(r#"slice_schema("Report.summary", #{{max_bytes:{budget}}})"#);
    let sdl = slice(&mut mode, &code);
    assert!(
      sdl.len() <= budget && accepts(&sdl, "{ reports { summary } }"),
      "{budget} {sdl}"
    );
  }
}

#[test]
fn scopes_multiword_hits_to_the_requested_operation_before_truncation() {
  let mut sdl = String::from(
    "type Query { viewer: Person invoice: Invoice } type Person { invoiceTotal: Float }
    type Invoice { issuedAt: String } type Mutation {",
  );
  for i in 0..60 {
    sdl.push_str(&format!(" save{i}: Archive{i}"));
  }
  sdl.push('}');
  for i in 0..60 {
    sdl.push_str(&format!(" type Archive{i} {{ invoiceTotal: Float }}"));
  }
  let mut mode = runtime(&sdl);
  for term in ["invoice total", "InvoiceTotal"] {
    let sdl = slice(&mut mode, &format!(r#"slice_schema("{term}")"#));
    assert!(
      accepts(&sdl, "{ viewer { invoiceTotal } }") && !sdl.contains("Archive"),
      "{sdl}"
    );
  }
}

#[test]
fn precise_lookups_stop_after_the_route_and_target() {
  let mut mode = runtime(
    "type Query { ledger(id: ID!): Ledger archive: Archive }
     type Ledger { billingCode: String postedOn: String notes: String }
     type Archive { billingCode: String older: Ledger }",
  );
  for (term, field) in [
    ("Ledger.billingCode", "billingCode"),
    ("ledger.billingcode", "billingCode"),
    ("postedon", "postedOn"),
  ] {
    let sdl = slice(&mut mode, &format!(r#"slice_schema("{term}")"#));
    assert!(
      accepts(&sdl, &format!(r#"{{ ledger(id:"id") {{ {field} }} }}"#)),
      "{sdl}"
    );
    assert!(!sdl.contains("archive") && !sdl.contains("notes"), "{sdl}");
  }
  let broad = slice(&mut mode, r#"slice_schema("billingcode")"#);
  assert!(broad.contains("Archive") && broad.contains("Ledger"), "{broad}");
}

#[test]
fn a_spaced_owner_and_flattened_field_identify_the_same_coordinate() {
  let mut mode = runtime("type Query { box: Box boxCode: ID } type Box { attr: String billingCode: Int }");
  for opts in ["#{}", r#"#{ kinds: ["field"] }"#] {
    let code = format!(r#"search_schema("box billingcode", {opts})[0].coordinate"#);
    assert_eq!(mode.execute(&code).result.unwrap(), "Box.billingCode");
  }
  let sdl = slice(&mut mode, r#"slice_schema("box billingcode", #{ max_bytes: 68 })"#);
  assert!(accepts(&sdl, "{ box { billingCode } }"), "{sdl}");
}

#[test]
fn owner_with_a_singular_noun_finds_the_plural_collection_before_unrelated_links() {
  let mut mode = runtime(
    "type Query { fee: Fee ledger: Ledger } type Ledger { code: String fees: [Fee] } type Fee { amount: Float }",
  );
  let sdl = slice(&mut mode, r#"slice_schema("ledger fee", #{ max_bytes: 78 })"#);
  assert!(sdl.contains("fees:[Fee]"), "{sdl}");
}

#[test]
fn arrays_keep_each_requested_route_before_spending_space_on_neighbours() {
  let mut mode = runtime(
    "type Query { read: Viewer ledger: Ledger }
     type Viewer { importantValue: Int unrelatedFieldOne: String unrelatedFieldTwo: String }
     type Ledger { netBalance: Int }",
  );
  let single = slice(&mut mode, r#"slice_schema("Viewer.importantValue")"#);
  let repeated = slice(
    &mut mode,
    r#"slice_schema([" Viewer.importantValue ", "Viewer.importantValue"])"#,
  );
  assert_eq!(repeated, single);
  for terms in [
    r#"["Viewer.importantValue","Ledger.netBalance"]"#,
    r#"["Ledger.netBalance","Viewer.importantValue","Ledger.netBalance"]"#,
  ] {
    let excerpt = slice(&mut mode, &format!("slice_schema({terms}, #{{max_bytes:120}})"));
    assert!(
      accepts(&excerpt, "{ read { importantValue } ledger { netBalance } }"),
      "{excerpt}"
    );
  }
}

#[test]
fn named_mutations_keep_their_own_nested_route_in_either_order() {
  let schema = "schema { query: Read mutation: Save }
    type Read { product: Product }
    type Save { archive(id: ID!): Envelope removeAll: Product reprice: Product restock: Warehouse }
    type Envelope { item: Product }
    type Product { title: String reprice: Int }
    type Warehouse { stock: Int }";
  let mut mode = runtime(schema);
  for terms in [
    r#"["Save.archive", "product title"]"#,
    r#"["Product.title", "Save.archive"]"#,
    r#"["archive", "title"]"#,
    r#"["title", "archive"]"#,
  ] {
    let code = format!(r#"slice_schema({terms}, #{{operation:"mutation", max_bytes:140}})"#);
    let sdl = slice(&mut mode, &code);
    assert!(
      accepts(&sdl, r#"mutation { archive(id:"A") { item { title } } }"#),
      "{terms} {sdl}"
    );
    assert!(!sdl.contains("removeAll"), "{sdl}");
  }
  // A qualified member with the same name as a command must stay a member.
  let sdl = slice(
    &mut mode,
    r#"slice_schema(["Save.archive", "Product.reprice"], #{operation:"mutation"})"#,
  );
  assert!(
    accepts(&sdl, r#"mutation { archive(id:"A") { item { reprice } } }"#),
    "{sdl}"
  );
  assert!(!accepts(&sdl, "mutation { reprice { __typename } }"), "{sdl}");
  // The shared search index must still see the entire root on subsequent calls.
  let probe = r#"slice_schema("warehouse stock", #{operation:"mutation"})"#;
  assert_eq!(slice(&mut mode, probe), slice(&mut runtime(schema), probe));
}

#[test]
fn several_requested_mutations_and_ambiguous_members_remain_visible() {
  let mut mode = runtime(
    "type Query { ping: Int }
     type Mutation { archive: Receipt reprice: Product removeAll: Product }
     type Receipt { id: ID item: Product owner: Person }
     type Product { id: ID title: String }
     type Person { id: ID }",
  );
  let sdl = slice(&mut mode, r#"slice_schema(["archive", "id"], #{operation:"mutation"})"#);
  assert!(
    accepts(&sdl, "mutation { archive { id item { id } owner { id } } }"),
    "{sdl}"
  );
  assert!(!sdl.contains("removeAll"), "{sdl}");
  for terms in [
    r#"["archive", "reprice", "Product.title"]"#,
    r#"["Product.title", "Mutation.reprice", "Mutation.archive"]"#,
  ] {
    let code = format!(r#"slice_schema({terms}, #{{operation:"mutation"}})"#);
    let sdl = slice(&mut mode, &code);
    assert!(
      accepts(&sdl, "mutation { archive { item { title } } reprice { title } }"),
      "{sdl}"
    );
    assert!(!sdl.contains("removeAll"), "{sdl}");
  }
}

#[test]
fn a_named_payload_relation_beats_an_unrequested_shortcut() {
  let mut mode = runtime(
    "type Query { ping: Int }
     type Mutation { archive: Receipt erase: Product }
     type Receipt { id: ID alias: Product item: Envelope owner: Person }
     type Envelope { next: Product }
     type Product { id: ID }
     type Person { email: String }",
  );
  for terms in [
    r#"["archive", "item", "id"]"#,
    r#"["Product.id", "Receipt.item", "Mutation.archive"]"#,
  ] {
    let code = format!(r#"slice_schema({terms}, #{{operation:"mutation", max_bytes:145}})"#);
    let sdl = slice(&mut mode, &code);
    assert!(
      accepts(&sdl, "mutation { archive { item { next { id } } } }"),
      "{terms} {sdl}"
    );
  }
  // A separate requested field may need a second payload relation.
  let sdl = slice(
    &mut mode,
    r#"slice_schema(["archive", "Receipt.item", "Product.id", "Person.email"], #{operation:"mutation"})"#,
  );
  assert!(
    accepts(&sdl, "mutation { archive { item { next { id } } owner { email } } }"),
    "{sdl}"
  );
}

#[test]
fn named_payload_relations_can_lead_to_the_same_result() {
  let mut mode = runtime(
    "type Query { ping: Int }
     type Mutation { archive: Receipt erase: Product }
     type Receipt { alias: Product item: Envelope }
     type Envelope { nested: Outer }
     type Outer { next: Inner }
     type Inner { value: Product }
     type Product { id: ID }",
  );
  for action in ["archive", "Mutation.archive"] {
    let code = format!(
      r#"slice_schema(["{action}", "Receipt.item", "Receipt.alias", "Product.id"], #{{operation:"mutation"}})"#
    );
    let sdl = slice(&mut mode, &code);
    assert!(
      accepts(
        &sdl,
        "mutation { archive { alias { id } item { nested { next { value { id } } } } } }"
      ),
      "{sdl}"
    );
    assert!(!sdl.contains("erase"), "{sdl}");
  }
}

#[test]
fn an_explicit_mutation_is_not_replaced_by_a_shorter_sibling() {
  for field in ["archive", "save"] {
    let mut mode = runtime(&format!(
      "type Query {{ ping:Int }}
       type Mutation {{ {field}(id:ID! note:String reason:String reporter:String):Product purgeAll:Product }}
       type Product {{ name:String }}"
    ));
    for terms in [
      format!(r#"["Mutation.{field}", "Product.name"]"#),
      format!(r#"["Product.name", "Mutation.{field}"]"#),
      format!(r#"["Mutation.{field}", "product name"]"#),
      format!(r#"["{field}", "name"]"#),
    ] {
      for budget in [80, 110] {
        let code = format!(r#"slice_schema({terms}, #{{operation:"mutation", max_bytes:{budget}}})"#);
        let sdl = slice(&mut mode, &code);
        let operation = format!(r#"mutation {{ {field}(id:"A") {{ name }} }}"#);
        assert!(accepts(&sdl, &operation), "{terms} {sdl}");
      }
    }
  }
}

#[test]
fn an_oversized_mutation_does_not_fall_back_to_a_different_action() {
  let mut mode = runtime(
    "type Query { ping:Int }
     type Mutation { archive(by:Input!):Product purgeAll:Product }
     type Product { name:String }
     input Input { a:String! b:String! }",
  );
  for term in ["archive", "archive product name"] {
    let code = format!(r#"slice_schema("{term}", #{{operation:"mutation",max_bytes:80}})"#);
    assert!(slice(&mut mode, &code).is_empty());
  }
}

#[test]
fn a_lighter_or_current_entry_point_keeps_the_requested_field() {
  for args in [format!("(arg:String = \"{}\")", "x".repeat(340)), String::new()] {
    let directive = if args.is_empty() { "@deprecated" } else { "" };
    let mut mode = runtime(&format!(
      "type Query {{ archive{args}: Catalog {directive} browse: Catalog }} type Catalog {{ stockRemaining: Int }}"
    ));
    let sdl = slice(&mut mode, r#"slice_schema("Catalog.stockRemaining", #{max_bytes:135})"#);
    assert!(accepts(&sdl, "{ browse { stockRemaining } }"), "{sdl}");
  }
}

#[test]
fn explicit_query_routes_do_not_change_later_slices() {
  let mut mode = runtime("type Query { a: User b: User } type User { id: ID! }");
  let ordinary = r#"slice_schema("User.id", #{max_bytes:48})"#;
  let first = slice(&mut mode, ordinary);
  assert!(accepts(&first, "{ a { id } }"), "{first}");
  let other = slice(&mut mode, r#"slice_schema(["Query.b", "User.id"], #{max_bytes:48})"#);
  assert!(accepts(&other, "{ b { id } }"), "{other}");
  assert_eq!(slice(&mut mode, ordinary), first);
}

#[test]
fn only_reachable_literal_coordinates_bypass_the_text_index() {
  let schema = Rc::new(to_schema_with_mock_directive(TRAVEL).unwrap());
  let index = SharedIndex::default();
  let slice = |intent| slice_schema(&schema, &index, intent, Map::new()).unwrap();
  for keys in [
    vec!["Booking.confirmationCode"],
    vec!["Booking.confirmationCode", "Hotel.rating"],
  ] {
    let excerpt = slice(Dynamic::from_iter(keys.clone()));
    assert!(index.text.get().is_none());
    assert!(
      accepts(&excerpt, "{ viewer { bookings { confirmationCode } } }"),
      "{excerpt}"
    );
    assert!(!excerpt.contains("status:"), "{excerpt}");
    assert_eq!(excerpt.contains("rating:"), keys.len() == 2);
  }
  let result = slice("Telemetry.sampledAt".into());
  assert!(!result.contains("Telemetry"));
  assert!(index.text.get().is_some());
}

#[test]
fn fits_a_usable_one_of_choice_when_a_nested_option_is_too_wide() {
  let mut mode = runtime(&format!(
    r#"type Query {{ lookup(where:Choice!): Record }}
       type Record {{ code: String! }}
       input Choice @oneOf {{ id: ID address: Address }}
       input Address {{ city: String! note: String = "{}" }}"#,
    "x".repeat(300)
  ));
  let sdl = slice(&mut mode, r#"slice_schema("Record.code",#{max_bytes:140})"#);
  assert!(sdl.contains("input Choice @oneOf { id: ID }"), "{sdl}");
  assert!(accepts(&sdl, r#"{lookup(where:{id:"one"}){code}}"#), "{sdl}");
}

#[test]
fn exact_coordinates_retain_small_concrete_return_types() {
  let mut mode = runtime(
    "type Query { item: Item } interface Item { code: ID! }
     type Shop implements Item { code: ID! openingTime: Int } type Mail implements Item { code: ID! title: String }",
  );
  let sdl = slice(&mut mode, r#"slice_schema("Query.item")"#);
  assert!(
    accepts(&sdl, "{ item { ... on Shop { openingTime } ... on Mail { title } } }"),
    "{sdl}"
  );
}

#[test]
fn trims_wide_optional_arguments_only_to_rescue_the_requested_path() {
  let mut mode = runtime(&format!(
    r#"type Query {{ listing(key: String!, first: Int, after: String, note: String = "{}", group: ID, extra: String): Item }}
       type Item {{ price: Int }}"#,
    "x".repeat(200)
  ));
  let short = slice(&mut mode, r#"slice_schema("Item.price",#{max_bytes:120})"#);
  assert!(
    accepts(&short, r#"{listing(key:"a",first:1,group:"b"){price}}"#),
    "{short}"
  );
  assert!(short.contains("key:String!") && !short.contains("extra:"), "{short}");
  let full = slice(&mut mode, r#"slice_schema("Item.price")"#);
  assert!(
    full.contains("extra:String") && full.contains("note:String = "),
    "{full}"
  );
}

#[test]
fn required_enums_keep_a_named_or_current_value_on_custom_roots() {
  let extras: String = (0..150).map(|i| format!(" REGION_{i}")).collect();
  let mut mode = runtime(&format!(
    r#"schema {{ query: Browse mutation: Commands subscription: Feed }}
       type Browse {{ status: Int }}
       type Commands {{ reserve(by:Key!):Boolean }}
       type Feed {{ changed(batch:Batch!):Boolean }}
       input Key @oneOf {{ zone:Zone }}
       input Batch {{ zone:Zone! children:[Batch!]! }}
       enum Zone {{ OLD @deprecated WEST {extras} FREE_TRADE }}"#
  ));
  let mutation = slice(
    &mut mode,
    r#"slice_schema("reserve free trade", #{operation:"mutation",max_bytes:165})"#,
  );
  assert!(
    accepts(&mutation, "mutation { reserve(by:{zone:FREE_TRADE}) }"),
    "{mutation}"
  );
  let event = slice(
    &mut mode,
    r#"slice_schema("Feed.changed", #{operation:"subscription",max_bytes:170})"#,
  );
  assert!(
    accepts(&event, "subscription { changed(batch:{zone:WEST,children:[]}) }"),
    "{event}"
  );
}

#[test]
fn compact_one_of_prefers_finite_inputs_to_recursive_choices() {
  let mut mode = runtime(
    "type Query { lookup(by:Key!):Int list(by:ListKey!):Int via(by:Another!):Int }
     input Another @oneOf { key:Nested fallback:Cycle }
     input Nested @oneOf { id:ID } input Cycle { ref:Another! }
     input Key @oneOf { ref:Ref direct:Contact }
     input Ref @oneOf { key:Key contact:Contact }
     input Contact { code:ID! }
     input ListKey @oneOf { batch:[ListKey!] contact:Contact }",
  );
  let key = slice(&mut mode, r#"slice_schema("Query.lookup", #{max_bytes:115})"#);
  assert!(accepts(&key, r#"{lookup(by:{direct:{code:"A"}})}"#), "{key}");
  let list = slice(&mut mode, r#"slice_schema("Query.list", #{max_bytes:90})"#);
  assert!(accepts(&list, "{list(by:{batch:[]})}"), "{list}");
  let via = slice(&mut mode, r#"slice_schema("Query.via", #{max_bytes:125})"#);
  assert!(accepts(&via, r#"{via(by:{key:{id:"z"}})}"#), "{via}");
}

#[test]
fn compact_one_of_avoids_a_shorter_name_that_requires_the_same_choice() {
  let mut mode = runtime(
    "type Query { lookup(by:Choice!):ID }
     input Choice @oneOf { k:Key via:Safe }
     input Key { ref:Choice! }
     input Safe { id:ID! more:Addr! }
     input Addr { city:String! note:String }",
  );
  let sdl = slice(&mut mode, r#"slice_schema("Query.lookup", #{max_bytes:150})"#);
  assert!(accepts(&sdl, r#"{lookup(by:{via:{id:"A",more:{city:"B"}}})}"#), "{sdl}");
}

#[test]
fn optional_arguments_cannot_replace_a_required_one_of_with_a_stub() {
  let mut mode = runtime(
    "type Query {lookup(by:Choice! a:Int b:Int c:Int d:Int):Item}
  input Choice @oneOf {id:ID email:String} type Item{price:Int}",
  );
  for budget in 94..140 {
    let code = format!(r#"slice_schema("Item.price",#{{max_bytes:{budget}}})"#);
    let sdl = slice(&mut mode, &code);
    assert!(
      sdl.len() <= budget && accepts(&sdl, r#"{lookup(by:{id:"1"}){price}}"#),
      "{budget} {sdl}"
    );
  }
}

#[test]
fn a_bigger_budget_cannot_evict_the_requested_field_when_expanding_arguments() {
  for (fields, ops, min) in [
    (
      r#"archive(arg:String="x"):Item browse:Item"#,
      ["{archive{price}}", "{browse{price}}"],
      51,
    ),
    (
      "findPriceOverEveryStore(tint:Color):Item",
      ["{findPriceOverEveryStore{price}}", "{findPriceOverEveryStore{price}}"],
      91,
    ),
  ] {
    let mut mode = runtime(&format!(
      "type Query {{ {fields} }} type Item {{price: Int}} enum Color {{ RED BLUE GREEN PINK }}"
    ));
    for budget in min..=120 {
      let sdl = slice(
        &mut mode,
        &format!(r#"slice_schema("Item.price",#{{max_bytes:{budget}}})"#),
      );
      assert!(
        sdl.len() <= budget && ops.iter().any(|op| accepts(&sdl, op)),
        "{budget} {sdl}"
      );
    }
  }
}

#[test]
fn compact_slices_prefer_identifiers_to_acronyms_and_alternatives() {
  let mut mode = runtime(
    "type Query { pets:Pets cargo:CargoArrivalTime viewer:User }
   type Pets { catName:String statusCode:Int whoami:ID }
   type CargoArrivalTime { name:String id:ID }
   type User { state:String login:String }",
  );
  for (term, key) in [("cat name", "catName"), ("whoami", "whoami"), ("status", "statusCode")] {
    let sdl = slice(&mut mode, &format!(r#"slice_schema("{term}",#{{max_bytes:96}})"#));
    assert!(sdl.contains(&format!(" {key}:")), "{term} {sdl}");
  }
}

#[test]
fn compound_lookup_keeps_selectable_children_of_small_payloads() {
  for args in ["", "(first:Int)", "(limit:Int! = 2)"] {
    let mut mode = runtime(&format!(
      "type Query {{ lookupProducts: Batch }}
       type Batch {{ results{args}: [Product] }}
       type Product {{ id: ID! }}"
    ));
    for term in ["lookupProducts", "Query.lookupProducts"] {
      let sdl = slice(&mut mode, &format!(r#"slice_schema("{term}")"#));
      assert!(accepts(&sdl, "{ lookupProducts { results { id } } }"), "{sdl}");
    }
  }
}

#[test]
fn a_mentioned_optional_enum_value_survives_compaction() {
  let extra: String = (0..100).map(|i| format!(" OTHER_{i}")).collect();
  let mut mode = runtime(&format!(
    "type Query {{ catalog(state:State):Int }} enum State {{ ACTIVE {extra} ON_HOLD }}"
  ));
  let sdl = slice(&mut mode, r#"slice_schema("catalog on hold")"#);
  assert!(accepts(&sdl, "{ catalog(state:ON_HOLD) }"), "{sdl}");
  let mut mode = runtime(&format!(
    "type Query {{ catalog(state:State!, prior:State = INACTIVE):Int }} enum State {{ ACTIVE {extra} INACTIVE }}"
  ));
  let sdl = slice(&mut mode, r#"slice_schema("Query.catalog", #{max_bytes:105})"#);
  assert!(
    accepts(&sdl, "{ catalog(state:ACTIVE) }") && sdl.contains("INACTIVE"),
    "{sdl}"
  );
}

#[test]
fn compact_inputs_prefer_a_choice_that_leaves_room_for_required_fields() {
  let mut mode = runtime(
    "type Query { read(by:Lookup!):Int }
     input Lookup @oneOf { x:Address sku:Stock }
     input Address { first:String! last:String! zip:ID! country:String! }
     input Stock { code:ID! }",
  );
  let sdl = slice(&mut mode, r#"slice_schema("Query.read", #{max_bytes:110})"#);
  assert!(accepts(&sdl, r#"{ read(by:{sku:{code:"A"}}) }"#), "{sdl}");
  let mut mode =
    runtime("type Query { read(by:State!):Int } enum State { IS_AVAILABLE_FOR_IMMEDIATE_ENTRANCE YES NO }");
  let sdl = slice(&mut mode, r#"slice_schema("Query.read", #{max_bytes:60})"#);
  assert!(accepts(&sdl, "{ read(by:NO) }"), "{sdl}");
  // A field name that also names a long enum value must not defeat the shortest fallback.
  let mut mode = runtime("type Query { availability(by:State!):Int } enum State { AVAILABILITY IN OUT }");
  let tight = slice(&mut mode, r#"slice_schema("Query.availability", #{max_bytes:64})"#);
  assert!(accepts(&tight, "{ availability(by:IN) }"), "{tight}");
  let roomy = slice(&mut mode, r#"slice_schema("Query.availability", #{max_bytes:72})"#);
  assert!(accepts(&roomy, "{ availability(by:AVAILABILITY) }"), "{roomy}");
}

#[test]
fn named_actions_take_precedence_over_fields_on_their_payload() {
  let mut mode = runtime(
    "schema { query: Read mutation: Edit subscription: Feed }
     type Read { item: Product }
     type Edit { archiveProductById(id:ID!): Product restoreProduct: Product }
     type Feed { productArchived(id:ID!): Product allUpdates: Product }
     type Product { id:ID! archiveProductById:String productArchived:String }",
  );
  for (op, term, expected, other) in [
    (
      "mutation",
      "archive product by id",
      "archiveProductById",
      "restoreProduct",
    ),
    ("mutation", "archiveProductById", "archiveProductById", "restoreProduct"),
    ("subscription", "product archived", "productArchived", "allUpdates"),
  ] {
    let text = slice(
      &mut mode,
      &format!(r#"slice_schema("{term}", #{{operation:"{op}", max_bytes:140}})"#),
    );
    let query = format!(r#"{op} {{ {expected}(id:"A") {{ __typename }} }}"#);
    assert!(accepts(&text, &query), "{text}");
    assert!(!text.contains(other), "{text}");
  }
}

#[test]
fn scoped_action_routes_interface_fields_through_its_payload() {
  let mut mode = runtime(
    "type Query { ping: String }
     interface Record { status: Int }
     type Mutation implements Record { update: Payload status: Int }
     type Payload implements Record { status: Int related: Record }",
  );
  let sdl = slice(
    &mut mode,
    r#"slice_schema(["Mutation.update", "Record.status"], #{operation:"mutation"})"#,
  );
  assert!(
    accepts(&sdl, "mutation { update { ... on Record { status } } }"),
    "{sdl}"
  );
  assert!(!sdl.contains("Mutation implements Record"), "{sdl}");
  let implementations = mode
    .execute(r#"get_implementations(get_type("Record")).map(|t| t.name)"#)
    .result
    .unwrap();
  assert_eq!(implementations.as_array().unwrap().len(), 2);
}

#[test]
fn ambiguous_action_keywords_leave_related_commands_visible() {
  let mut mode = runtime(
    "type Query { ping:Int }
    type Mutation { projectUpdate: String projectLabelUpdate: String }",
  );
  let text = slice(&mut mode, r#"slice_schema("project update", #{operation:"mutation"})"#);
  assert!(
    text.contains("projectUpdate") && text.contains("projectLabelUpdate"),
    "{text}"
  );
}

#[test]
fn precise_lookups_include_paging_and_relationship_fields_through_a_result_wrapper() {
  let mut mode = runtime(
    "type Query { openOrders: Batch recentOrders: Page }
     type Batch { results(first:Int): Page }
     type Page { nodes:[Order] edges:[Edge] pageInfo:Info }
     type Edge { node:Order cursor:String permission:String }
     type Order { id:ID! }
     type Info { hasNextPage:Boolean }",
  );
  let page = "nodes { id } edges { cursor permission node { id } } pageInfo { hasNextPage }";
  for term in ["openOrders", "Query.openOrders"] {
    let sdl = slice(&mut mode, &format!(r#"slice_schema("{term}")"#));
    assert!(
      accepts(&sdl, &format!("{{ openOrders {{ results {{ {page} }} }} }}")),
      "{sdl}"
    );
    assert!(!sdl.contains("recentOrders"), "{sdl}");
  }
  let sdl = slice(&mut mode, r#"slice_schema("recentOrders")"#);
  assert!(accepts(&sdl, &format!("{{ recentOrders {{ {page} }} }}")), "{sdl}");
}

#[test]
fn concrete_fields_fit_before_optional_paging_details() {
  let mut mode = runtime(
    "schema { query:Read }
     type Read { listStock:Page }
     type Page { nodes:[Item!]! edges:[Info!]! pageInfo:Nav totalCount:Int }
     type Info { cursor:String node:Item! permission:String }
     type Nav { endCursor:ID! hasNextPage:Boolean }
     interface Item { id:ID! }
     type Warehouse implements Item { id:ID! region:String shipmentsDone:Int }",
  );
  let sdl = slice(&mut mode, r#"slice_schema("listStock", #{max_bytes:250})"#);
  assert!(
    accepts(
      &sdl,
      "{ listStock { nodes { ... on Warehouse { region shipmentsDone } } } }"
    ),
    "{sdl}"
  );
}

#[test]
fn compact_union_paths_keep_the_requested_member_and_input_choices() {
  let mut mode = runtime(
    "type Query { find(by:Key!): Result }
     input Key @oneOf { name:String id:ID }
     union Result = Resort | Apartment | Bedroom | Villa | Hotel
     type Hotel { rating:Int } type Villa { rooms:Int }
     type Resort { id:ID } type Apartment { id:ID } type Bedroom { id:ID }",
  );
  let sdl = slice(&mut mode, r#"slice_schema("Hotel.rating",#{max_bytes:145})"#);
  for input in [r#"id:"A""#, r#"name:"North""#] {
    assert!(
      accepts(
        &sdl,
        &format!("{{ find(by:{{{input}}}) {{ ... on Hotel {{ rating }} }} }}")
      ),
      "{sdl}"
    );
  }
}

#[test]
fn compact_mutation_keeps_the_record_before_request_metadata() {
  let mut mode = runtime(
    "schema { query: Read mutation: Write }
    type Read { ping:Int }
    type Write { openCase(by:Input!): Receipt }
    input Input { code:ID! }
    type Receipt { clientMutationId:String errors:[Problem] case:Case }
    type Problem { text:String } type Case { number:Int }",
  );
  let text = slice(
    &mut mode,
    r#"slice_schema("open case", #{operation:"mutation",max_bytes:158})"#,
  );
  assert!(
    accepts(&text, r#"mutation {openCase(by:{code:"C"}){case{__typename}}}"#),
    "{text}"
  );
}

#[test]
fn payload_does_not_displace_a_required_choice() {
  let mut mode = runtime(
    "type Query { ping:Int }
    type Mutation { openCase(by:Key!):Receipt }
    input Key @oneOf { id: ID name: String }
    type Receipt { record:Case }
    type Case { number:Int }",
  );
  for budget in 98..=168 {
    let text = slice(
      &mut mode,
      &format!(r#"slice_schema("openCase", #{{operation:"mutation",max_bytes:{budget}}})"#),
    );
    assert!(
      accepts(&text, r#"mutation {openCase(by:{id:"C"}){__typename}}"#),
      "{budget} {text}"
    );
  }
}

#[test]
fn wide_connections_keep_the_cursor_and_optional_arguments_on_exact_lookups() {
  let extra = (0..710).map(|i| format!(" cost{i}:Int")).collect::<String>();
  let mut mode = runtime(&format!(
    "type Query {{ listStock:Page other:Page }}
     type Mutation {{ holdStock:Page releaseStock:Page }}
     type Page {{ nodes:[Item] edges:[Link] pageInfo:Nav }}
     type Link {{ node:Item cursor:String priority:Int }}
     type Item {{ id:ID {extra} price(format:String, a:Int, b:Int, c:Int):Int }}
     type Nav {{ hasNextPage:Boolean }}"
  ));
  for (operation, root, name) in [("query", "Query", "listStock"), ("mutation", "Mutation", "holdStock")] {
    for term in [name.to_owned(), format!("{root}.{name}")] {
      let excerpt = slice(
        &mut mode,
        &format!(r#"slice_schema("{term}", #{{operation:"{operation}"}})"#),
      );
      assert!(
        accepts(
          &excerpt,
          &format!(
            r#"{operation} {{ {name} {{ edges {{ cursor priority node {{ price(format:"EUR") }} }} pageInfo {{ hasNextPage }} }} }}"#
          )
        ),
        "{term}"
      );
      assert!(
        !excerpt.contains("releaseStock") && !excerpt.contains("other:"),
        "{term}"
      );
    }
  }
}

#[test]
fn multiword_actions_route_requested_fields_through_the_named_root() {
  let mut mode = runtime(
    "type Query { inventory:[Product] }
     type Mutation { holdStock:Event releaseStock:Product }
     type Subscription { stockChanged:Event productCreated:Product }
     type Event { item:Product } type Product { name:String }",
  );
  for (op, hint, field, other) in [
    ("mutation", "hold stock", "holdStock", "releaseStock"),
    ("mutation", "hold-stock", "holdStock", "releaseStock"),
    ("subscription", "stock changed", "stockChanged", "productCreated"),
  ] {
    let excerpt = slice(
      &mut mode,
      &format!(r#"slice_schema(["{hint}","Product.name"], #{{operation:"{op}"}})"#),
    );
    assert!(
      accepts(&excerpt, &format!("{op} {{ {field} {{ item {{ name }} }} }}")),
      "{excerpt}"
    );
    assert!(!excerpt.contains(other), "{excerpt}");
  }
}

#[test]
fn a_narrow_page_slice_fits_the_result_fields_before_alternate_routes() {
  let extra = (0..30).map(|i| format!(" cost{i}:Int")).collect::<String>();
  let mut mode = runtime(&format!(
    "type Query {{ listings:Page }}
     type Page {{ nodes:[Item] edges:[Link] pageInfo:Nav }}
     type Link {{ node:Item cursor:String }}
     type Item {{ id:ID {extra} available:Boolean }}
     type Nav {{ hasNextPage:Boolean startCursor:String endCursor:String }}"
  ));
  let item = "nodes { id available }";
  let compact = slice(&mut mode, r#"slice_schema("Query.listings", #{max_bytes:510})"#);
  assert!(accepts(&compact, &format!("{{ listings {{ {item} }} }}")), "{compact}");
  let normal = slice(&mut mode, r#"slice_schema("Query.listings")"#);
  assert!(
    accepts(
      &normal,
      &format!("{{ listings {{ {item} edges {{ cursor }} pageInfo {{ hasNextPage }} }} }}")
    ),
    "{normal}"
  );
}

#[test]
fn isolated_words_can_reach_output_types_without_crossing_operation_roots() {
  let mut mode = runtime(
    r#"type Query { shipments: [Parcel] stores: [Store] state: String }
       type Parcel { deliveredAt: String status: ParcelDisposition }
       enum ParcelDisposition { SEALED "In transit." MOVING }
       "Warehouses that fulfill requests." type Store { id: ID }
       type Mutation { retry: Job }
       type Job { state: JobState rejectedAt: String }
       enum JobState { BACKOFF }"#,
  );
  for (word, query) in [
    ("undelivered", "{ shipments { deliveredAt } }"),
    ("sealed", "{ shipments { status } }"),
    ("SEALED", "{ shipments { status } }"),
    ("transit", "{ shipments { status } }"),
    ("warehouses", "{ stores { id } }"),
  ] {
    let sdl = slice(&mut mode, &format!(r#"slice_schema("{word}")"#));
    assert!(!sdl.is_empty() && accepts(&sdl, query), "{word}: {sdl}");
  }
  for word in ["backoff", "unrejected", "xqzxw"] {
    assert!(slice(&mut mode, &format!(r#"slice_schema("{word}")"#)).is_empty());
  }
}

#[test]
fn initials_only_fill_empty_excerpts_and_obey_the_operation_root() {
  let mut runtime = runtime(
    "type Query { detail: Invoice item: Section }
     type Invoice { cap: Int }
     type Section { customerAccountPage: CustomerAccountPage purchaseOrder: PurchaseOrder }
     type CustomerAccountPage { value: Int }
     type PurchaseOrder { id: ID }
     type Mutation { purchaseOrder: PurchaseOrder }",
  );
  for q in ["cap", "CAP"] {
    let excerpt = slice(&mut runtime, &format!(r#"slice_schema("{q}", #{{max_bytes:80}})"#));
    assert!(accepts(&excerpt, "{ detail { cap } }"), "{excerpt}");
  }
  let excerpt = slice(&mut runtime, r#"slice_schema("po")"#);
  assert!(accepts(&excerpt, "{ item { purchaseOrder { id } } }"), "{excerpt}");
  assert!(!excerpt.contains("Mutation"));
}

#[test]
fn isolated_input_names_keep_the_argument_chain() {
  let mut mode = runtime(
    "type Query { orders(where: OrderWhere): [Order] }
     type Order { id: ID! }
     input OrderWhere { line: LineInput and: [OrderWhere!] }
     input LineInput { method: MethodInput more: OrderWhere }
     input MethodInput { freight: Int speed: ShippingSpeed }
     enum ShippingSpeed { ECONOMY EXPEDITED }",
  );
  for (word, query) in [
    (
      "expedited",
      "{ orders(where: {line: {method: {speed: EXPEDITED}}}) { id } }",
    ),
    ("freight", "{ orders(where: {line: {method: {freight: 1}}}) { id } }"),
  ] {
    let sdl = slice(&mut mode, &format!(r#"slice_schema("{word}")"#));
    assert!(!sdl.is_empty() && accepts(&sdl, query), "{word} {sdl}");
  }
}

#[test]
fn input_hint_does_not_displace_a_literal_field() {
  let mut mode = runtime("type Query { order(order:ID):Int orderCount:Int orderPaid:Int orderLine:Int }");
  let sdl = slice(&mut mode, r#"slice_schema("order", #{max_bytes:40})"#);
  assert!(accepts(&sdl, r#"{order(order:"a")}"#), "{sdl}");
}

#[test]
fn enum_keywords_follow_reachable_fields_and_nested_predicates() {
  let mut mode = runtime(
    "type Query { offers(filter:Filter):Int phase:Phase }
     input Filter { status:Status next:Filter }
     enum Phase { PENDING CONFIRMED }
     enum Status { IN_PROGRESS DONE }",
  );
  for word in ["IN_PROGRESS", "inprogress", "in progress"] {
    let sdl = slice(&mut mode, &format!(r#"slice_schema("{word}")"#));
    assert!(accepts(&sdl, "{offers(filter:{status:IN_PROGRESS})}"), "{sdl}");
  }
  let sdl = slice(&mut mode, r#"slice_schema("pending")"#);
  assert!(sdl.contains("PENDING") && accepts(&sdl, "{phase}"), "{sdl}");
}

#[test]
fn two_word_queries_match_compound_arguments_and_input_fields() {
  let mut mode = runtime(
    "type Query { albums(addedSince:Int where:Filter):[String] }
    input Filter { label:LabelInput } input LabelInput { postalCode:Int }",
  );
  for (word, query) in [
    ("added since", "{ albums(addedSince: 1) }"),
    ("postal code", "{ albums(where:{label:{postalCode:1}}) }"),
  ] {
    let sdl = slice(&mut mode, &format!(r#"slice_schema("{word}")"#));
    assert!(accepts(&sdl, query), "{sdl}");
  }
}

#[test]
fn falls_back_to_an_unambiguous_word_in_argument_documentation() {
  let mut engine = runtime(
    r#"
    type Query {
      area("A catchment SandStone boundary with a démotivation index, in hectares" size: Int, "How many HECTARES?" n: Int): Int
      volume("The catchment sandstone depth" depth: Int, "Earlier units" area: Float @deprecated): Int
      legacy("Earlier units" n: Int): Int @deprecated
    }
    type Mutation { reset("Other hectares" n: Int): Int }
    type Unreachable { total("Also hectares" n: Int): Int }
  "#,
  );
  let sdl = slice(&mut engine, r#"slice_schema("hectares")"#);
  assert!(accepts(&sdl, "{ area(size: 2, n: 1) }"), "{sdl}");
  assert_eq!(slice(&mut engine, r#"slice_schema("Hectares")"#), sdl);
  for word in [
    "catchment",
    "hectare",
    "earlier",
    "tares",
    "with",
    "motivation",
    "sandstone",
  ] {
    let result = slice(&mut engine, &format!(r#"slice_schema("{word}")"#));
    assert!(result.is_empty(), "{word}: {result}");
  }
  assert_eq!(
    slice(&mut engine, r#"slice_schema("hectares", #{operation:"mutation"})"#),
    ""
  );
  assert_eq!(slice(&mut engine, r#"slice_schema("hectares", #{max_bytes: 1})"#), "");
}

#[test]
fn input_names_keep_digits_and_complete_enum_literals() {
  let variants: String = (0..100).map(|i| format!(" OTHER_{i}")).collect();
  let mut mode = runtime(&format!(
    "type Query {{ books(where: Filter): [ID] }}
    input Filter {{ by: Criteria }} input Criteria {{ code2: Int state: Payment }}
    enum Payment {{ NOT YET PAID NOT_YET YET_PAID NOT_YET_PAID {variants} }}"
  ));
  for (term, value) in [
    ("code2", "code2:1"),
    ("NOT_YET_PAID", "state:NOT_YET_PAID"),
    ("not yet paid", "state:NOT_YET_PAID"),
    ("books NOT_YET_PAID", "state:NOT_YET_PAID"),
  ] {
    let sdl = slice(&mut mode, &format!(r#"slice_schema("{term}")"#));
    assert!(accepts(&sdl, &format!("{{books(where:{{by:{{{value}}}}})}}")), "{sdl}");
  }
}

#[test]
fn a_field_name_disambiguates_nested_predicates() {
  let mut mode = runtime(
    "type Query { parks(where:Land):[ID] boats(where:Sea):[ID] }
   input Land { air:Weather } input Sea { water:Weather } input Weather { depth: Int }",
  );
  for term in [r#""boats depth""#, r#""depth boats""#, r#"["boats","depth"]"#] {
    let sdl = slice(&mut mode, &format!("slice_schema({term})"));
    assert!(accepts(&sdl, "{boats(where:{water:{depth:1}})}"), "{term}: {sdl}");
  }
}

#[test]
fn trims_unrelated_arguments_and_siblings_before_a_requested_input_path() {
  let expected = "type Query { trips(where:Filter):Int }\ninput Filter { via: Port }\ninput Port { depth: Int }\n";
  let mut mode = runtime(
    "type Query { trips(where:Filter extra:String):Int }
    input Filter { via:Port } input Port { name:String depth:Int }",
  );
  let sdl = slice(
    &mut mode,
    &format!(r#"slice_schema("depth", #{{max_bytes:{}}})"#, expected.len()),
  );
  assert_eq!(sdl, expected);
}

#[test]
fn fits_a_named_oneof_branch_under_a_tight_budget() {
  let expected =
    "type Query { trips(where:Filter!):Int }\ninput Filter @oneOf { via: Port }\ninput Port { depth: Int }\n";
  let mut mode = runtime(
    "type Query { trips(where:Filter!):Int }
    input Filter @oneOf { id: ID via:Port } input Port { depth:Int }",
  );
  let sdl = slice(
    &mut mode,
    &format!(r#"slice_schema("depth", #{{max_bytes:{}}})"#, expected.len()),
  );
  assert_eq!(sdl, expected);
}

#[test]
fn preserves_the_requested_enum_argument_before_recording_other_values() {
  let expected = "type Query { launch(mode:Mode):Int }\nenum Mode { ALPHA }\n";
  let mut mode = runtime("type Query { launch(mode:Mode note:String):Int } enum Mode { LAUNCH ALPHA REJECTED }");
  for budget in expected.len()..=expected.len() + 36 {
    let sdl = slice(
      &mut mode,
      &format!(r#"slice_schema("launch alpha", #{{max_bytes:{budget}}})"#),
    );
    assert!(
      sdl.len() <= budget && sdl.contains("mode:Mode") && sdl.contains("ALPHA"),
      "{budget}: {sdl}"
    );
  }
}

#[test]
fn nested_one_of_hints_keep_a_finite_path() {
  let mut mode = runtime(
    "type Query { pick(key:Choice!):Int }
     input Choice @oneOf { id: ID route: Route }
     input Route @oneOf { code: ID zone: Zone }
     enum Zone { NORTH SOUTH }",
  );
  let expected = "type Query { pick(key:Choice!):Int }\ninput Choice @oneOf { route: Route }\ninput Route @oneOf { zone: Zone }\nenum Zone { SOUTH }\n";
  let sdl = slice(
    &mut mode,
    &format!(r#"slice_schema("pick south", #{{max_bytes:{}}})"#, expected.len()),
  );
  assert_eq!(sdl, expected);

  let mut mode = runtime(
    "type Query { pick(key:Choice!):Int }
    input Choice @oneOf { id:ID route:Route }
    input Route { next:Choice! marker:Int spare:String }",
  );
  let sdl = slice(&mut mode, r#"slice_schema("marker",#{max_bytes:116})"#);
  assert!(!sdl.contains("route: Route") || sdl.contains("id: ID"), "{sdl}");
}

#[test]
fn a_qualified_lookup_is_precise_when_a_collapsed_label_also_matches_a_flag() {
  let mut mode = runtime(
    "type Query{current:Current archive:Archive unused:Int} type Current{airPort:String} type Archive{isAirPort:Boolean}",
  );
  let both = slice(&mut mode, r#"slice_schema("airport")"#);
  assert!(
    both.contains("isAirPort") && both.contains("airPort") && !both.contains("unused"),
    "{both}"
  );
  let exact = slice(&mut mode, r#"slice_schema("Current.airPort")"#);
  assert!(exact.contains("airPort") && !exact.contains("isAirPort"), "{exact}");
}
