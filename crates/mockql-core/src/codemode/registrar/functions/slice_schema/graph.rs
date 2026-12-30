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

//! Order output coordinates so every prefix stays reachable from the root: each ranked field after its
//! shortest root path, then alternate routes, list wrappers and the fields of the matched types.

mod completion;

#[cfg(test)]
use super::super::search_schema::paths::owners;
use super::super::{
  ImplementerIndex,
  get_fields::{connection, fields, is_label},
  shortest_path::Parents,
};
use super::Coord;
use apollo_compiler::Schema;
use apollo_compiler::collections::{HashMap, HashSet, IndexSet};
use apollo_compiler::schema::ExtendedType;

/// Bound both the ranked paths and the completed slice before fitting to the byte budget.
const MAX_SELECTED: usize = 1280;
const SMALL_RECORD: usize = 20;
/// Include paging before enumerating hundreds of columns on a single result type.
const WIDE_RECORD: usize = 128;
/// Field visits per pass when expanding relationships and looking through list wrappers.
const MAX_WRAPPER_VISITS: usize = 1 << 16;

pub(super) enum Intent<'a> {
  Coordinates,
  Text(&'a str, usize),
}

pub(super) fn select<'s>(
  schema: &'s Schema,
  parents: &Parents<'s>,
  root: &'s str,
  ranked: &'s [&'s str],
  implementers: &'s ImplementerIndex,
  intent: Intent<'_>,
) -> Vec<Coord<'s>> {
  let mut selection = Selection {
    schema,
    ranked,
    chosen: Chosen::default(),
    anchors: IndexSet::default(),
    expanded: HashSet::default(),
    wrappers: HashMap::default(),
    visits: 0,
  };
  let (focused, count) = match intent {
    Intent::Coordinates => (true, ranked.len()),
    Intent::Text(term, n) => (n == 1 && precise_lookup(term, ranked), n),
  };
  // A full selection signals the caller to stop expanding.
  let _ = selection.run(root, parents, focused, count);
  selection.chosen.0 = completion::variants(schema, implementers, parents, selection.chosen.0);
  // Prefer the requested path and its concrete variants to optional page fields.
  if focused {
    let _ = selection.pages();
  }
  let mut keys = match intent {
    Intent::Text(question, _) if !focused => {
      completion::complete(schema, implementers, parents, root, selection.chosen.0, question)
    }
    _ => selection.chosen.0.into_iter().take(MAX_SELECTED).collect(),
  };
  let mut keep = reachable(schema, root);
  keys.retain(|&key| keep(key, true));
  keys
}

/// Keep each prefix usable even when the full schema has another route to the same interface.
pub(super) fn reachable<'s>(schema: &'s Schema, root: &'s str) -> impl FnMut(Coord<'s>, bool) -> bool {
  let mut seen = IndexSet::default();
  seen.insert(root);
  let mut witnesses: HashMap<&str, Vec<&str>> = HashMap::default();
  let mut scanned = 0;
  let bases = |name: &str| match schema.types.get(name) {
    Some(ExtendedType::Object(o)) => Some(&o.implements_interfaces),
    Some(ExtendedType::Interface(i)) => Some(&i.implements_interfaces),
    _ => None,
  };
  move |(owner, key), include_witnesses| {
    let visit = |seen: &mut IndexSet<&'s str>, actual: &str| {
      let Ok(field) = schema.type_field(actual, key) else {
        return false;
      };
      let to = field.ty.inner_named_type().as_str();
      if seen.insert(to)
        && let ExtendedType::Union(u) = &schema.types[to]
      {
        seen.extend(u.members.iter().map(|m| m.as_str()));
      }
      true
    };
    let Some(interfaces) = bases(owner) else {
      return false;
    };
    if seen.contains(owner) || interfaces.iter().any(|b| seen.contains(b.as_str())) {
      seen.insert(owner);
      return visit(&mut seen, owner);
    }
    // A field selected through a witness may return a narrower type than the interface promises.
    let mut found = false;
    if include_witnesses && schema.types[owner].is_interface() {
      // Index newly reached witnesses once, even on wide unions or repeated interface fields.
      while let Some(&actual) = seen.get_index(scanned) {
        scanned += 1;
        for base in bases(actual).into_iter().flatten() {
          witnesses.entry(base.as_str()).or_default().push(actual);
        }
      }
      for &actual in witnesses.get(owner).into_iter().flatten() {
        found |= visit(&mut seen, actual);
      }
    }
    found
  }
}

