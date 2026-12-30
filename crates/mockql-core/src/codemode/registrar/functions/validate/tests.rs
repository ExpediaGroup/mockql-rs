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

use super::definition::{draft_query, validate};
use crate::{codemode::MAX_RESPONSE_BYTES, to_schema_with_mock_directive};

#[test]
fn compact_validation_locates_independent_input_errors_together() {
  let schema =
    to_schema_with_mock_directive("type Query { f(in: In!, ids: [ID!]): Int } input In { a: Int! }").unwrap();
  let messages = validate(&schema, "query($x:Int,$y:ID){\n f(in:{a:$x},\n ids:[$y])}").unwrap_err();
  assert_eq!(messages.len(), 2);
  assert!(messages[0].starts_with("2:10 Variable $x"), "{messages:?}");
  assert!(messages[1].starts_with("3:7 Variable $y"), "{messages:?}");
}

#[test]
fn validates_nested_variable_types_defaults_and_unique_input_keys_without_one_of() {
  let schema = to_schema_with_mock_directive(
    "input Range { start: Int!, end: Int! = 10, ids: [ID!] } type Query { find(ranges: [Range!]): String }",
  )
  .unwrap();
  for (source, cause) in [
    ("{find(ranges:[{start:1,start:2}])}", "Range.start"),
    ("query($n:Int){find(ranges:[{start:$n}])}", "expected Int!"),
    ("query($n:Int=null){find(ranges:{start:$n})}", "expected Int!"),
    ("query($ids:[ID]){find(ranges:{start:1,ids:$ids})}", "expected [ID!]"),
    ("query($i:ID){find(ranges:{start:1,ids:[$i]})}", "expected ID!"),
  ] {
    let error = validate(&schema, source).unwrap_err().join("\n");
    assert!(error.contains(cause), "{error}");
  }
  validate(
    &schema,
    "query($n:Int=1,$end:Int,$i:ID!){find(ranges:[{start:$n,end:$end,ids:[$i]}])}",
  )
  .unwrap();
}

#[test]
fn validates_keys_and_variables_in_custom_scalar_literals() {
  let schema =
    to_schema_with_mock_directive("scalar JSON type Query { run(meta: JSON, batch: [JSON!]): ID member(id: ID!): ID }")
      .unwrap();
  for source in [
    "{ run(meta: {a:1, a:2}) }",
    "{ run(meta: [{items:[{a:1, a:2}]}]) }",
    "query($m:JSON={a:1, a:2}) { run(meta:$m) }",
  ] {
    assert!(validate(&schema, source).unwrap_err()[0].contains("Duplicate input field `a`"));
  }
  validate(&schema, "query($v:JSON) { run(batch:[[$v]]) }").unwrap();
  assert!(validate(&schema, "query($v:JSON) { run(batch:[$v]) }").is_err());
  assert!(validate(&schema, "query($v:[JSON]) { run(meta:[$v]) }").is_err());
  let error = draft_query(&schema, "{ run(meta:{id:$id}) member }", MAX_RESPONSE_BYTES).unwrap_err();
  assert!(error.contains("variable `$id` is not defined"), "{error}");
  draft_query(
    &schema,
    "query($id:ID!) { run(meta:{items:[{id:$id}]}) member }",
    MAX_RESPONSE_BYTES,
  )
  .unwrap();
}

#[test]
fn suggests_distinct_aliases_for_conflicting_fields_even_inside_fragments() {
  let schema = to_schema_with_mock_directive(
    "type Query { pet: Pet n(i: Int): Int m: Int } union Pet = Dog | Cat
     type Dog { owner: Person } type Cat { age: Int } type Person { id: ID! }",
  )
  .unwrap();
  for (source, fixed) in [
    (
      "{pet{... on Dog{owner{id}} ... on Cat{owner: __typename}}}",
      "{pet{... on Dog{owner{id}} ... on Cat{kind: __typename}}}",
    ),
    ("{n(i:1) n(i:2)}", "{n(i:1) other: n(i:2)}"),
    ("{n n:m}", "{n other:m}"),
  ] {
    let errors = validate(&schema, source).unwrap_err();
    assert!(
      errors[0].starts_with("1:") && errors[0].contains("distinct aliases"),
      "{errors:?}"
    );
    validate(&schema, fixed).unwrap();
  }
  assert!(!validate(&schema, "{unknown}").unwrap_err()[0].contains("aliases"));
}

