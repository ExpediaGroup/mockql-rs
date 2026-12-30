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

//! Complete plausible paths around a prefix of highly ranked fields.

use super::{
  Coord, ImplementerIndex, MAX_SELECTED, MAX_WRAPPER_VISITS, Parents, SMALL_RECORD, connection, fields, items, route,
};
use apollo_compiler::Schema;
use apollo_compiler::collections::{HashMap, HashSet, IndexSet};
use apollo_compiler::schema::{ExtendedType, Implementers};

const MAX_VARIANTS: usize = 5;
const PREFIX: usize = 320;
const PREFIX_UNITS: usize = 768;

/// Only expand concrete choices of a declared return type. Refining from a concrete
/// object to an interface does not make the other implementers reachable.
fn small_interface<'s>(index: &'s ImplementerIndex, parents: &Parents<'_>, name: &str) -> Option<&'s Implementers> {
  // A terminal refinement through one concrete witness cannot lead to other implementers.
  parents.get(name)?.1?;
  index
    .get()?
    .get(name)
    .filter(|i| (1..=MAX_VARIANTS).contains(&i.objects.len()))
}

pub(super) fn variants<'s>(
  schema: &'s Schema,
  index: &'s ImplementerIndex,
  parents: &Parents<'_>,
  ranked: IndexSet<Coord<'s>>,
) -> IndexSet<Coord<'s>> {
  let mut out = IndexSet::default();
  let mut expanded = HashSet::default();
  // Keep the leading paths ahead of siblings regardless of declaration order.
  let mut budget = 64;
  out.extend(ranked.iter().take(PREFIX - budget).copied());
  for (owner, key) in ranked {
    out.insert((owner, key));
    if budget == 0 {
      continue;
    }
    let ty = fields(&schema.types[owner]).expect("field owner")[key]
      .ty
      .inner_named_type()
      .as_str();
    if !parents.contains_key(ty) || !expanded.insert(ty) {
      continue;
    }
    let mut add = |name: &'s str, labels: bool| {
      if let Some(members) = fields(&schema.types[name]).filter(|m| m.len() <= SMALL_RECORD) {
        for (key, field) in members {
          if budget == 0 {
            break;
          }
          if labels
            && (!matches!(key.as_str(), "name" | "label" | "title")
              || !schema.types[field.ty.inner_named_type()].is_leaf())
          {
            continue;
          }
          if field.arguments.is_empty() && !field.directives.has("deprecated") && out.insert((name, key.as_str())) {
            budget -= 1;
          }
        }
      }
    };
    match &schema.types[ty] {
      // A wider union already declares every member. Give agents a scalar to select where possible.
      ExtendedType::Union(u) if u.members.len() <= SMALL_RECORD => {
        for member in &u.members {
          add(member.as_str(), u.members.len() > MAX_VARIANTS);
        }
      }
      ExtendedType::Interface(_) => {
        if let Some(group) = small_interface(index, parents, ty) {
          for member in &group.objects {
            add(member.as_str(), false);
          }
        }
      }
      _ => (),
    }
  }
  out
}

/// A connection's nodes omit attributes of the relationship itself.
pub(super) fn edge_attributes<'s>(schema: &'s Schema, ty: &'s str, keep: &mut IndexSet<Coord<'s>>, primary: bool) {
  let Some(edge) = connection(schema, ty).and_then(|page| page.edge) else {
    return;
  };
  let members = fields(&schema.types[edge]).expect("connection edge");
  if primary {
    keep.extend([(ty, "edges"), (edge, "node")]);
    if members.contains_key("cursor") {
      keep.insert((edge, "cursor"));
    }
  }
  for (key, _) in members
    .iter()
    .take(SMALL_RECORD)
    .filter(|(k, f)| {
      !matches!(k.as_str(), "node" | "cursor")
        && f.arguments.is_empty()
        && !f.directives.has("deprecated")
        && schema.types[f.ty.inner_named_type()].is_leaf()
    })
    .take(6)
  {
    keep.extend([(ty, "edges"), (edge, "node"), (edge, key.as_str())]);
  }
}

/// Keep a small child record useful even when only the link was ranked.
fn details<'s>(schema: &'s Schema, item: &'s str, keep: &mut IndexSet<Coord<'s>>, remaining: &mut usize) {
  let Some(members) = fields(&schema.types[item]).filter(|m| m.len() <= 6) else {
    return;
  };
  for (key, f) in members {
    if *remaining == 0 {
      break;
    }
    if f.arguments.is_empty()
      && !f.directives.has("deprecated")
      && schema.types[f.ty.inner_named_type()].is_leaf()
      && keep.insert((item, key.as_str()))
    {
      *remaining -= 1;
    }
  }
}

struct Candidate<'s> {
  field: Coord<'s>,
  ty: &'s str,
  item: &'s str,
  child: Option<Coord<'s>>,
  cost: f64,
  score: f64,
}