/// Keep a specific coordinate or unique compound name focused on the requested path.
pub(super) fn precise_lookup(term: &str, ranked: &[&str]) -> bool {
  let Some((first, rest)) = ranked.split_first() else {
    return false;
  };
  if first.eq_ignore_ascii_case(term) {
    return true;
  }
  if term.contains(char::is_whitespace) {
    return false;
  }
  let matches = |key: &str| {
    key.split_once('.').is_some_and(|(_, name)| {
      name.bytes().skip(1).any(|b| b.is_ascii_uppercase() || b == b'_') && name.eq_ignore_ascii_case(term)
    })
  };
  matches(first) && !rest.iter().any(|key| matches(key))
}

/// Resolve `Owner.field` to schema names and the field's named type.
pub(super) fn edge<'s>(schema: &'s Schema, key: &str) -> Option<(Coord<'s>, &'s str)> {
  let (owner, field) = key.split_once('.')?;
  let (owner, ty) = schema.types.get_key_value(owner)?;
  let (field, def) = fields(ty)?.get_key_value(field)?;
  Some(((owner.as_str(), field.as_str()), def.ty.inner_named_type().as_str()))
}

/// Fields from the root and the number of type conditions along the way.
fn path<'s>(parents: &Parents<'s>, mut name: &'s str, root: &str) -> (Vec<Coord<'s>>, usize) {
  let mut path = Vec::new();
  let mut fragments = 0;
  while name != root {
    let (parent, field) = parents[name];
    if let Some(field) = field {
      path.push((parent, field));
    } else {
      fragments += 1;
    }
    name = parent;
  }
  path.reverse();
  (path, fragments)
}

/// A shorter route to an interface can end at one of its implementers. Never replace
/// the interface's predecessor for other paths: those may need a different implementer.
fn route<'s>(schema: &Schema, parents: &Parents<'s>, root: &str, (owner, field): Coord<'s>) -> Vec<Coord<'s>> {
  let (direct, fragments) = path(parents, owner, root);
  if matches!(schema.types[owner], ExtendedType::Interface(_))
    && let Some(witness) = parents
      .keys()
      .copied()
      .take_while(|&t| t != owner)
      .find(|&t| matches!(schema.types[t], ExtendedType::Object(_)) && schema.is_subtype(owner, t))
  {
    let (mut via, conditions) = path(parents, witness, root);
    if parents[owner].1.is_none() || (via.len(), conditions + 1) < (direct.len(), fragments) {
      via.push((witness, field));
      return via;
    }
  }
  direct
}

fn is_composite(schema: &Schema, name: &str) -> bool {
  matches!(
    schema.types.get(name),
    Some(ExtendedType::Object(_) | ExtendedType::Interface(_) | ExtendedType::Union(_))
  )
}

/// Count a connection as one relationship, but emit every field needed to follow it.
fn items<'s>(schema: &'s Schema, ty: &'s str) -> (&'s str, [Option<Coord<'s>>; 2]) {
  let Some(page) = connection(schema, ty) else {
    return (ty, [None, None]);
  };
  if page.nodes {
    (page.item, [Some((ty, "nodes")), None])
  } else {
    (page.item, [Some((ty, "edges")), page.edge.map(|edge| (edge, "node"))])
  }
}

#[derive(Default)]
struct Chosen<'s>(IndexSet<Coord<'s>>);

impl<'s> Chosen<'s> {
  /// `None` once full, so `?` stops every loop at the cap.
  fn add(&mut self, coord: Coord<'s>) -> Option<()> {
    self.0.insert(coord);
    (self.0.len() < MAX_SELECTED).then_some(())
  }
}

struct Selection<'s> {
  schema: &'s Schema,
  ranked: &'s [&'s str],
  chosen: Chosen<'s>,
  /// Owners and composite targets of ranked fields.
  anchors: IndexSet<&'s str>,
  /// Types whose fields are all chosen.
  expanded: HashSet<&'s str>,
  /// List fields of a type as `(field, named type)`.
  wrappers: HashMap<&'s str, Vec<(&'s str, &'s str)>>,
  visits: usize,
}