#[test]
fn reports_invalid_children_without_a_spurious_empty_parent() {
  let schema = to_schema_with_mock_directive("type Query { child: Child } type Child { id: ID! }").unwrap();
  for (source, cause) in [("{child{missing}}", "missing"), ("{child{id{foo}}}", "scalar")] {
    let error = validate(&schema, source).unwrap_err().join("\n");
    assert!(
      error.contains(cause) && !error.contains("must have a subselection"),
      "{error}"
    );
  }
  assert!(
    validate(&schema, "{child}")
      .unwrap_err()
      .join("\n")
      .contains("must have a subselection")
  );
}

#[test]
fn validates_one_of_inside_lists_input_objects_and_defaults() {
  let schema = to_schema_with_mock_directive(
    "input Choice @oneOf { id: ID name: String } input Filter { choices: [Choice!] }
    directive @pick(by: Choice!) on FIELD | QUERY | INLINE_FRAGMENT | FRAGMENT_DEFINITION
    type Query { find(by: Filter): String }",
  )
  .unwrap();
  for op in [
    "{find(by:{choices:[{}]})}",
    "{find(by:{choices:{id:1,name:\"x\"}})}",
    "query($id: ID){find(by:{choices:[{id:$id}]})}",
    "query($f: Filter = {choices:[{id:null}]}){find(by:$f)}",
    "query Test @pick(by:{}) { find }",
    "{find @pick(by:{id:null})}",
    "{... on Query @pick(by:{name:\"a\",id:1}){find}}",
    "query A($n: ID!){...F} query B($n: ID){...F} fragment F on Query @pick(by:{id:$n}) {find}",
  ] {
    assert!(validate(&schema, op).unwrap_err().join("\n").contains("@oneOf"), "{op}");
  }
  validate(&schema, "query($id: ID!){find(by:{choices:[{id:$id},{name:\"x\"}]})}").unwrap();
  validate(&schema, "{find(by:null)}").unwrap();
}

