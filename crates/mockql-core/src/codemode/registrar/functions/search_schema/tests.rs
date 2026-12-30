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

use super::{SharedIndex, definition::search_schema, ranked_fields};
use crate::codemode::ScriptRuntime;
use crate::to_schema_with_mock_directive;
use rhai::{Dynamic, Map};
use serde_json::json;
use std::rc::Rc;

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
fn inflections_and_flattened_names_honor_the_requested_owner() {
  let mut runtime = runtime(
    r#"type Query { order: Order lineItem: ID lineItems: [ID] }
       type Order { lineItems: [ID] "Apply AirMiles." bonus: Int actorLocation:String actor:ID }
       input Filter { lineItem: ID airMile: Int }"#,
  );
  let result = runtime
    .execute(
      r#"
      ["lineitem", "lineit-em", "orderlineitems", "airmiles", "querylineitems", "actors"]
        .map(|q| search_schema(q, #{on:"Order"}).map(|h| h.coordinate))
      "#,
    )
    .result
    .unwrap();
  assert_eq!(
    result,
    json!([
      ["Order.lineItems"],
      ["Order.lineItems"],
      ["Order.lineItems"],
      ["Order.bonus"],
      [],
      ["Order.actor", "Order.actorLocation"]
    ])
  );
}

#[test]
fn unrelated_spellings_do_not_hide_scoped_alternatives() {
  let mut mode = runtime(
    "type Query { result: Record }
     type Record { telephone: String link: String identifier: String }
     input Filter { url: String id: ID }
     type Mutation { phone: String telephone: String }",
  );
  for (term, name) in [("phone", "telephone"), ("url", "link"), ("id", "identifier")] {
    let code = format!(r#"search_schema("{term}", #{{on:"Record"}}).map(|h| h.coordinate)"#);
    assert_eq!(mode.execute(&code).result.unwrap(), json!([format!("Record.{name}")]));
    let code = format!(r#"slice_schema("{term}")"#);
    let sdl = mode.execute(&code).result.unwrap();
    assert!(sdl.as_str().unwrap().contains(&format!(" {name}:")), "{term} {sdl}");
  }
  let code = r#"search_schema("phone", #{on:"Mutation"}).map(|h| h.coordinate)"#;
  assert_eq!(mode.execute(code).result.unwrap(), json!(["Mutation.phone"]));
}

#[test]
fn owner_scoped_long_coordinates_need_only_one_split() {
  let owner = format!("Company{}", "Unit".repeat(18));
  let mut runtime = runtime(&format!(
    "type Query {{ entity:{owner} }} type {owner} {{ webUrl:String }}"
  ));
  let term = format!("{}weburl", owner.to_ascii_lowercase());
  let code = format!(r#"search_schema("{term}", #{{on:"{owner}"}}).map(|h| h.coordinate)"#);
  assert_eq!(
    runtime.execute(&code).result.unwrap(),
    json!([format!("{owner}.webUrl")])
  );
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
    Map::from_iter([("fuzzy".into(), Dynamic::from("true"))]),
    Map::from_iter([("on".into(), Dynamic::from("Status"))]),
    Map::from_iter([
      ("on".into(), Dynamic::from("P")),
      ("kinds".into(), Dynamic::from_iter(["object"])),
    ]),
  ] {
    let index = SharedIndex::default();
    assert!(search_schema(&schema, &index, Dynamic::from("id"), options).is_err());
    assert!(index.text.get().is_none());
  }
}

#[test]
fn shared_hits_outweigh_single_hits_and_ties_keep_round_robin_order() {
  let lists = [vec!["a", "b", "both"], vec!["d", "both", "e"]];
  assert_eq!(
    super::index::fuse(&lists).collect::<Vec<_>>(),
    ["both", "a", "d", "b", "e"]
  );
}

#[test]
fn ranked_fields_keep_the_first_hit_per_topic() {
  let schema = Rc::new(
    to_schema_with_mock_directive(
      "type Query { project: Project } type Project { owner: String ownerName: String license: String }",
    )
    .unwrap(),
  );
  let index = SharedIndex::default();
  let intents = ["owner", "license", "owner"].map(String::from);
  let impls = super::super::ImplementerIndex::new();
  let owners =
    super::super::shortest_path::predecessors(&schema, &impls, "Query", super::super::shortest_path::Goal::Slice);
  let fields = ranked_fields(&schema, &index, intents.into(), &owners).unwrap();
  assert_eq!(fields, ["Project.owner", "Project.license", "Project.ownerName"]);
  assert!(index.text.get().is_some_and(Result::is_ok));
}

#[test]
fn abbreviations_keep_lexical_hits_first_and_respect_field_filters() {
  let mut runtime = runtime(
    "type Query { po: String purchaseOrders: PurchasePage inventory: Inventory }
     type Inventory { sku: ID! }
     type PurchasePage { pageInfo: Info nodes: [PurchaseOrder!]! }
     type PurchaseOrder { amount: Int }
     type Info { hasNextPage: Boolean }",
  );
  let result = runtime.execute(
    r#"
    let hits=search_schema("po", #{kinds:["field"]}).map(|h|h.coordinate);
    [hits[0],hits.contains("Query.purchaseOrders"),
     search_schema("POs",#{kinds:["field"],limit:2}).map(|h| h.coordinate),
     search_schema("inve",#{kinds:["field"],limit:1})[0].coordinate,
     search_schema("po",#{on:"Inventory"}).len(),search_schema("POs",#{kinds:["argument"]}).len()]
  "#,
  );
  assert_eq!(
    result.result.unwrap(),
    json!([
      "Query.po",
      true,
      ["Query.po", "Query.purchaseOrders"],
      "Query.inventory",
      0,
      0
    ])
  );
}

#[test]
fn arrays_rank_unique_hits_with_one_filter_and_limit() {
  let mut rt = runtime(
    "type Query { catalog: Catalog price: Int width: Int }
     type Catalog { price: Int priceCode: String width: Int }",
  );
  let result = rt
    .execute(
      r#"
    let o = #{on: "Catalog",limit: 3};
    let terms = [" price ", "price", "width", "priceCode"];
    let hits = search_schema(terms, o);
    let names = hits.map(|h| h.definition.name);
    [
      names,
      hits.map(|h| h.coordinate).extract(0,2) == search_schema(terms, #{on: "Catalog",limit:2}).map(|h| h.coordinate),
      search_schema(["absentzzzzz", "width"], #{on:"Query"}).map(|h| h.coordinate),
      search_schema(["Catalog", "catalog"], #{kinds:["object"]}).map(|h| h.coordinate)
    ]
  "#,
    )
    .result
    .unwrap();
  assert_eq!(
    result,
    json!([
      ["priceCode", "price", "width"],
      true,
      ["Query.width"],
      ["Catalog", "Query"]
    ])
  );
}

#[test]
fn invalid_batches_do_not_build_the_index() {
  let schema = Rc::new(to_schema_with_mock_directive("type Query { hello: String }").unwrap());
  let index = SharedIndex::default();
  let err = search_schema(&schema, &index, Dynamic::from_iter(["hello", "  "]), Map::new()).unwrap_err();
  assert!(err.to_string().contains("search_schema:"));
  assert!(index.text.get().is_none());
}

#[test]
fn fuzzy_search_is_opt_in_scoped_and_preserves_literal_names() {
  let mut mode = runtime(
    r#"schema { query: Survey mutation: Adjust }
       type Survey { dome: Dome brightness: Int longitude: Float "content" snippet: String context: String }
       type Dome { name: String longitude: Float station: String @deprecated }
       type Adjust { calibrate: Boolean }"#,
  );
  let result = mode
    .execute(
      r#"
      let opts = #{fuzzy:true,limit:1};
      [search_schema("brigthness").len(), search_schema("longitdue",#{fuzzy:true}).map(|h| h.coordinate),
       search_schema("longitdue",#{fuzzy:true,on:"Dome"})[0].coordinate,
       search_schema("nmae",#{fuzzy:true,kinds:["object"]}).len(),
       search_schema("sttaion",opts).len(), search_schema("calbirate",opts).len(),
       search_schema("calbirate",#{on:"Adjust",fuzzy:true})[0].coordinate,
       ["nmae","Dome.longitdue","context"].map(|q|search_schema(q,opts)[0].coordinate),
       ["brigthness","brighttness","brighness","brikhtness"]
         .all(|q|search_schema(q,opts)[0].coordinate=="Survey.brightness")]
      "#,
    )
    .result
    .unwrap();
  assert_eq!(
    result,
    json!([
      0,
      ["Dome.longitude", "Survey.longitude"],
      "Dome.longitude",
      0,
      0,
      0,
      "Adjust.calibrate",
      ["Dome.name", "Dome.longitude", "Survey.context"],
      true
    ])
  );
}

#[test]
fn fuzzy_search_keeps_arguments_and_directives_and_filters_before_limiting() {
  let mut sdl = String::from(
    "directive @throttle(delay: Int) on FIELD_DEFINITION
     type Query { anchor(distance: Int): Int throttles: Int delays: Int distances: Int }
     type Zebra { captain: Int }
     type Mutation { captain: Int }",
  );
  for n in 0..crate::codemode::registrar::MAX_SEARCH_LIMIT {
    sdl.push_str(&format!(" type D{n} {{ captain: Int @deprecated }}"));
  }
  let result = runtime(&sdl)
    .execute(
      r#"
    let opts = #{fuzzy:true, limit:1};
    let hits=["throttle","delay","distance","captian"].map(|term| search_schema(term,opts)[0].coordinate);
    hits.push(search_schema("captian",#{on:"Mutation",fuzzy:true})[0].coordinate);
    hits
    "#,
    )
    .result
    .unwrap();
  assert_eq!(
    result,
    json!([
      "@throttle",
      "@throttle(delay:)",
      "Query.anchor(distance:)",
      "Zebra.captain",
      "Mutation.captain"
    ])
  );
}

#[test]
fn keep_exact_fields_before_partial_name_matches() {
  let mut mode = runtime(
    "type Query { parcel:Parcel pack:Pack costDetails:Int @deprecated }
     type Mutation { costCenter:String costIndex:String costThings:Int }
     type Parcel { cost:Int }
     type Pack { cost:Int }",
  );
  let result = mode
    .execute(r#"search_schema("cost", #{kinds:["field"],limit:2}).map(|h|h.coordinate)"#)
    .result
    .unwrap();
  assert_eq!(result, json!(["Pack.cost", "Parcel.cost"]));
}

#[test]
fn opting_into_suggestions_does_not_reorder_literal_matches() {
  let mut mode = runtime("type Query { a:A b:B bs:[B] } type A { code:Int } type B { code:Int }");
  let result = mode
    .execute(r#"[false,true].map(|f| search_schema("code", #{kinds:["field"],fuzzy:f}).map(|h|h.coordinate))"#)
    .result
    .unwrap();
  assert_eq!(result[0], result[1]);
  assert_eq!(result[0][0], "B.code");
  assert_eq!(result[0][1], "A.code");
}

#[test]
fn field_queries_link_to_active_input_paths_without_crossing_owners() {
  let mut mode = runtime(
    "schema { query: Read mutation: Write }
    type Read { legacy:Archived @deprecated first:East second:West }
    type East { levels(where:Upper):Int }
    type West { levels(where:Lower):Int }
    type Archived { earlier(where:Upper):Int }
    type Write { update(where:Upper):Int }
    input Upper { postalCode:Int } input Lower { postal_code:Int }",
  );
  let result = mode
    .execute(
      r#"
    let fields=#{kinds:["field"]};
    let hits=search_schema("postal_code", fields);
    [hits.map(|h|h.coordinate),search_schema("postalCode",fields).map(|h|h.coordinate),
    search_schema("postal_code",#{on:"East"}).len(),
    search_schema("postal_code",#{limit:1,kinds:["field"]})[0].coordinate]
  "#,
    )
    .result
    .unwrap();
  assert_eq!(result, json!([["West.levels"], ["East.levels"], 0, "West.levels"]));
}

#[test]
fn ambiguity_favors_active_routes_and_accepting_arguments() {
  let mut mode = runtime(
    "type Query { previous: A @deprecated active: B secondary: C }
    type A { items(v:Choice): Int }
    type B { items(v:Choice): Int }
    type C { groups(v:Other): Int }
    enum Choice { IN_TRANSIT } enum Other { InTransit }",
  );
  let result = mode
    .execute(
      r#"
    let opts=#{kinds:["field"]};
    [search_schema("IN_TRANSIT",opts).map(|f|f.coordinate),
     search_schema("groups IN_TRANSIT",opts).map(|f|f.coordinate).contains("C.groups")]
  "#,
    )
    .result
    .unwrap();
  assert_eq!(result, json!([["B.items"], true]));
}

#[test]
fn accepts_field_and_filter_in_both_orders_but_keeps_spaced_coordinates() {
  let mut mode = runtime(
    "type Query { shops(pick:Where):Int trucks(paint:String):Int garage:Trucks }
    input Where { district:String } type Trucks { paint:String }",
  );
  let result = mode
    .execute(
      r#"
    ["shops district","district shops","Trucks paint"].map(|q|search_schema(q,#{kinds:["field"],limit:1})[0].coordinate)
  "#,
    )
    .result
    .unwrap();
  assert_eq!(result, json!(["Query.shops", "Query.shops", "Trucks.paint"]));
}

#[test]
fn examples_follow_only_query_paths_and_bind_missing_arguments() {
  let mut rt = runtime(
    "schema {query: Read mutation: Write} type Read { find(id:ID!): Result }
    union Result = Book | Author
    type Book { title(lang:String!):String teaser:String @deprecated }
    type Author { name:String }
    type Write { remove:Receipt } type Receipt { code: Int }",
  );
  let output = rt
    .execute(
      r#"
     let example=query_examples("Book.title")[0];
     [example.coordinate, validate_request(#{query:example.query,variables:#{id:"b",lang:"en"}}),
      example.query.contains("... on Book"), query_examples("Receipt.code"), query_examples("Book.teaser"),
      query_examples("book.title"), query_examples(["title","name"]).map(|e|validate(e.query)).all(|v|v.is_empty())]
  "#,
    )
    .result
    .unwrap();
  assert_eq!(output, json!(["Book.title", [], true, [], [], [], true]));
}

#[test]
fn exact_examples_skip_text_index_and_do_not_invent_interface_routes() {
  let schema = Rc::new(
    to_schema_with_mock_directive(
      "type Query{entry: Thing} interface Named {name:String}
    type Thing implements Named {name:String} type Other implements Named {name:String secret:String}",
    )
    .unwrap(),
  );
  let cache = SharedIndex::default();
  for (term, n) in [
    ("Named.name", 1),
    ("Other.secret", 0),
    ("Query.entry", 1),
    ("Thing.__typename", 0),
  ] {
    assert_eq!(
      super::examples::query_examples(&schema, &cache, term.into())
        .unwrap()
        .len(),
      n
    );
  }
  assert!(cache.text.get().is_none());
}

#[test]
fn examples_skip_dead_ends_and_follow_concrete_return_types() {
  let mut rt = runtime(
    "type Query { old:Staff @deprecated viewer:Viewer store:Store }
    type Store { staff:Staff }
    interface Viewer { profile:Profile }
    type Reader implements Viewer { profile:ReaderProfile }
    interface Profile { label:String }
    type ReaderProfile implements Profile { label:String }
    type Secret implements Profile { label:String hidden:String }
    type Staff implements Profile { label:String team: String }",
  );
  let output = rt
    .execute(
      r#"
    let example=query_examples("Staff.team")[0].query;
    [example.contains("store"), validate(example), query_examples("Secret.hidden"),query_examples("Query.old")]
  "#,
    )
    .result
    .unwrap();
  assert_eq!(output, json!([true, [], [], []]));
}

#[test]
fn examples_recover_query_hits_past_unreachable_matches_and_avoid_unneeded_variables() {
  let mut schema = String::from("type Query{a(where:ID!):Zed b:Zed} type Zed{displayName:String}");
  for i in 0..60 {
    schema.push_str(&format!(" type Noise{i}{{displayName:String}}"));
  }
  let output = runtime(&schema)
    .execute(
      r#"
    ["displayName","display name",["display","name"]].map(|q|{
      let e=query_examples(q).filter(|e|e.coordinate=="Zed.displayName")[0];
      [validate_request(#{query:e.query}),e.query.contains("$")]
    })
  "#,
    )
    .result
    .unwrap();
  assert_eq!(output, json!([[[], false], [[], false], [[], false]]));
}

#[test]
fn examples_find_literal_match_behind_retired_members() {
  let mut schema = String::from("type Query{active:Zed ");
  for i in 0..64 {
    schema.push_str(&format!("a{i}:A{i} "));
  }
  schema.push_str("} type Zed{label:String}");
  for i in 0..64 {
    schema.push_str(&format!("type A{i}{{label:String @deprecated}} "));
  }
  let output = runtime(&schema)
    .execute(r#"query_examples("label").some(|row|row.coordinate=="Zed.label")"#)
    .result
    .unwrap();
  assert_eq!(output, json!(true));
}

#[test]
fn examples_include_a_leaf_among_repeated_objects_without_reordering_coordinates() {
  let mut rt = runtime(
    "type Query{ firstGroup:Group secondGroup:Group thirdGroup:Group groupName:String }
   type Group { id:ID }",
  );
  let output = rt
    .execute(
      r#"[
   query_examples("group").map(|e|e.coordinate).contains("Query.groupName"),
   query_examples(["Query.firstGroup","Query.secondGroup","Query.thirdGroup","Query.groupName"]).map(|e|e.coordinate)
 ]"#,
    )
    .result
    .unwrap();
  assert_eq!(
    output,
    json!([true, ["Query.firstGroup", "Query.secondGroup", "Query.thirdGroup"]])
  );
}

#[test]
fn empty_queries_can_use_a_unique_regional_spelling_but_never_guess_a_command() {
  let mut rt = runtime(
    "type Query{ product:Product station:Station }
    type Product{backgroundColor:String favourite:String favorite:String shopCentre:String}
    type Station{centre:String} type Mutation{authorize(id:ID!):Boolean}",
  );
  let result=rt.execute(r#"[
     search_schema("colour")[0].coordinate,query_examples("colour")[0].coordinate,
     slice_schema("colour").contains("backgroundColor"),search_schema("favorite")[0].coordinate,
     slice_schema("center"),search_schema("authorise",#{kinds:["field"]}),slice_schema("authorise",#{operation:"mutation"})
   ]"#).result.unwrap();
  assert_eq!(
    result,
    json!([
      "Product.backgroundColor",
      "Product.backgroundColor",
      true,
      "Product.favorite",
      "",
      [],
      ""
    ])
  );
}

#[test]
fn examples_can_show_a_filter_in_a_nested_input() {
  let mut rt = runtime(
    "type Query { shops(where:[Filter!],zone:Int!):[Store] }
    input Filter { scope:ID! by:Key } input Key @oneOf { district:String state:State } enum State { OPEN CLOSED }
    type Store { title:String }",
  );
  let result=rt.execute(r#"
    ["shops district","OPEN shops",["shops","OPEN"]].map(|p|{
      let q=query_examples(p).filter(|e|e.coordinate=="Query.shops")[0].query;
      [validate(q),q.contains("scope:"),q.contains("where:"),q.contains("zone:"),q.contains("district:") && q.contains("String!") || q.contains("state: OPEN")]
    })
 "#).result.unwrap();
  assert_eq!(
    result,
    json!([
      [[], true, true, true, true],
      [[], true, true, true, true],
      [[], true, true, true, true]
    ])
  );
}

#[test]
fn example_filters_can_stop_at_recursive_members() {
  let mut rt = runtime(
    "type Query { items(filter:Where):[Int] }
    input Where { and:[Where!] or:[Where!] }",
  );
  let out = rt
    .execute(
      r#"
    let q=query_examples("items and")[0].query;
    [validate(q),q.contains("and:"),q.contains("[Where!]")]
 "#,
    )
    .result
    .unwrap();
  assert_eq!(out, json!([[], true, true]));
}

#[test]
fn filter_hints_require_an_active_route_and_slices_prefer_it_over_retired_shortcuts() {
  for route in ["", "public:Store"] {
    let mut rt = runtime(&format!(
      "type Query{{old:Record @deprecated {route} }} type Store{{read:Record}}
     type Record{{list(where:Filter):Int}} input Filter{{radius:Int}}"
    ));
    let out=rt.execute(r#"
    [search_schema("radius",#{kinds:["field"]}).len(),slice_schema("radius").contains("public:"),query_examples("radius").len()]
   "#).result.unwrap();
    assert_eq!(
      out,
      if route.is_empty() {
        json!([0, false, 0])
      } else {
        json!([1, true, 1])
      }
    );
  }
}

#[test]
fn examples_link_a_named_child_through_the_requested_relationship() {
  let mut rt = runtime(
    "type Query{person(id:ID!):Person book:Book} type Person{name:String}
   type Book {author:Person editors:Page} type Page{pageInfo:String edges:[Edge]}
   type Edge{node:Person}",
  );
  let out = rt
    .execute(
      r#"
   let a=query_examples("author name")[0].query;
   let b=query_examples(["editors","name"])[0].query;
   [a,b,query_examples("Person.name")[0].query]
 "#,
    )
    .result
    .unwrap();
  assert_eq!(
    out,
    json!([
      "{ book { author { name } } }",
      "{ book { editors { edges { node { name } } } } }",
      "query($id: ID!) { person(id: $id) { name } }"
    ])
  );
}

#[test]
fn examples_follow_concrete_page_results_and_refine_abstract_nodes() {
  let mut rt = runtime(
    "type Query{person:Person entrants:Result listings:Page }
  union Result = Failure | EntriesConnection type Failure{error:String}
  type EntriesConnection{results:[Entry]} union Entry=Person|Company
  type Page{pageInfo:Int nodes:[Entry]} type Person{awards:String} type Company{title:String}",
  );
  let out = rt
    .execute(
      r#"
  ["entrants awards","listings awards"].map(|q|query_examples(q)[0].query)
 "#,
    )
    .result
    .unwrap();
  assert_eq!(
    out,
    json!([
      "{ entrants { ... on EntriesConnection { results { ... on Person { awards } } } } }",
      "{ listings { nodes { ... on Person { awards } } } }"
    ])
  );
}

#[test]
fn examples_find_relationships_beyond_a_full_page_of_close_matches() {
  let aliases = (0..60).map(|i| format!("authorName{i}:String ")).collect::<String>();
  let mut rt = runtime(&format!(
    "type Query{{ {aliases} person:Person book:Book }} type Book{{author:Person}} type Person{{name:String}}"
  ));
  let out = rt.execute(r#"query_examples("author name")[0].query"#).result.unwrap();
  assert_eq!(out, json!("{ book { author { name } } }"));
}

#[test]
fn examples_prefer_a_complete_chain_over_a_shorter_suffix() {
  let mut rt = runtime(
    "type Query{group:Team members:[Human!]} type Team{members:[Human!]}
 type Human{login:String profile:Profile} type Profile{city:String} type Marker{city:String}",
  );
  let out = rt
    .execute(r#"["group members login","group members profile city"].map(|s|query_examples(s)[0].query)"#)
    .result
    .unwrap();
  assert_eq!(
    out,
    json!([
      "{ group { members { login } } }",
      "{ group { members { profile { city } } } }"
    ])
  );
}

#[test]
fn examples_prefer_a_value_to_an_unfilled_object_on_equal_relationships() {
  let mut rt = runtime(
    "type Query{book:Book} type Book{chapter:Chapter}
 type Chapter{chapter:Paragraph} type Paragraph{chapter:Int}",
  );
  let out = rt
    .execute(r#"query_examples("chapter chapter")[0].query"#)
    .result
    .unwrap();
  assert_eq!(out, json!("{ book { chapter { chapter { chapter } } } }"));
}

#[test]
fn a_documented_member_keeps_its_input_owner_and_active_query_path() {
  let mut rt = runtime(
    r#"type Query{parts(spec:Part):Int places(rule:Place):Int
        mass("Density." n:Int):Int packs(mode:Style):Int old:Retired @deprecated
        test(legacy:Former @deprecated):Int}
    input Part{size:Int} input Place{"Elevation." size:Int}
    type Mutation{move(by:Position):Int} input Position{"Elevation." h:Int}
    enum Style{"Rarely." OLD @deprecated "Velvet." NEW} enum Retired{"Cotton." GONE} enum Former{"Paper." LABEL}"#,
  );
  let out = rt
    .execute(
      r#"
   ["elevation","density","velvet"].map(|w|{
     let hit=search_schema(w,#{kinds:["field"]})[0];
     let q=query_examples(w)[0];
     [q.coordinate==hit.coordinate,validate(q.query),q.query,slice_schema(w).contains(hit.coordinate.split(".")[1])]
   })
 "#,
    )
    .result
    .unwrap();
  assert_eq!(out[0][0], json!(true));
  assert!(
    out[0][2]
      .as_str()
      .unwrap()
      .replace(' ', "")
      .contains("places(rule:{size:"),
    "{out}"
  );
  assert!(out[1][2].as_str().unwrap().contains("mass(n:"));
  assert!(out[2][2].as_str().unwrap().contains("packs(mode: NEW)"));
  for item in out.as_array().unwrap() {
    assert_eq!(item[1], json!([]));
    assert_eq!(item[3], json!(true));
  }
  let out = rt
    .execute(
      r#"["rarely","cotton","paper"].map(|w|[slice_schema(w),query_examples(w),search_schema(w,#{kinds:["field"]})])"#,
    )
    .result
    .unwrap();
  assert_eq!(out, json!([["", [], []], ["", [], []], ["", [], []]]));
}

#[test]
fn unmatched_alternatives_do_not_hide_a_spelling_or_argument_clue() {
  let mut rt = runtime(r#"type Query{backgroundColor:String cost("Mileage." km:Int):Int}"#);
  let out = rt
    .execute(
      r#"
    ["colour","mileage"].map(|w|{
     let terms=[w,"nothere"];
     let key=search_schema(terms,#{kinds:["field"]})[0].coordinate;
     let q=query_examples(terms)[0];
     [key,q.query,slice_schema(terms).contains(key.split(".")[1])]
    })
 "#,
    )
    .result
    .unwrap();
  assert_eq!(
    out,
    json!([
      ["Query.backgroundColor", "{ backgroundColor }", true],
      ["Query.cost", "query($km_1: Int!) { cost(km: $km_1) }", true]
    ])
  );
}

#[test]
fn a_single_known_alternative_may_be_plural_or_part_of_a_field_name() {
  let mut rt = runtime("type Query{deliveryCosts:Int favoriteColours:[String] nextChild:Int}");
  let out = rt
    .execute(
      r#"["prices","price","colors","color","children"].map(|w|{
     let r=search_schema(w,#{kinds:["field"]})[0].coordinate;
     [r,query_examples(w)[0].coordinate==r,slice_schema(w).contains(r.split(".")[1])]
 })"#,
    )
    .result
    .unwrap();
  assert_eq!(
    out,
    json!([
      ["Query.deliveryCosts", true, true],
      ["Query.deliveryCosts", true, true],
      ["Query.favoriteColours", true, true],
      ["Query.favoriteColours", true, true],
      ["Query.nextChild", true, true]
    ])
  );
}

#[test]
fn plural_synonyms_can_identify_a_root_among_other_fields() {
  let mut rt = runtime("type Query{costs:[Int] cost:Int warehouse:Details} type Details{costs:[Int] runningCost:Int}");
  let out = rt.execute(r#"query_examples("prices")[0].query"#).result.unwrap();
  assert_eq!(out, json!("{ costs }"));
}

#[test]
fn short_aliases_only_infer_live_query_paths() {
  let mut rt = runtime(
    "type Query{invoice:Invoice hidden:Old @deprecated} type Invoice{itemQuantity:Int} type Old{alertDate:String}",
  );
  let out = rt
    .execute(r#"[query_examples("qty")[0].coordinate,slice_schema("notifications")]"#)
    .result
    .unwrap();
  assert_eq!(out, json!(["Invoice.itemQuantity", ""]));
}

#[test]
fn examples_bind_a_filter_and_select_a_leaf_on_the_same_relationship() {
  let mut rt = runtime(
    "type Query{store:Store products(tax:ID! where:Filter):[Product] detail:Product}
  type Store{seller(id:ID):Seller} type Seller{name:String}
  input Filter{inStock:Boolean} type Product{code:String}",
  );
  let out = rt
    .execute(
      r#"
    ["products inStock code",["products","code","inStock"],"seller id name"].map(|words|{
      let q=query_examples(words)[0];
      [q.coordinate,validate(q.query),q.query]
    })
 "#,
    )
    .result
    .unwrap();
  for i in 0..2 {
    let text = out[i][2].as_str().unwrap().replace(' ', "");
    assert_eq!(out[i][0], json!("Product.code"));
    assert_eq!(out[i][1], json!([]));
    assert!(
      text.contains("products(")
        && text.contains("tax:")
        && text.contains("where:{inStock:")
        && text.contains("){code}"),
      "{text}"
    );
  }
  assert_eq!(out[2][0], json!("Seller.name"));
  assert_eq!(out[2][1], json!([]));
  assert!(out[2][2].as_str().unwrap().contains("seller(id:"));
}

#[test]
fn a_predicate_distinguishes_homonymous_relationships() {
  let mut rt = runtime(
    "type Query{entries:[Entry] index:Index} type Index{entries(category:String):[Entry]}
   type Entry{summary:String}",
  );
  let out = rt
    .execute(r#"query_examples("entries category summary")[0].query"#)
    .result
    .unwrap();
  assert!(out.as_str().unwrap().contains("index { entries(category:"));
}

#[test]
fn a_filter_and_result_must_both_match_the_same_relation() {
  let mut rt = runtime(
    "type Query { records(scope:String):[A] page:Page }
 type Page { records(scope:String):[B] } type A {title:String} type B{ amount:Int }",
  );
  let out = rt
    .execute(r#"query_examples("records scope amount")[0].query"#)
    .result
    .unwrap();
  assert!(out.as_str().unwrap().contains("page { records(scope:"));
}

#[test]
fn short_collection_names_have_plural_prefixes() {
  let mut rt = runtime(
    "type Query{customers:[Customer] invoice:Invoice payments:[Payment] @deprecated} type Customer{id:ID} type Invoice{id:ID} type Payment{id:ID}",
  );
  let out = rt
    .execute(
      r#"[search_schema("custs",#{kinds:["field"]})[0].coordinate,
 query_examples("cuss")[0].coordinate, slice_schema("invs"),slice_schema("pays")]"#,
    )
    .result
    .unwrap();
  assert_eq!(out, json!(["Query.customers", "Query.customers", "", ""]));
}

#[test]
fn a_valid_link_can_follow_many_unrelated_owners_and_union_members() {
  let mut roots = String::new();
  let mut decoys = String::new();
  let mut names = String::new();
  for i in 0..60 {
    roots.push_str(&format!("d{i}:A{i} "));
    decoys.push_str(&format!("type A{i} {{ title:String related:Empty }} "));
    names.push_str(&format!("D{i}|"));
    decoys.push_str(&format!("type D{i} {{ other:Int }} "));
  }
  let mut rt = runtime(&format!(
    "type Query {{ {roots} chosen:Z }} type Empty {{ other:Int }} {decoys}
      type Z {{ related(region:String):Many }} union Many={names}PageConnection
      type PageConnection {{ entries:[A0] }}"
  ));
  let q = rt
    .execute(r#"query_examples("related region title")[0].query"#)
    .result
    .unwrap();
  let text = q.as_str().unwrap();
  assert!(
    text.contains("chosen { related(region:") && text.contains("... on PageConnection { entries { title"),
    "{text}"
  );
}

#[test]
fn shared_synonym_terms_can_offer_several_live_owners() {
  let mut rt = runtime(
    "type Query{ records:[Record] files:[File] } type Record{itemQuantity:Int} type File{stockQuantity:Int} type Mutation{adjustQuantity:Int}",
  );
  let out=rt.execute(r#"
    let fields=search_schema("qty",#{kinds:["field"]}).map(|h|h.coordinate);
    let s=slice_schema("qty");
    [fields.len(),fields.contains("Record.itemQuantity"),fields.contains("File.stockQuantity"),
     s.contains("itemQuantity"),s.contains("stockQuantity"),query_examples("qty").len(),search_schema("qty",#{limit:1}).len()]
 "#).result.unwrap();
  assert_eq!(out, json!([2, true, true, true, true, 2, 1]));
}

#[test]
fn drafts_can_use_live_edges_if_the_short_cut_is_missing_or_deprecated() {
  for extra in ["pageInfo:Info nodes:[Record] @deprecated", ""] {
    let mut rt = runtime(&format!(
      "type Query{{ entries(scope:String):RecordConnection }}
      type Info{{hasNextPage:Boolean}} type RecordConnection{{ {extra} edges:[Edge] }}
      type Edge{{ node:Record }} type Record{{title:String}}"
    ));
    let out = rt
      .execute(r#"query_examples("entries scope title")[0].query"#)
      .result
      .unwrap();
    let query = out.as_str().unwrap();
    assert!(
      query.contains("entries(scope:") && query.contains("edges { node { title"),
      "{query}"
    );
  }
}

#[test]
fn bind_filters_to_the_named_step_through_pagination() {
  let mut rt = runtime(
    "type Query{ orders(since:Int):[Order] archive:Order }
     type Order{ entries(scope:String):EntryConnection } type Info{hasNextPage:Boolean}
     type EntryConnection{pageInfo:Info nodes:[Entry]} type Entry{sku:String}",
  );
  for (terms, path) in [
    ("orders entries scope sku", "orders { entries(scope:"),
    ("orders entries sku scope", "orders { entries(scope:"),
    ("orders since entries sku", "orders(since:"),
    ("orders entries sku since", "orders(since:"),
  ] {
    let out = rt
      .execute(&format!(r#"query_examples("{terms}")[0].query"#))
      .result
      .unwrap();
    let query = out.as_str().unwrap();
    assert!(
      query.contains(path) && query.contains("nodes { sku"),
      "{terms}: {query}"
    );
  }
}

#[test]
fn documented_inputs_beat_speculative_aliases_and_whole_names_beat_parts() {
  let mut rt = runtime(
    r#"type Query{a:A b:B lookup(q:Filter):String }
      input Filter{"Use a deadline." target:Int}
      type A{firstDue:Int accessToken:String} type B{secondDue:Int permissions:[String]}"#,
  );
  let r = rt
    .execute(
      r#"[
     query_examples("deadline")[0].query,
     query_examples(["deadline","unknown"])[0].coordinate,
     slice_schema("deadline").contains("target"),
     search_schema("privilege",#{kinds:["field"]})[0].coordinate
   ]"#,
    )
    .result
    .unwrap();
  assert!(r[0].as_str().unwrap().contains("target:"), "{r}");
  assert_eq!(r[1], "Query.lookup");
  assert_eq!(r[2], true);
  assert_eq!(r[3], "B.permissions");
}

#[test]
fn choose_an_abstract_branch_that_accepts_the_filter() {
  let mut rt = runtime(
    "type Query{ elsewhere:Other pages:[Page] } union Page = Home | Store
   type Other{sections(visible:Boolean):[Section]}
   type Home{ sections: [Section] } type Store{ sections(options:Options):[Section] }
   type Section{title:String} input Options{visible:Boolean}",
  );
  let out = rt
    .execute(r#"query_examples("pages sections visible title")[0].query"#)
    .result
    .unwrap();
  let text = out.as_str().unwrap();
  assert!(
    text.contains("... on Store") && text.contains("visible:") && text.contains("title"),
    "{text}"
  );
}

#[test]
fn examples_can_select_siblings_alongside_a_filter() {
  let mut rt = runtime(
    "type Query{ orders(since:Int):[Order] } type Order{code:String total(currency:String!):Int deleted:Int @deprecated}",
  );
  let r = rt
    .execute(r#"query_examples("orders since code total")[0]"#)
    .result
    .unwrap();
  let text = r["query"].as_str().unwrap();
  assert_eq!(r["coordinate"], "Order.code");
  assert!(
    text.contains("orders(since:") && text.contains("code total(currency:"),
    "{r}"
  );
  let trailing = rt
    .execute(r#"query_examples("orders code total since")[0]"#)
    .result
    .unwrap();
  assert_eq!(r, trailing);
  let r = rt.execute(r#"query_examples("orders code deleted")"#).result.unwrap();
  assert!(!r.to_string().contains("deleted"), "{r}");
}

#[test]
fn suggest_both_readings_of_a_field_that_can_also_be_a_filter() {
  let mut rt =
    runtime("type Query { orders(state:String):[Order] } type Order{state:String total:Int sku:String stock:Int}");
  for phrase in [
    "orders state total",
    "orders total state",
    "orders state total sku stock",
  ] {
    let r = rt.execute(&format!(r#"query_examples("{phrase}")"#)).result.unwrap();
    let drafts = r.as_array().unwrap();
    assert!(drafts[0]["query"].as_str().unwrap().contains("orders(state:"), "{r}");
    assert!(
      drafts[1]["query"].as_str().unwrap().contains("orders { state total"),
      "{r}"
    );
    assert_ne!(r[0]["coordinate"], r[1]["coordinate"]);
  }
}

#[test]
fn preserve_the_named_filter_occurrence_and_schema_case_in_nested_examples() {
  let mut rt =
    runtime("type Query{teams:[Team]} type Team{children(region:String):[Team] title:String displayName:String}");
  for (phrase, path) in [
    (
      "teams children region children title DISPLAYNAME",
      "children(region: $region_1) { children { title displayName",
    ),
    (
      "teams children children region title DISPLAYNAME",
      "children { children(region: $region_1) { title displayName",
    ),
  ] {
    let r = rt
      .execute(&format!(r#"query_examples("{phrase}")[0].query"#))
      .result
      .unwrap();
    assert!(r.as_str().unwrap().contains(path), "{r}");
  }
}

#[test]
fn repeated_terms_can_describe_a_recursive_path_and_exact_filter_case_wins() {
  let mut rt = runtime("type Query{events(ID:ID,id:String):[Event]} type Event{children:[Event] title:String}");
  let r = rt
    .execute(
      r#"[query_examples(["events","children","children","title"])[0].query,
    query_examples("events id title")[0].query,query_examples("events ID title")[0].query]"#,
    )
    .result
    .unwrap();
  for (i, path) in [
    "events { children { children { title",
    "events(id: $id_1)",
    "events(ID: $ID_1)",
  ]
  .iter()
  .enumerate()
  {
    assert!(r[i].as_str().unwrap().contains(path), "{r}");
  }
}

#[test]
fn draft_two_filters_on_one_input_or_different_relationships() {
  let mut rt = runtime(
    "type Query{ shops(region:String): [Shop] } type Shop{ orders(since:Int, where:Filter):[Order] } input Filter{paid:Boolean state:String} type Order{code:String}",
  );
  for (phrase, a, b) in [
    ("orders paid state code", "where: {paid:", "state:"),
    ("orders since paid code", "since:", "where: {paid:"),
    (
      "shops region orders state code",
      "shops(region:",
      "orders(where: {state:",
    ),
  ] {
    let q = rt
      .execute(&format!(r#"query_examples("{phrase}")[0].query"#))
      .result
      .unwrap();
    let text = q.as_str().unwrap().replace(' ', "");
    assert!(
      text.contains(&a.replace(' ', "")) && text.contains(&b.replace(' ', "")) && text.contains("{code}"),
      "{phrase} {text}"
    );
  }
}

#[test]
fn mixed_output_and_input_clues_can_use_two_filters() {
  let mut rt = runtime(
    "type Query {orders(since:Int, filter:Filter):[Order]} input Filter{paid:Boolean} type Order{sku:String units:Int}",
  );
  let r = rt
    .execute(r#"query_examples("orders paid since sku units")[0].query"#)
    .result
    .unwrap();
  let q = r.as_str().unwrap();
  assert!(
    q.contains("paid:") && q.contains("since:") && q.contains("sku units"),
    "{q}"
  );
}

#[test]
fn a_parent_filter_can_complete_a_different_branch_of_a_union() {
  let mut rt = runtime(
    "type Query{areas(zone:String):[Area]} union Area=Basic|Full
   type Basic{events(zone:String):[Event]} type Full{events(kind:String):[Event]} type Event{title:String}",
  );
  for terms in ["areas zone events kind title", "areas events kind zone title"] {
    let r = rt
      .execute(&format!(r#"query_examples("{terms}")[0].query"#))
      .result
      .unwrap();
    let q = r.as_str().unwrap();
    assert!(
      q.contains("areas(zone:") && q.contains("... on Full") && q.contains("events(kind:") && q.contains("{ title }"),
      "{q}"
    );
  }
}

#[test]
fn a_nested_input_on_the_named_step_beats_a_later_argument() {
  let mut rt = runtime(
    "type Query{areas(by:AreaWhere):[Area]} input AreaWhere{zone:String kind:String}
    type Area{events(zone:String kind:String):[Event]} type Event{title:String}",
  );
  for term in ["zone", "kind"] {
    let r = rt
      .execute(&format!(r#"query_examples("areas zone events {term} title")[0].query"#))
      .result
      .unwrap();
    let q = r.as_str().unwrap();
    assert!(
      q.contains("areas(by: {zone:") && q.contains(&format!("events({term}:")),
      "{q}"
    );
  }
}

#[test]
fn a_trailing_pair_can_refer_to_more_than_one_step() {
  let mut rt = runtime(
    "type Query {shops(region:String): [Shop]} type Shop {entries(limit:Int, filter: Filter):[Entry]}
       input Filter {region:String} type Entry { title:String }",
  );
  for phrase in ["shops entries title region limit", "shops entries limit region title"] {
    let r = rt
      .execute(&format!(r#"query_examples("{phrase}")[0].query"#))
      .result
      .unwrap();
    let q = r.as_str().unwrap();
    assert!(
      q.contains("shops(region:") && q.contains("entries(limit:") && !q.contains("filter:"),
      "{q}"
    );
  }
}

#[test]
fn ordinary_connectors_do_not_become_unrequested_filters() {
  let mut rt = runtime(
    "type Query{orders(where:Filter):[Order]} type Order{code:String total:Int show:String}
      input Filter{status:String and:Filter country:Country} enum Country{BY US}",
  );
  for phrase in [
    "orders by status code",
    "orders code and total",
    "show code and total for orders with status set",
    "code and total for orders",
    "orders show total",
  ] {
    let r = rt
      .execute(&format!(r#"query_examples("{phrase}")[0].query"#))
      .result
      .unwrap();
    let text = r.as_str().unwrap();
    assert!(
      !text.contains("country:") && !text.contains("and:") && text.contains("orders"),
      "{phrase} {text}"
    );
    for name in ["code", "total", "status", "show"] {
      if name == "show" && phrase.starts_with("show") {
        continue;
      }
      if phrase.contains(name) {
        assert!(text.contains(name), "{phrase} {text}");
      }
    }
  }
}

#[test]
fn keep_conjunctions_that_name_input_members_or_explicit_outputs() {
  let mut rt = runtime(
    "type Query{orders(where:Filter):[Order]} type Order{by:String code:String total:Int} input Filter{and:Filter}",
  );
  let r = rt
    .execute(
      r#"[query_examples("orders and code total")[0].query,
   query_examples("orders by and code")[0].query]"#,
    )
    .result
    .unwrap();
  assert!(r[0].as_str().unwrap().contains("and:"), "{r}");
  assert!(r[1].as_str().unwrap().contains("by code"), "{r}");
}

#[test]
fn spaces_can_separate_the_words_of_camel_case_names() {
  let mut rt =
    runtime("type Query{recentOrders(afterDate:String):[Order]} type Order{referenceCode:String taxTotal:Int}");
  for phrase in [
    "recent orders after date reference code tax total",
    "show reference code and tax total for recent orders with after date set",
  ] {
    let r = rt
      .execute(&format!(r#"query_examples("{phrase}")[0].query"#))
      .result
      .unwrap();
    let q = r.as_str().unwrap();
    assert!(
      q.contains("recentOrders(afterDate:") && q.contains("referenceCode taxTotal"),
      "{q}"
    );
  }
}

#[test]
fn connectives_can_belong_to_a_declared_name() {
  let mut rt =
    runtime("type Query{logsForRun(runId:ID):[LogEntry]} type LogEntry{editedByUser:String serviceName:String}");
  for text in [
    "logs for run run id edited by user service name",
    "show edited by user and service name for logs for run with run id set",
  ] {
    let r = rt
      .execute(&format!(r#"query_examples("{text}")[0].query"#))
      .result
      .unwrap();
    let q = r.as_str().unwrap();
    assert!(
      q.contains("logsForRun(runId:") && q.contains("editedByUser serviceName"),
      "{q}"
    );
  }
}

#[test]
fn joining_split_names_keeps_explicit_siblings_and_checks_their_owner() {
  let mut rt = runtime(
    "type Query{orders(metric:Metric):[Order] items:[Item] show:Int} enum Metric{ID_CODE ID_AND_CODE} type Order{id:ID code:String taxTotal:Int} type Item{tax_total:Int}",
  );
  let r=rt.execute(r#"["Show id And code And tax total for orders","orders id, code, tax total",["orders","id","code","tax total"]].map(|p|query_examples(p)[0].query)"#).result.unwrap();
  for q in r.as_array().unwrap() {
    assert_eq!(q, "{ orders { id code taxTotal } }");
  }
}

#[test]
fn names_that_look_like_prose_can_still_be_selected() {
  let mut rt = runtime(
    "type Query{get:[Record] getEntries:[Record] entries:[Record]} type Record{show:String and:String code:String total:Int}",
  );
  let r = rt
    .execute(r#"["get show and code","get and code","get entries code and total"].map(|p|query_examples(p)[0].query)"#)
    .result
    .unwrap();
  assert_eq!(
    r,
    json!([
      "{ get { show code } }",
      "{ get { and code } }",
      "{ getEntries { code total } }"
    ])
  );
}

#[test]
fn omitting_a_requested_optional_filter_cannot_silently_expand_a_read() {
  let mut rt =
    runtime("type Query{orders(where:Filter):[Order]} input Filter{status:String age:Int} type Order{code:String}");
  let r = rt
    .execute(
      r#"
   let q=query_examples("orders status age code")[0].query;
   [validate_request(#{query:q,variables:#{status_1:"OPEN",age_2:20}}),
    validate_request(#{query:q,variables:#{status_1:"OPEN"}}).is_empty(),
    validate_request(#{query:q,variables:#{status_1:(),age_2:20}}).is_empty()]
 "#,
    )
    .result
    .unwrap();
  assert_eq!(r, json!([[], false, false]));
}

#[test]
fn a_missing_hyphen_can_identify_one_owner_through_description_text() {
  let mut rt = runtime(
    r#"
    type Query { "List one-hour dishes." recipes: [Recipe]
      "Instant updates are real-time." events: String
      "See https://example.org/fresh-start" links:String }
    type Recipe { "Used in real-time estimates." minutes:Int }
    type Mutation { "Trigger a one-hour update." push:String }"#,
  );
  let r = rt
    .execute(
      r#"[
     search_schema("onehour").map(|f|f.coordinate), query_examples("onehour")[0].coordinate,
     slice_schema("onehour"),slice_schema("realtime"),slice_schema("freshstart"),
     search_schema("onehour",#{on:"Recipe"}).len()
  ]"#,
    )
    .result
    .unwrap();
  assert_eq!(r[0], json!(["Query.recipes"]));
  assert_eq!(r[1], "Query.recipes");
  assert!(r[2].as_str().unwrap().contains("recipes"));
  assert_eq!(r[3], "");
  assert_eq!(r[4], "");
  assert_eq!(r[5], 0);
}

#[test]
fn join_exact_coordinates_on_one_read_path() {
  let mut rt = runtime(
    "type Query { order(id: ID!): Order orders: OrderConnection }
     type OrderConnection { nodes: [Order] }
     type Order { code: String buyer: Buyer parent: Order }
     type Buyer { name: String code: Int }",
  );
  let out = rt
    .execute(
      r#"[
    query_examples(["Query.orders", "Order.buyer", "Buyer.name","Buyer.code"])[0],
    query_examples(["Buyer.code","Order.code","Query.order","Order.buyer"])[0],
    query_examples(["Query.order","Order.parent","Order.code"])[0]
  ]"#,
    )
    .result
    .unwrap();
  for (i, fragment) in [
    "orders { nodes { buyer { name code } } }",
    "code buyer { code }",
    "parent { code }",
  ]
  .iter()
  .enumerate()
  {
    assert!(out[i]["query"].as_str().unwrap().contains(fragment), "{out}");
  }
  assert_eq!(out[0]["coordinate"], "Buyer.name");
}

#[test]
fn exact_lists_keep_owner_spelling_and_independent_roots() {
  let mut rt = runtime(
    "type Query { us: Store eu: Store }
     type Store { code: ID name: String @deprecated }",
  );
  let out = rt
    .execute(
      r#"[
    query_examples(["Query.us","Query.eu","Store.code"]).map(|v|v.coordinate),
    query_examples(["Query.eu","Store.name","Store.Code","Other.code"]).map(|v|v.coordinate)
  ]"#,
    )
    .result
    .unwrap();
  assert_eq!(out, json!([["Query.us", "Query.eu", "Store.code"], ["Query.eu"]]));
}

#[test]
fn explicit_steps_precede_connection_shortcuts() {
  let mut rt = runtime(
    "type Query{things: ThingConnection}
    type ThingConnection{edges:[Edge] nodes:[Thing]} type Edge{node:Thing} type Thing{amount:Float}",
  );
  let out = rt
    .execute(
      r#"[
    ["Query.things","Thing.amount"],
    ["ThingConnection.nodes","Query.things","Thing.amount"],
    ["Edge.node","Query.things","ThingConnection.edges","Thing.amount"]
  ].map(|terms|query_examples(terms))"#,
    )
    .result
    .unwrap();
  for (i, path) in ["nodes { amount }", "nodes { amount }", "edges { node { amount } }"]
    .iter()
    .enumerate()
  {
    assert_eq!(out[i].as_array().unwrap().len(), 1, "{out}");
    assert!(out[i][0]["query"].as_str().unwrap().contains(path), "{out}");
  }
}

#[test]
fn short_filter_names_need_a_field_and_an_exact_spelling() {
  let mut rt = runtime(
    "type Query{ orders(q:String,id:ID):[Order] count(where:Range):Int } input Range{ gt:Int } type Order{id:ID}",
  );
  let out=rt.execute(r#"["orders q","q orders",["orders","q"],"count gt","orders Q","orders id","id"].map(|p|query_examples(p).map(|r|r.query))"#).result.unwrap();
  for i in 0..3 {
    assert!(out[i].to_string().contains("orders(q: $q_1)"), "{out}");
  }
  assert!(out[3].to_string().contains("gt: $gt_1"), "{out}");
  assert!(!out[4].to_string().contains("orders(q:"), "{out}");
  assert!(out[5][0].as_str().unwrap().contains("orders { id }"), "{out}");
  assert!(out[5].to_string().contains("orders(id:"), "{out}");
  assert!(!out[6].to_string().contains("orders(id:"), "{out}");
}

#[test]
fn personal_clues_can_find_the_current_user_without_hiding_a_literal() {
  let mut r = runtime("type Query{mine:String viewer(id:ID!):Profile currentUser:Profile} type Profile{login:String}");
  let out=r.execute(r#"["me","my","mine","whoami"].map(|w|[search_schema(w,#{kinds:["field"], limit:1})[0].coordinate,query_examples(w)[0].coordinate])"#).result.unwrap();
  for (i, key) in [
    "Query.currentUser",
    "Query.currentUser",
    "Query.mine",
    "Query.currentUser",
  ]
  .iter()
  .enumerate()
  {
    assert_eq!(out[i], json!([key, key]), "{out}");
  }
}

#[test]
fn personal_keywords_do_not_hide_enum_choices_or_infer_media_players() {
  let mut rt = runtime("type Query{enum:Pronoun currentUser:Person} type Person{name:String} enum Pronoun{MY ME}");
  let out=rt.execute(r#"[search_schema("me",#{kinds:["field"]})[0].coordinate,search_schema("ME",#{kinds:["enum_value"]})[0].coordinate]"#).result.unwrap();
  assert_eq!(out, json!(["Query.currentUser", "Pronoun.ME"]));
  let mut media = runtime("type Query{viewer:Screen} type Screen{ resolution:Int }");
  assert_eq!(media.execute(r#"query_examples("me")"#).result.unwrap(), json!([]));
}

#[test]
fn prefer_exact_personal_names_and_skip_unrelated_viewers() {
  let mut rt = runtime(
    "type Query { currentUser: User candidate: Viewer } type Viewer { ME: String } type User { login: String }",
  );
  for word in ["Viewer", "ME"] {
    let value = rt.execute(&format!(r#"slice_schema("{word}")"#)).result.unwrap();
    assert!(value.as_str().unwrap().contains("candidate:"), "{value}");
  }
  let mut rt = runtime(r#"type Query { "User uploads" viewer: UserActivity } type UserActivity { count: Int }"#);
  assert_eq!(rt.execute(r#"query_examples("me")"#).result.unwrap(), json!([]));
}

#[test]
fn recognize_common_shortened_names_after_a_miss() {
  let mut r =
    runtime("type Query{ details:Details } type Details{ environment:String num:Int position:String @deprecated }");
  let out = r
    .execute(
      r#"
   ["env","number","pos"].map(|w|[search_schema(w,#{kinds:["field"]}).map(|f|f.coordinate),
      slice_schema(w),query_examples(w).map(|e|e.coordinate)])
 "#,
    )
    .result
    .unwrap();
  for (i, key) in ["environment", "num"].iter().enumerate() {
    assert_eq!(out[i][0][0], format!("Details.{key}"));
    assert!(out[i][1].as_str().unwrap().contains(&format!("{key}:")));
    assert_eq!(out[i][2][0], format!("Details.{key}"));
  }
  assert_eq!(out[2][2], json!([]));
}

#[test]
fn a_plural_clue_can_name_the_records_in_a_list_of_labels() {
  let mut rt = runtime(
    r#"type Query { pendingParcels: Int account: Account zones: [String] }
      type Account { "Names of parcels on this account." parcelNames: [String]
        "Names of zones." zoneNames: [String] }"#,
  );
  let result = rt
    .execute(
      r#"[
    search_schema("parcels", #{kinds:["field"], limit:1})[0].coordinate,
    query_examples("parcels")[0].coordinate,
    search_schema("zones", #{kinds:["field"], limit:1})[0].coordinate
  ]"#,
    )
    .result
    .unwrap();
  assert_eq!(
    result,
    json!(["Account.parcelNames", "Account.parcelNames", "Query.zones"])
  );
}

#[test]
fn mix_exact_owners_with_named_fields_and_filters() {
  let mut r = runtime(
    "type Query{us:Shop eu:Store} type Shop{orders:[Order]} type Store{orders(status:String):[Order]} type Order{total:Int code:String}",
  );
  let out = r
    .execute(
      r#"[
    query_examples(["Store.orders", "status total code"])[0],
    query_examples(["eu", "Store.orders", "code"])[0],
    query_examples(["eu orders", "Order.total"])[0],
    query_examples(["Store.orders", "status"])[0]
 ]"#,
    )
    .result
    .unwrap();
  for i in 0..4 {
    let query = out[i]["query"].as_str().unwrap();
    assert!(query.contains("eu { orders"), "{query}");
    if i == 0 || i == 3 {
      assert!(query.contains("status: $status"), "{query}");
    }
  }
  assert_eq!(out[0]["coordinate"], "Order.total");
  assert!(out[0]["query"].as_str().unwrap().contains("total code"));
}

#[test]
fn partial_matches_never_replace_an_explicit_owner() {
  let mut rt = runtime("type Query{dept:Dept products:[Record]} type Dept{total:Int} type Record{code:String}");
  let out = rt
    .execute(
      r#"[query_examples(["Dept.total","products code"])[0].coordinate,
   query_examples(["Query.dept","Record.Code","products code"])[0].coordinate]"#,
    )
    .result
    .unwrap();
  assert_eq!(out, json!(["Dept.total", "Query.dept"]));
}

#[test]
fn interface_fields_cover_every_result_and_short_filters_preserve_case() {
  let mut rt = runtime(
    "type Query{records(q:String):[Record]} interface Record{title:String} type Story implements Record{title:String} type Video implements Record{title:String}",
  );
  let output = rt
    .execute(
      r#"[
    query_examples(["Query.records","title"])[0],
    query_examples(["Query.records","Q title"]),
    query_examples(["Query.records","q title"])[0],
    query_examples("records title")==query_examples(["records title","Story.Title"])
 ]"#,
    )
    .result
    .unwrap();
  assert_eq!(output[0]["coordinate"], "Record.title");
  assert_eq!(output[0]["query"], "{ records { title } }");
  assert!(!output[1].to_string().contains("q: $"), "{output}");
  assert!(output[2]["query"].as_str().unwrap().contains("q: $"));
  assert_eq!(output[3], true);
}

#[test]
fn explicit_field_clues_keep_only_the_two_supported_readings() {
  let mut rt = runtime(
    "type Query{shops(id:ID):[Shop] product:Product} type Shop{id:ID name:String} type Product{id:ID name:String}",
  );
  let out = rt
    .execute(r#"query_examples(["Query.shops", "name id"]).map(|e|e.query)"#)
    .result
    .unwrap();
  assert_eq!(out.as_array().unwrap().len(), 2, "{out}");
  assert!(out[0].as_str().unwrap().contains("shops { id name }"), "{out}");
  assert!(out[1].as_str().unwrap().contains("shops(id: $id_1) { name }"), "{out}");
}

#[test]
fn batches_include_fields_suggested_by_an_individual_filter() {
  let mut rt = runtime(
    "type Query{bills(filter: Filter): [Bill] contact: String} input Filter{region: Region} enum Region{WEST EAST} type Bill{id:ID}",
  );
  let out = rt
    .execute(
      r#"let o=#{kinds:["field"]}; [
  search_schema("WEST", o)[0].coordinate,
  search_schema(["contact","WEST"],o).map(|h|h.coordinate).contains("Query.bills"),
  search_schema(["contact","WEST"],#{on:"Query"}).map(|h|h.coordinate)
 ]"#,
    )
    .result
    .unwrap();
  assert_eq!(out, json!(["Query.bills", true, ["Query.contact"]]));
}

#[test]
fn an_explicit_filter_can_follow_the_requested_output() {
  let mut rt = runtime("type Query{vessels(flag:String,port:String):[Vessel]} type Vessel{port:String flag:String}");
  let r=rt.execute(r#"["vessels port by flag", "vessels with flag set show port", ["Query.vessels","Vessel.port","by flag"], "vessels by flag port", "vessels port, flag"].map(|p| query_examples(p)[0].query)"#).result.unwrap();
  for i in 0..4 {
    assert_eq!(
      r[i], "query($flag_1: String!) { vessels(flag: $flag_1) { port } }",
      "{r}"
    );
  }
  assert_eq!(r[4], "{ vessels { port flag } }");
}