impl<'s> Selection<'s> {
  fn run(&mut self, root: &'s str, parents: &Parents<'s>, focused: bool, intents: usize) -> Option<()> {
    // Reserve the first round of paths before any one topic spends the budget on neighbours.
    if intents > 1 {
      for (coord, _) in self
        .ranked
        .iter()
        .take(intents)
        .filter_map(|key| edge(self.schema, key))
      {
        for step in route(self.schema, parents, root, coord) {
          self.chosen.add(step)?;
        }
        self.chosen.add(coord)?;
      }
    }
    // A parameterless entry point (e.g. viewer) can be more useful than a lookup by ID.
    let mut roots: HashMap<&str, Vec<&str>> = HashMap::default();
    for (name, def) in fields(&self.schema.types[root]).into_iter().flatten() {
      if !def.ty.is_list() && def.arguments.is_empty() {
        roots
          .entry(def.ty.inner_named_type().as_str())
          .or_default()
          .push(name.as_str());
      }
    }
    let schema = self.schema;
    let hits = if focused { &self.ranked[..intents] } else { self.ranked };
    for ((owner, field), to) in hits.iter().filter_map(|key| edge(schema, key)) {
      if !parents.contains_key(owner) {
        continue;
      }
      let steps = route(schema, parents, root, (owner, field));
      for &step in &steps {
        self.chosen.add(step)?;
      }
      self.chosen.add((owner, field))?;
      // On a concrete route the same interface field can return a more specific record.
      if focused
        && let Some(&(witness, via)) = steps.last()
        && via == field
        && matches!(schema.types[owner], ExtendedType::Interface(_))
        && schema.is_subtype(owner, witness)
      {
        let actual = fields(&schema.types[witness]).expect("field owner")[field]
          .ty
          .inner_named_type()
          .as_str();
        if actual != to {
          self.anchor(actual)?;
        }
      }
      let Some(members) = fields(&self.schema.types[owner]) else {
        continue;
      };
      // Deprecation messages often point to a replacement on the same type.
      if let Some(reason) = members[field]
        .directives
        .get("deprecated")
        .and_then(|d| d.specified_argument_by_name("reason"))
        .and_then(|v| v.as_str())
      {
        for word in reason.split(|c: char| !c.is_ascii_alphanumeric() && c != '_') {
          if let Some((name, _)) = members.get_key_value(word) {
            self.chosen.add((owner, name.as_str()))?;
          }
        }
      }
      // Keep the relation next to a matching foreign key.
      if let Some(relation) = field.strip_suffix("Id").or_else(|| field.strip_suffix("ID"))
        && let Some(link) = members.get(relation)
        && link.arguments.is_empty()
        && !link.ty.is_list()
        && is_composite(self.schema, link.ty.inner_named_type())
      {
        self.chosen.add((owner, relation))?;
        self.anchor(link.ty.inner_named_type())?;
      }
      if let Some(children) = fields(&self.schema.types[to]) {
        // On a compact mutation payload, prefer the affected record to request metadata.
        if focused
          && owner == root
          && schema
            .root_operation(apollo_compiler::ast::OperationType::Mutation)
            .is_some_and(|name| name == root)
          && let Some((key, _)) = children
            .iter()
            .filter(|(key, child)| {
              !child.directives.has("deprecated")
                && !child.arguments.iter().any(|a| a.is_required())
                && (key.as_str() == "id" || is_composite(schema, child.ty.inner_named_type()))
                && !key.to_ascii_lowercase().contains("error")
            })
            .min_by_key(|(key, child)| (key.as_str() != "id", child.ty.is_list(), !child.arguments.is_empty()))
        {
          self.chosen.add((to, key.as_str()))?;
        }
        for arg in members[field].arguments.iter().filter(|a| a.is_required()) {
          if children.contains_key(&arg.name) {
            self.chosen.add((to, arg.name.as_str()))?;
          }
        }
      }
      if owner != root {
        if let Some(names) = roots.remove(owner) {
          for name in names.into_iter().take(3) {
            self.chosen.add((root, name))?;
          }
        }
        if !focused {
          self.anchor(owner)?;
        }
      }
      if is_composite(self.schema, to) {
        self.anchor(to)?;
        self.connection(to)?;
      }
      if focused {
        self.expand(to, true)?;
        // Keep a small result wrapper useful when its data is behind a list or another record.
        let item = items(schema, to).0;
        if item != to {
          if fields(&schema.types[item]).is_some_and(|m| m.len() > WIDE_RECORD) {
            self.page(to)?;
          }
          self.expand(item, true)?;
        }
        if let Some(children) = fields(&schema.types[item]).filter(|m| m.len() <= SMALL_RECORD) {
          for (key, child) in children {
            let target = child.ty.inner_named_type().as_str();
            if !child.arguments.iter().any(|a| a.is_required())
              && !child.directives.has("deprecated")
              && is_composite(schema, target)
            {
              self.chosen.add((item, key.as_str()))?;
              self.anchor(target)?;
            }
          }
        }
      }
    }
    if focused {
      return Some(());
    }
    let touched: Vec<_> = self.anchors.iter().copied().collect();
    for owner in std::iter::once(root).chain(touched.iter().copied()) {
      self.routes(owner)?;
    }
    for &owner in &touched {
      self.expand(owner, true)?;
    }
    for &owner in &touched {
      self.expand(owner, false)?;
    }
    // Spend spare budget on types next to chosen fields, not on disconnected matches.
    // With a single hit, expand one adjacent layer instead of the whole reachable schema.
    let adjacent = self.chosen.0.len();
    let mut next = 0;
    while let Some(&(owner, field)) = self.chosen.0.get_index(next) {
      if self.ranked.len() == 1 && next == adjacent {
        break;
      }
      let to = self.schema.types.get(owner).and_then(fields).and_then(|f| f.get(field));
      if let Some(to) = to {
        self.expand(to.ty.inner_named_type().as_str(), false)?;
      }
      next += 1;
    }
    // Flat APIs can expose related values directly alongside their record lookups.
    if !self.chosen.0.is_empty() {
      self.expand(root, true)?;
    }
    Some(())
  }