#[test]
fn drafts_required_arguments_and_preserves_branches_and_literals() {
  let schema = to_schema_with_mock_directive(
    r#"schema { query: Catalog }
       type Catalog { products(filter: Filter!, ids: [ID!]!, first: Int, locale: String! = "en"): [Item] }
       input Filter { n: Int! }
       type Item { id: ID! title: String reviews(first: Int): [Review!]! }
       type Review { rating: Int }"#,
  )
  .unwrap();
  let mut mode = crate::codemode::ScriptRuntime::new(schema);
  let value = mode
    .execute(
      r#"
        let q = draft_query("{ products(first:4) { id title reviews(first:3) { rating } } }");
        [q, validate_request(#{query: q, variables: #{filter: #{n:2}, ids:["a"]}}), draft_query(q)]
      "#,
    )
    .result
    .unwrap();
  assert_eq!(
    value[0],
    concat!(
      "query($filter: Filter!, $ids: [ID!]!) { products(first: 4, filter: $filter, ids: $ids) ",
      "{ id title reviews(first: 3) { rating } } }"
    )
  );
  assert_eq!(value[1], serde_json::json!([]));
  assert_eq!(value[0], value[2]);
}

#[test]
fn drafts_allocate_independent_variables_and_complete_fragments_once() {
  let schema = to_schema_with_mock_directive(
    "type Query { node(id:ID!): Result } union Result = Item | Other
     type Item { related(id:ID!): Item } type Other { id: ID! }",
  )
  .unwrap();
  let query = draft_query(
    &schema,
    "query Read($id:ID!){ a:node(id:$id) { ...F } b:node { ...F } c:node }
     fragment F on Result { ... on Item { related } }",
    MAX_RESPONSE_BYTES,
  )
  .unwrap();
  let doc = validate(&schema, &query).unwrap();
  let op = doc.operations.get(Some("Read")).unwrap();
  assert_eq!(op.variables.len(), 4, "{query}");
  assert_eq!(query.matches("__typename").count(), 2, "{query}");
  assert!(query.contains("a: node(id: $id)"), "{query}");
}

#[test]
fn drafts_refuse_other_operations_and_do_not_hide_invalid_queries() {
  let schema = to_schema_with_mock_directive(
    "type Query { pick(id:ID!, by:Choice): Int }
     input Choice @oneOf { id: ID name: String }
     type Mutation { erase: Int } type Subscription { events: Int }",
  )
  .unwrap();
  for src in [
    "mutation { erase }",
    "subscription { events }",
    "query A {pick} query B {pick}",
    "{ wrong }",
    "{ pick(id:null) }",
    "{pick(by:{})}",
    "{pick(by:{id:$id})}",
    "{pick(by:{id:$ id})}",
    "{pick(id:1, id:2)}",
    "query { ...F } fragment F on Query { ...F }",
  ] {
    assert!(draft_query(&schema, src, MAX_RESPONSE_BYTES).is_err(), "{src}");
  }
}

#[test]
fn draft_errors_point_into_the_supplied_query_and_fragments() {
  let schema = to_schema_with_mock_directive(
    "type Query { search(id:ID!, by:Choice): Item } type Item { id:ID } input Choice @oneOf { id:ID }",
  )
  .unwrap();
  for (source, location) in [
    (
      "{\n ...F\n}\nfragment F on Query {\n search(\n  extra: true)\n}",
      "6:3 ",
    ),
    ("{\n search(\n  by: {id: null}\n )\n}", "3:7 "),
  ] {
    let error = draft_query(&schema, source, MAX_RESPONSE_BYTES).unwrap_err();
    assert!(error.starts_with(location), "{error}");
  }
}

#[test]
fn repeated_wide_fields_cannot_expand_a_draft_beyond_the_response_limit() {
  let args = (0..64).map(|i| format!("key{i}: ID!")).collect::<Vec<_>>().join(" ");
  let fields = (0..64).map(|i| format!("k{i}: wide")).collect::<Vec<_>>().join(" ");
  let schema = to_schema_with_mock_directive(&format!("type Query {{ wide({args}): Int }}")).unwrap();
  let error = draft_query(&schema, &format!("{{ {fields} }}"), MAX_RESPONSE_BYTES).unwrap_err();
  assert!(error.contains("response limit"));
}

#[test]
fn drafting_respects_the_space_left_for_this_example() {
  let schema = to_schema_with_mock_directive("type Query{lookup(key:ID!,other:Int!):Int}").unwrap();
  let source = "{lookup(other:4)}";
  let query = draft_query(&schema, source, MAX_RESPONSE_BYTES).unwrap();
  assert_eq!(draft_query(&schema, source, query.len()).unwrap(), query);
  assert!(
    draft_query(&schema, source, query.len() - 1)
      .unwrap_err()
      .contains("response limit")
  );
}

#[test]
fn repeated_selections_share_generated_variables_only_on_the_same_path() {
  let schema =
    to_schema_with_mock_directive("type Query{order(id:ID!):Order} type Order{title(lang:String!):String}").unwrap();
  let q = draft_query(
    &schema,
    "{order{title} ... on Query{order{title}} other:order{title}}",
    MAX_RESPONSE_BYTES,
  )
  .unwrap();
  let doc = validate(&schema, &q).unwrap();
  assert_eq!(doc.operations.get(None).unwrap().variables.len(), 4, "{q}");
  assert_eq!(q.matches("order(id: $id)").count(), 2, "{q}");
  assert_eq!(q.matches("title(lang: $lang)").count(), 2, "{q}");
  assert!(draft_query(&schema, "{order(id:1){title} order(id:2){title}}", MAX_RESPONSE_BYTES).is_err());
}

#[test]
fn named_spreads_and_interface_selections_reuse_missing_arguments() {
  let schema=to_schema_with_mock_directive("type Query{entry(id:ID!):Item} interface Item{title(lang:String!):String} type Book implements Item{title(lang:String!):String}").unwrap();
  let source = "{entry{title} ...F} fragment F on Query{entry{... on Book{title}}}";
  let q = draft_query(&schema, source, MAX_RESPONSE_BYTES).unwrap();
  assert_eq!(q.matches("entry(id: $id)").count(), 2, "{q}");
  assert_eq!(q.matches("title(lang: $lang)").count(), 2, "{q}");
}

#[test]
fn intersecting_spread_paths_reuse_the_same_nested_argument() {
  let schema = to_schema_with_mock_directive("type Query{a:Item b:Item c:Item} type Item{field(x:Int!):Int}").unwrap();
  let both = "fragment F on Item{field} fragment G on Item{field}";
  for parts in [
    "a{...F field} b{...G field} c{...F ...G}",
    "c{...F ...G} a{...F field} b{...G field}",
  ] {
    let q = draft_query(&schema, &format!("{{ {parts} }} {both}"), MAX_RESPONSE_BYTES).unwrap();
    assert_eq!(q.matches("field(x: $x)").count(), 4, "{q}");
  }
  let q = draft_query(
    &schema,
    &format!("{{ a{{...F field}} b{{...G field}} }} {both}"),
    MAX_RESPONSE_BYTES,
  )
  .unwrap();
  assert_eq!(q.matches("field(x: $x)").count(), 2, "{q}");
}

#[test]
fn a_repeated_field_can_supply_a_missing_argument_in_either_order() {
  let schema =
    to_schema_with_mock_directive("type Query{item(id:ID!):Item} type Item{name:String title:String}").unwrap();
  for q in ["{item(id:3){name} item{title}}", "{item{name} item(id:3){title}}"] {
    let s = draft_query(&schema, q, MAX_RESPONSE_BYTES).unwrap();
    assert_eq!(s.matches("item(id: 3)").count(), 2, "{s}");
  }
  let large = format!("{{item(id:\"{}\"){{name}} item{{title}}}}", "x".repeat(128));
  assert!(draft_query(&schema, &large, 220).is_err());
}

#[test]
fn repeated_optional_arguments_are_copied_only_when_supplied() {
  let schema =
    to_schema_with_mock_directive("type Query { orders(first:Int):[Order] } type Order{id:ID name:String}").unwrap();
  let src = "{orders{id} other:orders{name} ...F} fragment F on Query {orders(first:4){name}}";
  let q = draft_query(&schema, src, MAX_RESPONSE_BYTES).unwrap();
  assert_eq!(q.matches("orders(first: 4)").count(), 2, "{q}");
  assert!(q.contains("other: orders { name }"), "{q}");
  assert!(
    draft_query(
      &schema,
      "{orders(first:1){id} orders(first:2){name}}",
      MAX_RESPONSE_BYTES
    )
    .is_err()
  );
}

#[test]
fn repeated_leaf_spreads_do_not_exhaust_the_merge_budget() {
  let schema =
    to_schema_with_mock_directive("type Query{order(id:ID!):Order list:Order} type Order{id:ID title:String}").unwrap();
  let aliases = (0..210)
    .map(|i| format!(" s{i}:list{{...F __typename}}"))
    .collect::<String>();
  let fields = (0..200).map(|i| format!(" t{i}:title")).collect::<String>();
  let src = format!("{{order{{id}} order{{title}} {aliases}}} fragment F on Order{{{fields}}}");
  let draft = draft_query(&schema, &src, MAX_RESPONSE_BYTES).unwrap();
  assert_eq!(draft.matches("order(id: $id)").count(), 2);
}

#[test]
fn a_shared_abstract_parent_keeps_concrete_descendants_independent() {
  let schema=to_schema_with_mock_directive("type Query{i:I} interface I{child:Child p(id:Int!=7):Int} type A implements I{child:Child p(id:Int!):Int} type B implements I{child:Child p(id:Int!):Int} type Child{value(first:Int):Int}").unwrap();
  let src = "{i{child{__typename} ... on A{child{value(first:4)}} ... on B{child{value}}}}";
  let query = draft_query(&schema, src, MAX_RESPONSE_BYTES).unwrap();
  assert_eq!(query.matches("first: 4").count(), 1, "{query}");
  for fields in ["p ... on A{p}", "... on A{p} p"] {
    let q = draft_query(&schema, &format!("{{i{{{fields}}}}}"), MAX_RESPONSE_BYTES).unwrap();
    assert_eq!(q.matches("p(id: $id)").count(), 2, "{q}");
  }
}

#[test]
fn merge_the_children_of_every_overlapping_fragment_group() {
  let schema = to_schema_with_mock_directive(
    "type Query{a:Shop b:Shop c:Shop} type Shop{child:Item} type Item{value(id:Int!):Int}",
  )
  .unwrap();
  let source = "{a{...A ...B} b{...A ...C} c{...B ...C}} fragment A on Shop{child{value}} fragment B on Shop{child{value}} fragment C on Shop{child{__typename}}";
  let query = draft_query(&schema, source, MAX_RESPONSE_BYTES).unwrap();
  assert_eq!(query.matches("value(id: $id)").count(), 2, "{query}");
}

#[test]
fn repeated_arguments_compare_entire_lists_and_ignore_input_field_order() {
  let schema = to_schema_with_mock_directive("type Query{t(xs:[Int],o:Obj):Int} input Obj{a:[Int] b:[Int]}").unwrap();
  for src in [
    "{t(xs:[1]) t(xs:[1 2])}",
    "{t(o:{a:[1] b:[2 3]}) ...F} fragment F on Query{t(o:{b:[2] a:[1 2]})}",
  ] {
    assert!(validate(&schema, src).is_err(), "{src}");
    assert!(draft_query(&schema, src, MAX_RESPONSE_BYTES).is_err(), "{src}");
  }
  assert!(validate(&schema, "{t(o:{a:[1] b:[2 3]}) t(o:{b:[2 3] a:[1]})}").is_ok());
  assert!(validate(&schema, "{one:t(xs:[1]) two:t(xs:[1 2])}").is_ok());
}
