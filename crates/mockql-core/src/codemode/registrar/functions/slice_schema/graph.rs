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

use super::super::{
  ImplementerIndex,
  get_fields::fields,
  shortest_path::{Parents, predecessors},
};
use super::Coord;
use apollo_compiler::Schema;
use apollo_compiler::collections::{HashMap, HashSet, IndexSet};
use apollo_compiler::schema::ExtendedType;

/// Callers render a prefix, so stopping here keeps an exact prefix of the unbounded order.
const MAX_SELECTED: usize = 512;
/// Ranked fields added before each expansion round.
const CHUNK: usize = 12;
/// Field visits spent finding list wrappers across all rounds.
const MAX_WRAPPER_VISITS: usize = 1 << 16;

pub(super) fn owners<'s>(schema: &'s Schema, implementers: &'s ImplementerIndex, root: &'s str) -> Parents<'s> {
  let mut parents = predecessors(schema, implementers, root, None);
  // An interface is also reachable through a concrete witness. Only add these terminal
  // refinements after traversal: they must not make unrelated implementers reachable.
  let mut i = 0;
  while let Some((&owner, _)) = parents.get_index(i) {
    i += 1;
    if let ExtendedType::Object(obj) = &schema.types[owner] {
      for interface in &obj.implements_interfaces {
        parents.entry(interface.as_str()).or_insert((owner, None));
      }
    }
  }
  parents
}

pub(super) fn select<'s>(
  schema: &'s Schema,
  parents: &Parents<'s>,
  root: &'s str,
  ranked: &'s [String],
) -> Vec<Coord<'s>> {
  let edges: Vec<_> = ranked
    .iter()
    .filter_map(|key| edge(schema, key))
    .filter(|((owner, _), _)| parents.contains_key(owner))
    .collect();
  let mut selection = Selection {
    schema,
    chosen: Chosen::default(),
    anchors: IndexSet::default(),
    expanded: HashSet::default(),
    wrappers: HashMap::default(),
    visits: 0,
  };
  // `None` only means the cap was reached.
  let _ = selection.run(root, parents, &edges);
  selection.chosen.0.into_iter().collect()
}

/// Resolve `Owner.field` to schema names and the field's named type.
fn edge<'s>(schema: &'s Schema, key: &str) -> Option<(Coord<'s>, &'s str)> {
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
  fn run(&mut self, root: &'s str, parents: &Parents<'s>, edges: &[(Coord<'s>, &'s str)]) -> Option<()> {
    for chunk in edges.chunks(CHUNK) {
      for &((owner, field), to) in chunk {
        for step in route(self.schema, parents, root, (owner, field)) {
          self.chosen.add(step)?;
        }
        self.chosen.add((owner, field))?;
        if owner != root {
          self.anchors.insert(owner);
        }
        if is_composite(self.schema, to) {
          self.anchors.insert(to);
        }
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
    }
    // Spend spare budget on types next to chosen fields, not on disconnected matches.
    let mut next = 0;
    while let Some(&(owner, field)) = self.chosen.0.get_index(next) {
      let to = self.schema.types.get(owner).and_then(fields).and_then(|f| f.get(field));
      if let Some(to) = to {
        self.expand(to.ty.inner_named_type().as_str(), false)?;
      }
      next += 1;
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
  use super::{ImplementerIndex, MAX_SELECTED, select};
  use apollo_compiler::Schema;

  fn keys(sdl: &str, ranked: &[&str]) -> Vec<String> {
    let schema = Schema::parse_and_validate(sdl, "graph.graphql").unwrap();
    let ranked: Vec<_> = ranked.iter().map(|key| key.to_string()).collect();
    let implementers = ImplementerIndex::new();
    let parents = super::owners(&schema, &implementers, "Query");
    let keys = select(&schema, &parents, "Query", &ranked);
    keys
      .into_iter()
      .map(|(owner, field)| format!("{owner}.{field}"))
      .collect()
  }

  #[test]
  fn orders_root_paths_then_routes_wrappers_leaves_and_neighbours() {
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
      Flight.code User.name Hotel.name Trip.hotel User.favorite Trip.id Flight.id Hotel.id Node.id TripConnection.total";
    assert_eq!(keys.join(" "), expected);
  }

  #[test]
  fn stops_at_the_cap_after_the_root_path() {
    let fields: String = (0..600).map(|n| format!(" f{n}: String")).collect();
    let keys = keys(&format!("type Query {{ a: A }} type A {{{fields} }}"), &["A.f599"]);
    assert_eq!(keys.len(), MAX_SELECTED);
    assert_eq!(keys[..3], ["Query.a", "A.f599", "A.f0"]);
  }
}