  /// Add paging details after requested fields and their concrete variants.
  fn pages(&mut self) -> Option<()> {
    for i in 0..self.anchors.len() {
      self.page(self.anchors[i])?;
    }
    Some(())
  }

  fn page(&mut self, page: &'s str) -> Option<()> {
    if let Ok(info) = self.schema.type_field(page, "pageInfo") {
      self.connection(page)?;
      completion::edge_attributes(self.schema, page, &mut self.chosen.0, true);
      self.chosen.add((page, "pageInfo"))?;
      self.anchor(info.ty.inner_named_type())?;
    }
    Some(())
  }

  /// Include small records and identifying fields early, before expanding wide objects.
  fn anchor(&mut self, ty: &'s str) -> Option<()> {
    if !self.anchors.insert(ty) {
      return Some(());
    }
    if let ExtendedType::Union(union) = &self.schema.types[ty] {
      // For a small set of small records, keep labels for every possible inline fragment.
      if union.members.len() <= 3
        && union
          .members
          .iter()
          .all(|m| fields(&self.schema.types[m.as_str()]).is_some_and(|f| f.len() <= SMALL_RECORD))
      {
        for member in &union.members {
          self.anchor(member.as_str())?;
        }
      }
      if let Some(key) = self
        .ranked
        .iter()
        .filter_map(|key| key.split_once('.'))
        .find(|(name, _)| union.members.contains(*name))
      {
        self.chosen.add(key)?;
      }
      return Some(());
    }
    let Some(members) = fields(&self.schema.types[ty]) else {
      return Some(());
    };
    for (key, field) in members {
      if field.arguments.is_empty()
        && !field.ty.is_list()
        && (members.len() <= SMALL_RECORD || key.len() <= 3 || is_label(key.as_str()))
      {
        self.chosen.add((ty, key.as_str()))?;
      }
    }
    Some(())
  }

  /// A connection alone is rarely useful. Prefer nodes, falling back to edges { node }.
  fn connection(&mut self, to: &'s str) -> Option<()> {
    let Some(members) = fields(&self.schema.types[to]).filter(|fields| fields.contains_key("pageInfo")) else {
      return Some(());
    };
    let (item, path) = items(self.schema, to);
    for coord in path.into_iter().flatten() {
      self.chosen.add(coord)?;
    }
    if item != to {
      self.anchor(item)?;
    }
    for key in ["totalCount", "count"] {
      if members.contains_key(key) {
        self.chosen.add((to, key))?;
      }
    }
    Some(())
  }