fn terms(question: &str) -> Vec<&str> {
  question
    .split(|c: char| !c.is_ascii_alphanumeric())
    .filter(|s| s.len() >= 3)
    .map(|s| {
      s.strip_prefix("un")
        .filter(|w| w.len() >= 4)
        .or_else(|| s.strip_suffix('s').filter(|w| w.len() >= 3))
        .unwrap_or(s)
    })
    .collect()
}

fn matches(name: &str, words: &[&str]) -> bool {
  let lower = name.to_ascii_lowercase();
  words.iter().any(|word| lower.contains(word))
}

/// Keep the best paths in order, then use the remaining space for alternate routes
/// and fields that explain parts of the request missing from the initial match.
pub(super) fn complete<'s>(
  schema: &'s Schema,
  index: &'s ImplementerIndex,
  parents: &Parents<'s>,
  root: &'s str,
  ranked: IndexSet<Coord<'s>>,
  question: &str,
) -> Vec<Coord<'s>> {
  if ranked.len() <= PREFIX {
    return ranked.into_iter().collect();
  }
  let mut keep = IndexSet::default();
  let mut seen = HashSet::default();
  let mut records = IndexSet::default();
  let mut links = HashMap::<&str, usize>::default();
  // Wide signatures consume the prefix faster than a scalar field.
  let mut size = 0;
  for &(owner, key) in ranked.iter().take(PREFIX) {
    let field = &fields(&schema.types[owner]).expect("selected field owner")[key];
    size += 1 + field.arguments.len();
    if size > PREFIX_UNITS {
      break;
    }
    keep.insert((owner, key));
    let ty = field.ty.inner_named_type().as_str();
    seen.insert(ty);
    seen.extend(field.arguments.iter().map(|a| a.ty.inner_named_type().as_str()));
    if owner.ends_with("Connection") || owner.ends_with("Edge") {
      continue;
    }
    records.insert(owner);
    if !schema.types[ty].is_leaf() {
      *links.entry(items(schema, ty).0).or_default() += 1;
    }
  }
  let prefix = keep.len();
  if prefix == 0 {
    return ranked.into_iter().take(MAX_SELECTED).collect();
  }
  let mut extras = 32;
  for &(owner, key) in ranked.iter().take(prefix) {
    let ty = fields(&schema.types[owner]).expect("selected field owner")[key]
      .ty
      .inner_named_type()
      .as_str();
    edge_attributes(schema, ty, &mut keep, true);
    if items(schema, ty).0 == ty {
      details(schema, ty, &mut keep, &mut extras);
    }
  }

  // Keep entry points into a matched record, including lists that pass through a connection.
  let roots = fields(&schema.types[root]).expect("operation root");
  for (name, _) in roots
    .iter()
    .filter(|(_, field)| {
      let item = items(schema, field.ty.inner_named_type()).0;
      records.contains(item) || links.contains_key(item)
    })
    .take(128)
  {
    keep.insert((root, name.as_str()));
  }

  let terms = terms(question);
  let mut owners = records.clone();
  for (&name, &(from, field)) in parents {
    // A root interface can provide a direct entry to a concrete relationship.
    let member = field.is_none() && seen.contains(from) && parents[from].0 == root;
    if from == root || links.contains_key(name) || member {
      owners.insert(name);
    }
  }
  let mut support = links.clone();
  let mut pairs = HashSet::default();
  let mut remaining = MAX_WRAPPER_VISITS;
  let mut visits = MAX_WRAPPER_VISITS;
  let mut candidates = Vec::new();
  for owner in owners {
    if remaining == 0 {
      break;
    }
    let Some(members) = fields(&schema.types[owner]) else {
      continue;
    };
    let alternate = !records.contains(owner) && !links.contains_key(owner);
    // A singleton lookup can expose settings on a record that no search term names.
    let singleton = alternate
      && parents.get(owner).is_some_and(|&(from, via)| {
        from == root
          && via.is_some_and(|key| {
            let entry = &roots[key];
            entry.arguments.is_empty() && !entry.ty.is_list() && !entry.directives.has("deprecated")
          })
      });
    let lower = owner.to_ascii_lowercase();
    let other: Vec<_> = terms.iter().copied().filter(|s| !lower.contains(s)).collect();
    let matched = owner != root && !other.is_empty() && other.len() < terms.len();
    for (key, field) in members.iter().take(remaining) {
      remaining -= 1;
      let name = key.as_str();
      let ty = field.ty.inner_named_type().as_str();
      let item = items(schema, ty).0;
      let leaf = schema.types[ty].is_leaf();
      if !leaf && records.contains(owner) && owner != root && item != owner {
        *support.entry(item).or_default() += 1;
        pairs.insert((owner, item));
      }
      let bridge = !leaf && owner != item && (records.contains(item) || links.contains_key(item));
      if keep.contains(&(owner, name)) {
        continue;
      }
      let named = matches(name, &terms);
      if alternate
        && !bridge
        && !(singleton && named && leaf && field.arguments.is_empty() && !field.directives.has("deprecated"))
      {
        continue;
      }
      // Leave unrelated scalars on very wide types for the final backfill.
      if leaf && members.len() > PREFIX && !named {
        continue;
      }
      // A broad root interface can have thousands of members. Only take links back
      // to the leading records from an otherwise unrelated implementer.
      if alternate && parents[owner].0 != root && !records.iter().take(3).any(|&r| r == item) {
        continue;
      }

      // Prefer a value matching another term over an indirect path to a small interface.
      let indirect = owner != root && field.arguments.is_empty();
      let (mut value, mut via) = (None, None);
      // A page of join records can link two matched types through a second page or a named role.
      let join =
        ty != item && !records.contains(item) && fields(&schema.types[item]).is_some_and(|m| m.len() <= SMALL_RECORD);
      if (matched || indirect || join) && !leaf && item != owner {
        for (key, child) in fields(&schema.types[item]).into_iter().flatten().take(visits) {
          visits -= 1;
          if child.directives.has("deprecated") {
            continue;
          }
          let end = child.ty.inner_named_type().as_str();
          let coord = (item, key.as_str());
          if via.is_none()
            && (indirect && child.arguments.is_empty() && small_interface(index, parents, end).is_some()
              || join && {
                let target = items(schema, end).0;
                target != owner
                  && records.contains(target)
                  && (target != end || item.starts_with(owner) && super::is_label(key.as_str()))
              })
          {
            via = Some(coord);
          }
          if matched && value.is_none() && schema.types[end].is_leaf() && !keep.contains(&coord) && matches(key, &other)
          {
            value = Some(coord);
          }
          if (!matched || value.is_some()) && (!(indirect || join) || via.is_some()) {
            break;
          }
        }
      }
      let reuse = match &schema.types[ty] {
        ExtendedType::Enum(_) if seen.contains(ty) => 2.0,
        t if bridge || !t.is_built_in() && seen.contains(ty) => 1.0,
        _ => 0.0,
      };
      let prior = ranked
        .get_index_of(&(owner, name))
        .map_or(0.0, |i| 100.0 / (100 + i - prefix) as f64);
      let mut score = 0.5 + 6.0 * prior + reuse;
      if owner == root && matches!(&schema.types[item], ExtendedType::Union(_)) {
        score += 5.0;
      }
      if small_interface(index, parents, item).is_some() {
        score += 1.0;
      }
      if via.is_some() {
        score += 4.0;
      }
      if alternate {
        score += 4.0;
      }
      if value.is_some() {
        score += 5.0 / (1.0 + 0.1 * field.arguments.len() as f64);
      }
      if named || !leaf && matches(item, &terms) {
        score += 2.0;
      }
      if !name.bytes().any(|b| b.is_ascii_uppercase() || b == b'_') {
        score += 1.0;
      }
      if leaf && field.arguments.is_empty() {
        score += if matches!(name, "type" | "kind" | "state" | "status") {
          6.0
        } else {
          1.0
        };
      }
      if field.directives.has("deprecated") {
        score *= 0.4;
      }
      let cost = 1.0 + 0.05 * field.arguments.len() as f64;
      candidates.push(Candidate {
        field: (owner, name),
        ty,
        item,
        child: value.or(via),
        cost,
        score,
      });
    }
  }
  // Reciprocal links and several incoming paths are evidence for the same record.
  for candidate in &mut candidates {
    let (owner, _) = candidate.field;
    if pairs.contains(&(candidate.item, owner)) {
      candidate.score += 3.0;
    }
    let count = support.get(owner).copied().unwrap_or_default();
    let position = records.get_index_of(owner);
    candidate.score /= candidate.cost;
    candidate.score *= 1.0 + 0.5 * (count as f64).ln_1p() + position.map_or(0.0, |i| 10.0 / (10 + i) as f64);
  }
  let order = |a: &Candidate<'_>, b: &Candidate<'_>| b.score.total_cmp(&a.score).then_with(|| a.field.cmp(&b.field));
  if candidates.len() > PREFIX {
    candidates.select_nth_unstable_by(PREFIX, order);
    candidates.truncate(PREFIX);
  }
  candidates.sort_unstable_by(order);
  for candidate in candidates {
    if keep.len() >= MAX_SELECTED {
      break;
    }
    let owner = candidate.field.0;
    if !records.contains(owner) && seen.insert(owner) {
      keep.extend(route(schema, parents, root, candidate.field));
    }
    keep.insert(candidate.field);
    keep.extend(items(schema, candidate.ty).1.into_iter().flatten());
    if let Some((owner, key)) = candidate.child {
      keep.insert((owner, key));
      let ty = fields(&schema.types[owner]).expect("child owner")[key]
        .ty
        .inner_named_type();
      keep.extend(items(schema, ty).1.into_iter().flatten());
    }
    edge_attributes(schema, candidate.ty, &mut keep, false);
    details(schema, candidate.item, &mut keep, &mut extras);
    seen.insert(candidate.item);
  }
  keep.extend(ranked.into_iter().skip(prefix));
  keep.into_iter().take(MAX_SELECTED).collect()
}
