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

use super::*;
use apollo_compiler::Schema;
use std::rc::Rc;

fn index(sdl: &str) -> SearchIndex {
  SearchIndex::build(Rc::new(Schema::parse_and_validate(sdl, "test.graphql").unwrap())).unwrap()
}

fn request(text: &str, kinds: &[&'static str]) -> SearchRequest {
  SearchRequest {
    query: text.into(),
    kinds: kinds.to_vec(),
    owner: None,
    limit: 50,
  }
}

fn results(index: &SearchIndex, req: &SearchRequest) -> Vec<String> {
  index.search(req).unwrap().into_iter().map(|c| c.coordinate).collect()
}

#[test]
fn enriched_question_ranks_forks_and_owner_fields() {
  let i = index(
    "type Query { repository: Repository } type Repository { forks: [Repository] owner: User name: String } type User { login: String }",
  );
  let req = request("Who copied this repository? Repository forks owner login", &["field"]);
  let hits = results(&i, &req);
  assert!(i.graph.get().is_some());
  assert_eq!(&hits[..3], ["Repository.forks", "Repository.owner", "User.login"]);
}

#[test]
fn tied_fields_sort_by_coordinate_not_schema_order() {
  let i = index("type Query { customer:Customer } type Customer { zeta:String alpha:String }");
  let hits = results(&i, &request("customer details", &["field"]));
  let children: Vec<_> = hits
    .iter()
    .filter(|name| name.starts_with("Customer."))
    .map(String::as_str)
    .collect();
  assert_eq!(children, ["Customer.alpha", "Customer.zeta"]);
}

#[test]
fn only_builds_graph_for_eligible_searches() {
  let i = index("type Query { items: [Item] } type Item { name:String }");
  for kinds in [&[][..], &["field", "input_field"], &["scalar"]] {
    assert_eq!(Space::for_request(&request("item name", kinds)), None);
  }
  let mut owner_scoped = request("item name", &["field"]);
  owner_scoped.owner = Some("Item".into());
  assert_eq!(Space::for_request(&owner_scoped), None);
  assert!(i.discover(&owner_scoped).unwrap().is_none());
  for term in ["items", "Item.name", "show me", "... !!!", "xyzzy plugh"] {
    let req = request(term, &["field"]);
    assert!(i.discover(&req).unwrap().is_none());
  }
  assert!(i.graph.get().is_none());
  let parsed = request("item name", &["field"]);
  assert_eq!(Space::for_request(&parsed), Some(Space::Fields));
  assert_eq!(results(&i, &parsed), ["Item.name", "Query.items"]);
}

#[test]
fn rare_leaf_beats_saturated_boilerplate_and_limits_are_prefixes() {
  let mut sdl = String::from("type Query {customer:Customer} type Customer {taxId:String id:ID name:String}");
  for n in 0..100 {
    sdl.push_str(&format!(" type Other{n} {{id:ID name:String}}"));
  }
  let i = index(&sdl);
  for term in ["customer tax id", "customer tax number"] {
    let mut req = request(term, &["field"]);
    let lexical = i.lexical(&req.query, &req.kinds, None, 50).unwrap();
    assert!(
      lexical
        .iter()
        .any(|&id| i.candidates[id].coordinate == "Customer.taxId")
    );
    let ranked = results(&i, &req);
    assert_eq!(ranked[0], "Customer.taxId");
    for &id in lexical.iter().take(2) {
      assert!(ranked.iter().take(10).any(|c| *c == i.candidates[id].coordinate));
    }
    for limit in [1, 5, 10] {
      req.limit = limit;
      assert_eq!(results(&i, &req), ranked[..limit.min(ranked.len())]);
    }
  }
}

#[test]
fn filters_all_positive_types_before_limit() {
  for (wanted, other) in [("object", "interface"), ("interface", "object")] {
    let kind = |k| if k == "object" { "type" } else { "interface" };
    let mut sdl = format!(
      "type Query {{ ping:String }} \"customer details\" {} Target {{ id: ID }}",
      kind(wanted)
    );
    for n in 0..60 {
      sdl.push_str(&format!(" {} CustomerDetails{n} {{ id:ID }}", kind(other)));
    }
    let i = index(&sdl);
    let req = request("customer details", &[wanted]);
    let hits = results(&i, &req);
    assert!(hits.len() >= i.lexical(&req.query, &req.kinds, None, 50).unwrap().len());
    assert_eq!(hits, ["Target"]);
    let both = results(&i, &request("customer details", &["object", "interface"]));
    assert_eq!(
      both,
      results(&i, &request("customer details", &["interface", "object"]))
    );
    assert_eq!(both.len(), 50);
  }
}

#[test]
fn unwraps_only_relay_connections_and_stops_after_one_hop() {
  let i = index(
    "type Query { feed:Feed } type Feed { records:Page graph:Graph mixed:Mixed self:Feed } type Page { edges:[Edge!]! pageInfo:Info } type Info { end:String } type Edge { node:Record } type Graph { edges:[Edge!]! } type Record { child:Child } type Child { id:ID } union Mixed = Child | Record",
  );
  let hits = results(&i, &request("feed summary", &["object", "interface"]));
  assert!(hits.iter().any(|x| x == "Record"));
  assert!(hits.iter().any(|x| x == "Graph"));
  assert!(
    !hits
      .iter()
      .any(|x| matches!(x.as_str(), "Page" | "Child" | "Edge" | "Mixed"))
  );
  let g = i.graph.get().unwrap();
  assert_eq!(g.connections.len(), 1);
  assert_eq!(g.parents.values().filter(|p| p.factor < 1.0).count(), 2);
  assert!(
    g.parents
      .values()
      .flat_map(|p| &p.members)
      .any(|m| matches!(m.output, Output::Union))
  );
}

#[test]
fn custom_roots_do_not_spread_to_unrelated_fields_or_penalize_payloads() {
  let i = index(
    "schema {query:Read mutation:Write subscription:Watch} type Read { user:User } type Write {cancelBooking:Receipt updateUser:User} type Watch {changed:Subscription} type Receipt {status:String} type User {name:String} type Subscription {plan:String}",
  );
  let hits = results(&i, &request("cancel booking", &["field"]));
  assert_eq!(hits[0], "Write.cancelBooking");
  assert!(!hits.iter().any(|c| c == "Write.updateUser" || c == "User.name"));
  let g = i.graph.get().unwrap();
  assert!(g.parents.values().all(|p| p.factor == 1.0));
  assert_eq!(g.parents.values().filter(|p| p.root).count(), 3);
}