  /// Keep alternate routes between anchors, including list access through a wrapper type even when a
  /// singular route is shorter.
  fn routes(&mut self, owner: &'s str) -> Option<()> {
    let Self {
      schema,
      chosen,
      anchors,
      wrappers,
      visits,
      ..
    } = self;
    for (field, def) in schema.types.get(owner).and_then(fields).into_iter().flatten() {
      let (field, child) = (field.as_str(), def.ty.inner_named_type().as_str());
      if anchors.contains(child) {
        chosen.add((owner, field))?;
      }
      if *visits >= MAX_WRAPPER_VISITS {
        continue;
      }
      let lists = wrappers.entry(child).or_insert_with(|| {
        schema
          .types
          .get(child)
          .and_then(fields)
          .into_iter()
          .flatten()
          .take(MAX_WRAPPER_VISITS - *visits)
          .inspect(|_| *visits += 1)
          .filter(|(_, def)| def.ty.is_list())
          .map(|(g, def)| (g.as_str(), def.ty.inner_named_type().as_str()))
          .collect()
      });
      for &(list, item) in lists.iter().take(MAX_WRAPPER_VISITS - *visits) {
        *visits += 1;
        if anchors.contains(item) {
          chosen.add((owner, field))?;
          chosen.add((child, list))?;
        }
      }
    }
    Some(())
  }

  /// Add the fields of `owner`, leaf-typed fields only when `leaves` is set.
  fn expand(&mut self, owner: &'s str, leaves: bool) -> Option<()> {
    if self.expanded.contains(owner) {
      return Some(());
    }
    let schema = self.schema;
    for (field, def) in schema.types.get(owner).and_then(fields).into_iter().flatten() {
      if !leaves
        || schema
          .types
          .get(def.ty.inner_named_type())
          .is_some_and(ExtendedType::is_leaf)
      {
        self.chosen.add((owner, field.as_str()))?;
      }
    }
    if !leaves {
      self.expanded.insert(owner);
    }
    Some(())
  }
}

#[cfg(test)]
mod tests {
  use super::{ImplementerIndex, Intent, MAX_SELECTED, select};
  use apollo_compiler::Schema;

  fn keys(sdl: &str, ranked: &[&str]) -> Vec<String> {
    let schema = Schema::parse_and_validate(sdl, "graph.graphql").unwrap();
    let implementers = ImplementerIndex::new();
    let parents = super::owners(&schema, &implementers, "Query");
    let keys = select(&schema, &parents, "Query", ranked, &implementers, Intent::Text("", 1));
    keys
      .into_iter()
      .map(|(owner, field)| format!("{owner}.{field}"))
      .collect()
  }

  #[test]
  fn interface_fields_see_new_witnesses_only_on_the_next_step() {
    let schema = Schema::parse_and_validate(
      "type Query { start: Farm }
       interface Vendor { next: Vendor goods: Product }
       type Farm implements Vendor { next: Orchard goods: Apple }
       type Orchard implements Vendor { next: Shop goods: Pear }
       type Shop implements Vendor { next: Shop goods: Plum }
       union Product = Apple | Pear | Plum
       type Apple { count: Int } type Pear { count: Int } type Plum { count: Int }",
      "vendors.graphql",
    )
    .unwrap();
    let mut keep = super::reachable(&schema, "Query");
    assert!(keep(("Query", "start"), true));
    assert!(keep(("Vendor", "next"), true));
    assert!(keep(("Vendor", "goods"), true));
    assert!(keep(("Apple", "count"), true));
    assert!(keep(("Pear", "count"), true));
    assert!(!keep(("Plum", "count"), true));
  }

  #[test]
  fn keeps_paths_and_small_records_together_before_expanding_neighbours() {
    let keys = keys(
      r#"type Query { viewer: User search(q: String): [SearchResult] node(id: ID!): Node }
      type User { name: String trips: TripConnection favorite: Hotel }
      type TripConnection { nodes: [Trip!]! total: Int }
      type Trip { id: ID! hotel: Hotel status: Status }
      enum Status { OPEN CLOSED }
      union SearchResult = Hotel | Flight
      interface Node { id: ID! }
      type Hotel implements Node { id: ID! name: String rooms: [Room] }
      type Flight implements Node { id: ID! code: String }
      type Room { price: Int }
      type Orphan { x: String }"#,
      &[
        "Room.price",
        "Trip.status",
        "Flight.code",
        "Orphan.x",
        "User.name",
        "Nope.x",
        "Hotel.name",
        "Query.viewer",
      ],
    );
    // A type condition costs no field. Node wins the tie with SearchResult just as in shortest_path.
    let expected = "Query.node Hotel.rooms Room.price Query.viewer User.trips TripConnection.nodes Trip.status \
      Trip.id Trip.hotel Flight.code Flight.id User.name User.favorite Hotel.name Hotel.id Node.id TripConnection.total";
    assert_eq!(keys.join(" "), expected);
  }

