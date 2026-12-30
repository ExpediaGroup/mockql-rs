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
    fuzzy: false,
    limit: 50,
  }
}

fn results(index: &SearchIndex, req: &SearchRequest) -> Vec<String> {
  index
    .search_many(vec![req.clone()], &Default::default())
    .unwrap()
    .into_iter()
    .map(|c| c.coordinate)
    .collect()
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
  assert_eq!(Space::for_request(&request("item name", &[])), Some(Space::Mixed));
  for kinds in [&["field", "input_field"][..], &["scalar"]] {
    assert_eq!(Space::for_request(&request("item name", kinds)), None);
  }
  let mut owner_scoped = request("item name", &["field"]);
  owner_scoped.owner = Some("Item".into());
  assert_eq!(Space::for_request(&owner_scoped), None);
  assert!(i.discover(&owner_scoped, None).unwrap().is_none());
  for term in ["items", "Item.name", "show me", "... !!!", "xyzzy plugh"] {
    let req = request(term, &["field"]);
    assert!(i.discover(&req, None).unwrap().is_none());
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
      .any(|m| matches!(m.output, Output::Union(_)))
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

#[test]
fn connects_a_root_alias_to_a_value_in_an_unnamed_relationship() {
  let i = index(
    "type Query { orders: Box } type Box { earlier: A later: B }
     type A { weight: Int } type B { price: Int }",
  );
  let mut analyzer = i.searcher.index().tokenizer_for_field(i.context).unwrap();
  let graph = Graph::build(&i, &mut analyzer);
  let owners = Parents::from_iter([
    ("Query", ("Query", None)),
    ("Box", ("Query", Some("orders"))),
    ("A", ("Box", Some("earlier"))),
    ("B", ("Box", Some("later"))),
  ]);
  // With no direct lexical hits, the link to a matching value breaks the tie.
  for (words, expected) in [("orders price", "Box.later"), ("orders weight", "Box.earlier")] {
    let q = Question::new(&mut analyzer, words).unwrap();
    let ids = graph.slice(&i, &q, &HashMap::default(), &[], &owners);
    let first = ids
      .iter()
      .map(|&id| &i.candidates[id].coordinate)
      .find(|s| s.starts_with("Box."));
    assert_eq!(first.map(String::as_str), Some(expected));
  }
}

#[test]
fn only_promotes_a_unique_path_supported_by_descriptions() {
  for (another, expected) in [("", Some("Box.amount")), ("\"Freight\" total: Int", None)] {
    let i = index(&format!(
      r#"type Query {{ "Warehouse" section: Box other: Spare }}
         type Box {{ "Freight" amount: Int {another} }}
         type Spare {{ "Freight" weight: Int }}
         type Unreachable {{ "Warehouse freight" cost: Int }}"#
    ));
    let mut tokenizer = i.searcher.index().tokenizer_for_field(i.context).unwrap();
    let parents = Parents::from_iter([
      ("Query", ("Query", None)),
      ("Box", ("Query", Some("section"))),
      ("Spare", ("Query", Some("other"))),
    ]);
    let q = Question::new(&mut tokenizer, "warehouse freight").unwrap();
    let id = i.described_path(&q, &parents, &mut tokenizer).unwrap();
    assert_eq!(id.map(|id| i.candidates[id].coordinate.as_str()), expected);
  }
}

#[test]
fn a_nodes_only_connection_points_to_its_item() {
  let i = index(
    "type Query { feed: Feed } type Feed { pageInfo: Info nodes: [Record!]! }
       type Info { next: Boolean } type Record { title: String }",
  );
  let hits = results(&i, &request("query feed", &["object", "interface"]));
  assert!(hits.iter().any(|t| t == "Record"), "{hits:?}");
}

#[test]
fn plural_field_on_a_named_owner_survives_a_saturated_lexical_window() {
  let mut sdl = String::from("type Query {team:Team} type Team {members:[String]}");
  for n in 0..80 {
    sdl.push_str(&format!(" type Alias{n} {{teamMember:String}}"));
  }
  let i = index(&sdl);
  let r = request("team member", &["field"]);
  let lex = i.lexical(&r.query, &r.kinds, None, BUDGET).unwrap();
  assert!(lex.iter().all(|&id| i.candidates[id].coordinate != "Team.members"));
  assert_eq!(results(&i, &r)[0], "Team.members");
  let hits = results(&i, &request("team member", &[]));
  assert!(hits[..2].iter().any(|s| s == "Team.members"), "{hits:?}");
}

#[test]
fn entry_links_are_visible_among_wide_matching_records() {
  let mut sdl = String::from(
    "schema {query:Root mutation:Change subscription:Watch}
    type Root{locate:Airport} type Change{rename(id:ID!):Airport} type Watch{feed:Airport}
    type Airport{title:String",
  );
  for n in 0..80 {
    sdl.push_str(&format!(" field{n}:Int"));
  }
  sdl.push('}');
  let i = index(&sdl);
  let hits = results(&i, &request("airport details", &["field"]));
  assert!(hits.iter().take(5).any(|c| c == "Airport.title"), "{hits:?}");
  for key in ["Root.locate", "Change.rename", "Watch.feed"] {
    assert!(hits.iter().take(20).any(|c| c == key), "{hits:?}");
  }
  assert_eq!(hits.iter().collect::<HashSet<_>>().len(), hits.len());
}

#[test]
fn two_word_search_recognizes_the_owner_and_its_field() {
  let i = index(
    "type Query { order: PurchaseOrder ledger: Ledger staff: Person }
   type PurchaseOrder { name:String approvers:[Person] }
   type Ledger { name:String approvers:[Person] }
   type Person { name:String children:[Person] }",
  );
  for (q, first) in [
    ("PO approver", "PurchaseOrder.approvers"),
    ("ledg name", "Ledger.name"),
    ("Person child", "Person.children"),
  ] {
    let hits = results(&i, &request(q, &["field"]));
    assert_eq!(hits[0], first, "{q} {hits:?}");
  }
}
#[test]
fn alternatives_do_not_hide_literal_names_or_escape_the_query_root() {
  let i = index(
    "schema{query:Read} type Read{me: Human child:String folders:Folder} type Human{children:[Human] viewer:String} type Folder { children:[Folder] }",
  );
  for (q, first) in [
    ("whoami", "Read.me"),
    ("child", "Read.child"),
    ("subfolders", "Folder.children"),
  ] {
    let hits = results(&i, &request(q, &["field"]));
    assert_eq!(hits[0], first, "{q} {hits:?}");
  }
}

#[test]
fn mixed_results_keep_an_inflected_owner_field_pair_first() {
  let i = index("type Query { ledger: Ledger } type Ledger { children:[Ledger] notices:[String] people:[String] }");
  for (q, field) in [
    ("ledger person", "Ledger.people"),
    ("ledger child", "Ledger.children"),
    ("ledger notice", "Ledger.notices"),
  ] {
    let hits = results(&i, &request(q, &[]));
    assert_eq!(hits[0], field, "{q} {hits:?}");
  }
}

#[test]
fn a_pair_can_match_even_when_both_words_are_short_forms() {
  let i = index("type Query { record: PurchaseOrder } type PurchaseOrder { quantity: Int code: ID }");
  let req = request("PO qty", &["field"]);
  assert!(i.lexical(&req.query, &req.kinds, None, 50).unwrap().is_empty());
  assert_eq!(results(&i, &req)[0], "PurchaseOrder.quantity");
}

#[test]
fn explicit_pairs_survive_stemming_and_high_scoring_joined_names() {
  let i = index(
    "type Query { category: Category categoryItems: [ID] issue: ID issues: [ID] }
     type Category { items: [ID] }",
  );
  for (phrase, expected) in [("category items", "Category.items"), ("Query issues", "Query.issues")] {
    for kinds in [&[][..], &["field"]] {
      let mut req = request(phrase, kinds);
      req.limit = 1;
      assert_eq!(results(&i, &req), [expected]);
    }
  }
  let mut sdl = String::from("type Query { work: Job jobId: ID } type Job { id: ID } type Archive {");
  for n in 0..1200 {
    sdl.push_str(&format!("activeCustomerAccountStatus{n}: ID "));
  }
  sdl.push('}');
  let i = index(&sdl);
  assert_eq!(results(&i, &request("job id", &[]))[0], "Job.id");
}

#[test]
fn literal_owner_beats_a_joined_name_but_collections_match_plural_requests() {
  let i = index(
    "type Query { account: Account accountCode: String activeAccountCodes: [String!]! }
     type Account { code: String }",
  );
  let terms = |phrase| results(&i, &request(phrase, &["field"]));
  assert_eq!(terms("Account code")[0], "Account.code");
  assert_eq!(terms("account codes")[0], "Query.activeAccountCodes");
  assert_eq!(terms("Account.code")[0], "Account.code");
}

#[test]
fn a_flattened_one_word_hint_can_find_a_differently_inflected_field() {
  let i = index(
    r#"type Query { store: Store }
       type Store { lineItems: [ID] priceCategory: String mainWarehouse: String
                    fileAuthorization: Boolean "reportkey" preferred: String reportKeys: [ID] "Supports AirMiles." loyaltyCode: ID }"#,
  );
  for (word, field) in [
    ("lineitem", "lineItems"),
    ("storelineitems", "lineItems"),
    ("pricecategories", "priceCategory"),
    ("mainwarehouses", "mainWarehouse"),
    ("reportkey", "preferred"),
    ("airmiles", "loyaltyCode"),
  ] {
    for kinds in [&[][..], &["field"]] {
      assert_eq!(results(&i, &request(word, kinds)), [format!("Store.{field}")], "{word}");
    }
  }
  assert!(results(&i, &request("fileauthor", &[])).is_empty());
  let mut req = request("lineitem", &["field"]);
  req.owner = Some("Store".into());
  assert_eq!(results(&i, &req), ["Store.lineItems"]);
  req.owner = Some("Query".into());
  assert!(results(&i, &req).is_empty());
}

#[test]
fn a_mutation_match_does_not_block_a_reachable_collection() {
  let i = index("type Query { lineItems:[ID] } type Mutation { lineItem:ID }");
  let parents = Parents::from_iter([("Query", ("Query", None))]);
  for term in ["lineitem", "LINEITEM", "Lineitem"] {
    let r = request(term, &["field"]);
    assert_eq!(results(&i, &r), ["Mutation.lineItem"]);
    assert_eq!(i.slice_fields(&r, &parents, false, None).unwrap(), ["Query.lineItems"]);
  }
}

#[test]
fn skipped_names_do_not_hide_coordinates_or_description_matches() {
  let i = index(
    r#"type Query { listing: Listing }
       type Listing { items: [ID] "Use AirMiles." bonus: Int "Track RewardPoints." total: Int }
       input Filter { listingItem: ID airMile: ID }
       input Reward { points: Int }"#,
  );
  for (term, field) in [
    ("listingitems", "items"),
    ("airmiles", "bonus"),
    ("rewardpoints", "total"),
  ] {
    for kinds in [&[][..], &["field"]] {
      assert_eq!(results(&i, &request(term, kinds)), [format!("Listing.{field}")]);
    }
  }
}

#[test]
fn skip_an_unreachable_inflection_only_for_the_scoped_slice() {
  let i = index("type Query { listing: Listing } type Listing { items: [ID] } type Mutation { listingItem: ID }");
  let r = request("listingitems", &["field"]);
  let parents = Parents::from_iter([("Query", ("Query", None)), ("Listing", ("Query", Some("listing")))]);
  assert_eq!(results(&i, &r), ["Mutation.listingItem"]);
  assert_eq!(i.slice_fields(&r, &parents, false, None).unwrap(), ["Listing.items"]);
}

#[test]
fn a_description_can_bridge_a_missing_word_without_leaking_into_an_owner_scope() {
  let i = index(
    r#"type Query { coast: Coasts records: [Record!]! }
       type Coasts { name: String height: Float }
       type Record { "Coastal tide height." tideHeight: Float
                     "Coastal height." oldHeight: Float @deprecated }"#,
  );
  let mut req = request("coastal height", &["field"]);
  let all = results(&i, &req);
  assert_eq!(all[0], "Record.tideHeight", "{all:?}");
  for limit in [1, 3, 10] {
    req.limit = limit;
    assert_eq!(results(&i, &req), &all[..limit.min(all.len())]);
  }
  req.owner = Some("Coasts".into());
  assert_eq!(results(&i, &req), ["Coasts.height"]);
}

#[test]
fn a_two_word_search_respects_abbreviated_owners_and_multiple_roots() {
  let i = index(
    "schema { query: Read mutation: Change subscription: Events }
     type Read { audit: ActivityReport }
     type ActivityReport { events: [String!]! }
     type Change { restoreReports: Boolean }
     type Events { reportRestored: String }",
  );
  for (text, expected) in [
    ("AR events", "ActivityReport.events"),
    ("restore reports", "Change.restoreReports"),
    ("report restored", "Events.reportRestored"),
  ] {
    assert_eq!(results(&i, &request(text, &["field"]))[0], expected);
  }
}

#[test]
fn an_aggregate_can_explain_an_unmentioned_measure_on_its_items() {
  let i = index(
    r#"type Query { sensors: SensorConnection }
       type Info { next: Boolean }
       type SensorConnection {
         nodes: [Sensor]
         pageInfo: Info
         "Maximum load across all sensors." totalPeakReading: Float
       }
       type Sensor { id: ID name: String peakReading: Float }"#,
  );
  let hits = results(&i, &request("sensor load", &["field"]));
  assert_eq!(hits[0], "Sensor.peakReading", "{hits:?}");
}

#[test]
fn single_field_words_prefer_reused_records_and_preserve_prefixes() {
  let i = index(
    "type Query { first: A second: B another: B }
     type A { code: ID } type B { code: ID }",
  );
  let mut req = request("code", &["field"]);
  let all = results(&i, &req);
  assert_eq!(
    all,
    ["B.code", "A.code", "Query.first", "Query.another", "Query.second"]
  );
  req.limit = 1;
  assert_eq!(results(&i, &req), all[..1]);
  req.owner = Some("A".into());
  assert_eq!(results(&i, &req), ["A.code"]);
}

#[test]
fn single_terms_prefer_the_entry_point_without_overriding_explicit_owners() {
  let i = index(
    "schema { query: Read mutation: Change }
     type Read { stock: Stock warehouse: [WarehouseItem!]! }
     type Stock { code: ID }
     type Change { edit: EditPayload }
     type EditPayload { stock: Stock }
     type WarehouseItem { amount: Int }",
  );
  let hits = |q| results(&i, &request(q, &["field"]));
  assert_eq!(hits("stock")[0], "Read.stock");
  assert_eq!(hits("warehouseitem"), ["WarehouseItem.amount"]);
  assert_eq!(hits("EditPayload.stock")[0], "EditPayload.stock");
  let mut req = request("stock", &["field"]);
  req.owner = Some("EditPayload".into());
  assert_eq!(results(&i, &req), ["EditPayload.stock"]);
}

#[test]
fn a_distinctive_description_on_a_named_record_breaks_a_tie() {
  let i = index(
    r#"type Query { delivery: Delivery receipt: Receipt }
       type Delivery { start: Int "Warehouse departure." leave: Int "Warehouse departure." departed: Int @deprecated }
       type Receipt { "Warehouse departure." leave: Int }"#,
  );
  let mut req = request("delivery warehouse departure", &["field"]);
  let all = results(&i, &req);
  assert_eq!(all[0], "Delivery.leave", "{all:?}");
  for n in [1, 2, 5] {
    req.limit = n;
    assert_eq!(results(&i, &req), all[..n.min(all.len())]);
  }
}

#[test]
fn type_search_distinguishes_spaced_names_and_uses_field_clues() {
  let i = index(
    r#"type Query { stock: Inventory products: ProductConnection }
       type ProductConnection { nodes: [Product] pageInfo: Info }
       type Info { to: String }
       type Product { unit: String owner: Agent }
       type Inventory { "Freight unit." unit: String owner: Agent }
       type Agent { id: ID }
       type OfferList { id: ID } type OfferLists { id: ID }"#,
  );
  for (query, expected) in [
    ("product connection", "ProductConnection"),
    ("offer lists", "OfferLists"),
    ("freight unit", "Inventory"),
    ("stock owner", "Inventory"),
  ] {
    let mut req = request(query, &["object", "interface"]);
    let all = results(&i, &req);
    assert_eq!(all[0], expected, "{query}: {all:?}");
    req.limit = 1;
    assert_eq!(results(&i, &req), all[..1]);
  }
}

#[test]
fn type_hints_use_exact_names_then_field_owners_and_root_aliases() {
  let i = index(
    "schema { query: Read }
     type Read { warehouse: Inventory catalog: Catalog }
     type Inventory { barcode: String }
     type Catalog { sale: PurchaseOrder }
     type PurchaseOrder { trackingCode: String }",
  );
  let search = |q| results(&i, &request(q, &["interface", "object"]));
  assert_eq!(search("purchaseorder")[0], "PurchaseOrder");
  assert!(i.graph.get().is_none());
  for (query, expected) in [
    ("warehouse", "Inventory"),
    ("trackingcode", "PurchaseOrder"),
    ("PO", "PurchaseOrder"),
    ("catalogs", "Catalog"),
  ] {
    assert_eq!(search(query)[0], expected, "{query}");
  }
  assert!(results(&i, &request("warehouse", &["interface"])).is_empty());
}

#[test]
fn spaced_long_field_names_win_over_generic_fields_on_a_matching_owner() {
  let i = index(
    "type Query { account:Account } type Account { address:AccountDetails }
              type AccountDetails { name:String info:String billingCode:String }
              type Mutation { updateAccountBillingCode(id:ID!):Account }",
  );
  for (query, field) in [
    ("update account billing code", "Mutation.updateAccountBillingCode"),
    ("account details name", "AccountDetails.name"),
  ] {
    let mut req = request(query, &["field"]);
    let hits = results(&i, &req);
    assert_eq!(hits[0], field, "{hits:?}");
    req.limit = 1;
    assert_eq!(results(&i, &req), hits[..1]);
  }
}

#[test]
fn hyphenated_hints_match_compound_names_even_across_stop_words() {
  let i = index(
    "type Query { lineItem: ID order: PurchaseOrder todo: ID other: Other }
    type PurchaseOrder { cost: Int }
    type Other { cost: Int }",
  );
  for (phrase, field) in [
    ("line-item", "Query.lineItem"),
    ("purchase-order cost", "PurchaseOrder.cost"),
    ("show me the to-do", "Query.todo"),
  ] {
    let hits = results(&i, &request(phrase, &["field"]));
    assert_eq!(hits.first().map(String::as_str), Some(field), "{phrase} {hits:?}");
  }
  let both = results(&i, &request("list the to-do and the line item", &["field"]));
  for field in ["Query.todo", "Query.lineItem"] {
    assert!(both.iter().any(|hit| hit == field), "{both:?}");
  }
  assert!(results(&i, &request("show me the zz-zz", &["field"])).is_empty());
}

#[test]
fn a_spaced_command_outranks_the_same_name_on_its_payload() {
  let i = index(
    "type Query { version: Int } type Mutation { cancelBookOrder: Receipt }
                 type Receipt { cancelBookOrder: String }",
  );
  let hits = results(&i, &request("cancel book order", &["field"]));
  assert_eq!(hits[0], "Mutation.cancelBookOrder");
  assert!(hits.iter().any(|name| name == "Receipt.cancelBookOrder"));
}

#[test]
fn a_short_phrase_can_name_a_relationship_and_a_leaf_on_its_page_or_items() {
  let i = index(
    "type Query { openOrders: PurchasePage }
      type PurchasePage { totalCount: Int! nodes: [Purchase!]! pageInfo: Info! } type Info { hasNextPage: Boolean! }
      type Purchase { label: String }",
  );
  for (query, leaf) in [
    ("open orders total count", "PurchasePage.totalCount"),
    ("open orders label", "Purchase.label"),
  ] {
    let mut req = request(query, &["field"]);
    let hits = results(&i, &req);
    assert_eq!(hits[..2], [leaf, "Query.openOrders"]);
    req.limit = 1;
    assert_eq!(results(&i, &req), hits[..1]);
  }
}

#[test]
fn short_hints_can_end_in_the_owner_type() {
  let i = index(
    r#"type Query { sales: SalesReport audit: Audit }
       type SalesReport {
         "Revenue after refunds." net: Int
         "Revenue after refunds." old: Int @deprecated
         totalSales: Int
       }
       type Audit { refunds: Int totalSales: Int change: String }"#,
  );
  for (query, expected) in [
    ("total sales sales report", "SalesReport.totalSales"),
    ("refunds revenue sales report", "SalesReport.net"),
    ("sales report revenue", "SalesReport.net"),
    ("audit total sales", "Audit.totalSales"),
  ] {
    let mut req = request(query, &["field"]);
    let hits = results(&i, &req);
    assert_eq!(hits[0], expected, "{query}: {hits:?}");
    for limit in [1, 2, 5] {
      req.limit = limit;
      assert_eq!(results(&i, &req), hits[..limit.min(hits.len())]);
    }
  }
  let mut req = request("refunds sales report", &["field"]);
  req.owner = Some("Audit".into());
  assert!(results(&i, &req).iter().all(|hit| hit.starts_with("Audit.")));
}

#[test]
fn description_clues_keep_exact_names_and_ignore_boilerplate() {
  let i = index(
    r#"type Query { warehouse: Warehouse warehouseCapacity: Int }
       type Warehouse { "Available capacity" free: Int "Available" a: Int "Available" b: Int
         "Available" c: Int "Available" d: Int "Available" e: Int }"#,
  );
  assert_eq!(
    results(&i, &request("warehouse capacity", &["field"]))[0],
    "Query.warehouseCapacity"
  );
  // Other rankers can also use descriptions. Isolate the promotion of rare owner clues.
  let mut analyzer = i.searcher.index().tokenizer_for_field(i.context).unwrap();
  let graph = i.graph.get().unwrap();
  let id = |coord: &str| i.candidates.iter().position(|c| c.coordinate == coord).unwrap();
  let parents = [(TypeId(id("Warehouse")), 1.0)];
  let mut hits = IndexSet::from_iter([id("Query.warehouse")]);
  for (phrase, expected) in [("warehouse available", 1), ("warehouse capacity", 2)] {
    let q = Question::new(&mut analyzer, phrase).unwrap();
    i.owner_clues(graph, &q, &parents, &mut hits).unwrap();
    assert_eq!(hits.len(), expected);
  }
  assert_eq!(hits[0], id("Query.warehouse"));
  assert_eq!(hits[1], id("Warehouse.free"));
}