  #[test]
  fn completes_a_short_search_through_a_connection_without_dropping_the_root_path() {
    let filler: String = (0..=MAX_SELECTED).map(|i| format!(" code{i}: String")).collect();
    let sdl = format!(
      "type Query {{ department: Department market: Market }}
       type Market {{ department(id: ID!): Department }}
       type Department {{ {filler} invoices: Batch }}
       type Batch {{ pageInfo: PageInfo edges: [InvoiceEdge] }}
       type PageInfo {{ hasNextPage: Boolean }}
       type InvoiceEdge {{ node: Invoice }}
       type Invoice {{ paid: Boolean }}
       type Hidden {{ paid: Boolean }}"
    );
    let schema = Schema::parse_and_validate(sdl, "wide.graphql").unwrap();
    let implementers = ImplementerIndex::new();
    let parents = super::owners(&schema, &implementers, "Query");
    let run = || {
      select(
        &schema,
        &parents,
        "Query",
        &["Query.department"],
        &implementers,
        Intent::Text("departments unpaid", 1),
      )
    };
    let selected = run();
    assert_eq!(selected, run());
    assert_eq!(selected.len(), MAX_SELECTED);
    assert_eq!(selected[0], ("Query", "department"));
    let mut path = selected.iter();
    for step in [
      ("Department", "invoices"),
      ("Batch", "edges"),
      ("InvoiceEdge", "node"),
      ("Invoice", "paid"),
    ] {
      assert!(path.any(|&coord| coord == step), "missing or misplaced {step:?}");
    }
    // Independent topics still need the fields that describe each matched relationship.
    let batch = select(
      &schema,
      &parents,
      "Query",
      &["Query.department", "Query.market"],
      &implementers,
      Intent::Text("departments unpaid market", 2),
    );
    assert_eq!(batch[..2], [("Query", "department"), ("Query", "market")]);
    assert!(batch.contains(&("Invoice", "paid")));
    let mut alternate = selected.iter();
    assert!(alternate.any(|&c| c == ("Query", "market")));
    assert!(alternate.any(|&c| c == ("Market", "department")));
    assert!(!selected.iter().any(|c| c.0 == "Hidden"));
    assert!(
      select(
        &schema,
        &parents,
        "Query",
        &[],
        &implementers,
        Intent::Text("unknown keyword", 1)
      )
      .is_empty()
    );
  }

  #[test]
  fn includes_labels_on_each_member_of_a_small_union() {
    let result = keys(
      "type Query { result: Result }
       union Result = Hotel | Flight | Car
       type Hotel { name: String } type Flight { code: String } type Car { label: String }",
      &["Query.result"],
    );
    assert_eq!(result, ["Query.result", "Hotel.name", "Flight.code", "Car.label"]);
  }

  #[test]
  fn stops_at_the_cap_after_the_root_path() {
    let fields: String = (0..=MAX_SELECTED).map(|n| format!(" f{n}: String")).collect();
    let keys = keys(&format!("type Query {{ a: A }} type A {{{fields} }}"), &["A.f599"]);
    assert_eq!(keys.len(), MAX_SELECTED);
    assert_eq!(keys[..3], ["Query.a", "A.f599", "A.f0"]);
  }

  #[test]
  fn follows_only_concrete_members_of_the_returned_interface() {
    let schema = Schema::parse_and_validate(
      "type Query { result: Choice exact: A }
       interface Choice { id: ID! }
       type A implements Choice { id: ID! text: String }
       type B implements Choice { id: ID! score: Int old: Int @deprecated fine(level: Int!): Int }",
      "choices.graphql",
    )
    .unwrap();
    let index = ImplementerIndex::new();
    let parents = super::owners(&schema, &index, "Query");
    let ranked = ["Query.result"];
    let keys = select(&schema, &parents, "Query", &ranked, &index, Intent::Text("result", 1));
    assert_eq!(keys[0], ("Query", "result"));
    assert!(keys.contains(&("A", "text")));
    assert!(keys.contains(&("B", "score")));
    assert!(!keys.contains(&("B", "old")));
    assert!(!keys.contains(&("B", "fine")));

    // A is also returned directly. A lookup for A alone cannot refine it to B.
    let ranked = ["Query.exact"];
    let keys = select(&schema, &parents, "Query", &ranked, &index, Intent::Text("exact", 1));
    assert!(!keys.iter().any(|c| c.0 == "B"));
  }

  #[test]
  fn keeps_relationship_attributes_even_when_nodes_provide_a_shorter_route() {
    let filler: String = (0..=MAX_SELECTED).map(|i| format!(" code{i}: String")).collect();
    let schema = Schema::parse_and_validate(
      format!(
        "type Query {{ roster: Roster }}
        type Roster {{ nodes: [Person] edges: [Entry] pageInfo: Info }}
        type Entry {{ node: Person cursor: String permission: String }}
        type Person {{ name: String {filler} }}
        type Info {{ next: Boolean }}"
      ),
      "roster.graphql",
    )
    .unwrap();
    let index = ImplementerIndex::new();
    let parents = super::owners(&schema, &index, "Query");
    let ranked = ["Query.roster"];
    let keys = select(
      &schema,
      &parents,
      "Query",
      &ranked,
      &index,
      Intent::Text("roster permissions", 1),
    );
    assert!(keys.contains(&("Roster", "nodes")));
    let mut path = keys.iter();
    for step in [
      ("Query", "roster"),
      ("Roster", "edges"),
      ("Entry", "node"),
      ("Entry", "cursor"),
      ("Entry", "permission"),
    ] {
      assert!(path.any(|&c| c == step), "missing or misplaced {step:?}");
    }
  }

  #[test]
  fn includes_an_alternate_link_into_a_type_reached_through_a_shared_interface() {
    let filler: String = (0..=MAX_SELECTED).map(|i| format!(" info{i}: String")).collect();
    let schema = Schema::parse_and_validate(
      format!(
        "type Query {{ node(id: ID!): Node }}
        interface Node {{ id: ID! }}
        type Delta implements Node {{ id: ID! amount: Int {filler} }}
        type Report implements Node {{ id: ID! change(date: String!): Delta }}
        type Hidden {{ field: Delta }}"
      ),
      "reports.graphql",
    )
    .unwrap();
    let index = ImplementerIndex::new();
    let parents = super::owners(&schema, &index, "Query");
    let ranked = ["Delta.amount"];
    let keys = select(
      &schema,
      &parents,
      "Query",
      &ranked,
      &index,
      Intent::Text("delta amount", 1),
    );
    assert_eq!(keys[0], ("Query", "node"));
    assert!(keys.contains(&("Report", "change")));
    assert!(!keys.iter().any(|c| c.0 == "Hidden"));
  }

  #[test]
  fn connects_matched_records_through_pages_and_named_roles() {
    let filler: String = (0..=MAX_SELECTED).map(|i| format!(" c{i}: String")).collect();
    let schema = Schema::parse_and_validate(
      format!(
        "type Query {{ store: Store vendor: Vendor }}
         type Store {{ {filler} batches(first: Int): BatchPage sellers: SellerPage }}
         type SellerPage {{ nodes: [StoreSeller] pageInfo: Info }}
         type StoreSeller {{ store: Store! owner: Vendor! }}
         type BatchPage {{ nodes: [Batch] pageInfo: Info }}
         type Batch {{ lots(first: Int): LotPage }}
         type LotPage {{ edges: [LotEdge] pageInfo: Info }}
         type LotEdge {{ node: Vendor }}
         type Info {{ next: Boolean }}
         type Vendor {{ name: String }}"
      ),
      "vendors.graphql",
    )
    .unwrap();
    let index = ImplementerIndex::new();
    let parents = super::owners(&schema, &index, "Query");
    let ranked = ["Query.store", "Query.vendor"];
    let keys = select(
      &schema,
      &parents,
      "Query",
      &ranked,
      &index,
      Intent::Text("store vendors", 1),
    );
    let mut path = keys.iter();
    for step in [
      ("Query", "store"),
      ("Store", "batches"),
      ("BatchPage", "nodes"),
      ("Batch", "lots"),
      ("LotPage", "edges"),
      ("LotEdge", "node"),
    ] {
      assert!(path.any(|&coord| coord == step), "missing or misplaced {step:?}");
    }
    let mut membership = keys.iter();
    for step in [("Store", "sellers"), ("SellerPage", "nodes"), ("StoreSeller", "owner")] {
      assert!(membership.any(|&coord| coord == step), "missing or misplaced {step:?}");
    }
  }

  #[test]
  fn labels_larger_unions_without_spending_the_budget_on_every_member() {
    let schema = Schema::parse_and_validate(
      "type Query { result: Result }
       union Result = Album | Photo | Film | Book | Artist | Museum
       type Album { name: String tracks: Int }
       type Photo { label: String width: Int }
       type Film { title: String year: Int }
       type Book { title: String @deprecated }
       type Artist { name(locale: ID!): String }
       type Museum { label: Photo postalCode: Int }",
      "catalog.graphql",
    )
    .unwrap();
    let index = ImplementerIndex::new();
    let parents = super::owners(&schema, &index, "Query");
    let ranked = ["Query.result"];
    let keys = select(&schema, &parents, "Query", &ranked, &index, Intent::Coordinates);
    assert_eq!(
      keys,
      [
        ("Query", "result"),
        ("Album", "name"),
        ("Photo", "label"),
        ("Film", "title")
      ]
    );
  }

  #[test]
  fn keeps_a_discriminator_on_a_related_type_before_unrelated_scalars() {
    let filler: String = (0..=MAX_SELECTED).map(|i| format!(" col{i}: String")).collect();
    let schema = Schema::parse_and_validate(
      format!(
        "type Query {{ shelf: Shelf }}
       type Shelf {{ owner: Owner {filler} }}
       type Owner {{ age: Int rank: Int email: String region: String level: Int score: Int kind: String }}"
      ),
      "shelves.graphql",
    )
    .unwrap();
    let index = ImplementerIndex::new();
    let parents = super::owners(&schema, &index, "Query");
    let ranked = ["Query.shelf"];
    let keys = select(&schema, &parents, "Query", &ranked, &index, Intent::Text("shelves", 1));
    let mut path = keys.iter();
    for step in [("Shelf", "owner"), ("Owner", "kind"), ("Owner", "age")] {
      assert!(path.any(|&coord| coord == step), "missing or misplaced {step:?}");
    }
  }

  #[test]
  fn matching_scalar_settings_are_reachable_through_a_singleton() {
    let filler: String = (0..MAX_SELECTED).map(|i| format!(" field{i}: Int")).collect();
    let schema = Schema::parse_and_validate(
      format!(
        "type Query {{ catalog: Catalog settings: Settings profile(id: ID!): Profile }}
      type Catalog {{ {filler} }}
      type Settings {{ currency: String a: Int b: Int c: Int d: Int e: Int f: Int }}
      type Profile {{ currency: String a: Int b: Int c: Int d: Int e: Int f: Int }}"
      ),
      "settings.graphql",
    )
    .unwrap();
    let index = ImplementerIndex::new();
    let parents = super::owners(&schema, &index, "Query");
    let ranked = ["Query.catalog"];
    let keys = select(
      &schema,
      &parents,
      "Query",
      &ranked,
      &index,
      Intent::Text("catalog currency", 1),
    );
    let mut path = keys.iter();
    assert!(path.any(|&k| k == ("Query", "settings")));
    assert!(path.any(|&k| k == ("Settings", "currency")));
    assert!(!keys.contains(&("Profile", "currency")));
  }

  #[test]
  fn spare_space_can_include_values_returned_directly_on_the_root() {
    let schema = Schema::parse_and_validate(
      "type Query { rooms: [Room] total: Int } type Room { name: String }",
      "flat.graphql",
    )
    .unwrap();
    let index = ImplementerIndex::new();
    let parents = super::owners(&schema, &index, "Query");
    let ranked = ["Query.rooms"];
    let keys = select(
      &schema,
      &parents,
      "Query",
      &ranked,
      &index,
      Intent::Text("rooms count", 1),
    );
    assert!(keys.contains(&("Query", "total")));
    let no_match = select(&schema, &parents, "Query", &[], &index, Intent::Text("missing", 1));
    assert!(no_match.is_empty());
  }

  #[test]
  fn one_ranked_field_only_backfills_the_adjacent_layer() {
    let chosen = keys(
      "type Query { products: [Product] }
       type Product { category: Category }
       type Category { name: String district: District }
       type District { unrelated: Int }",
      &["Query.products"],
    );
    assert!(chosen.iter().any(|k| k == "Category.name"));
    assert!(!chosen.iter().any(|k| k == "District.unrelated"));
  }
}
