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

//! Render a byte-bounded SDL excerpt from an operation root. The output parses as SDL
//! but is not a replacement server schema: kept types may be bare stubs.

use super::Coord;
use crate::codemode::registrar::functions::get_fields::fields;
use crate::codemode::registrar::types::schema::{field_signature, input_signature};
use apollo_compiler::Schema;
use apollo_compiler::ast::{FieldDefinition, OperationType};
use apollo_compiler::collections::{HashSet, IndexMap, IndexSet};
use apollo_compiler::schema::{EnumType, ExtendedType};
use std::fmt::{Display, Write};

type Edge<'a> = (&'a str, &'a FieldDefinition);

const ROOTS: [(OperationType, &str); 3] = [
  (OperationType::Query, "Query"),
  (OperationType::Mutation, "Mutation"),
  (OperationType::Subscription, "Subscription"),
];

/// Largest prefix of `keys` whose excerpt fits in `max_bytes`. When even the first key is too big, the
/// first root field that fits restarts the prefix, keeping only keys still reachable without the skipped
/// ones. Empty when nothing fits.
pub(super) fn fit(schema: &Schema, operation: OperationType, keys: &[Coord<'_>], max_bytes: usize) -> String {
  let Some(root) = schema.root_operation(operation) else {
    return String::new();
  };
  let edges: Vec<Edge<'_>> = keys
    .iter()
    .filter_map(|&(owner, name)| {
      let (owner, ty) = schema.types.get_key_value(owner)?;
      let field: &FieldDefinition = fields(ty)?.get(name)?;
      Some((owner.as_str(), field))
    })
    .collect();
  let excerpt = Excerpt {
    schema,
    root: root.as_str(),
    budget: max_bytes,
  };
  if let Some(sdl) = excerpt.largest(&edges) {
    return sdl;
  }
  (1..edges.len())
    .filter(|&start| edges[start].0 == excerpt.root)
    .find(|&start| excerpt.render(&edges[start..=start]).is_some())
    .and_then(|start| excerpt.largest(&reachable(schema, excerpt.root, &edges[start..])))
    .unwrap_or_default()
}

/// Keys whose owner is the root, the output of an earlier kept key, or a possible type of one.
fn reachable<'a>(schema: &'a Schema, root: &'a str, edges: &[Edge<'a>]) -> Vec<Edge<'a>> {
  let mut seen: HashSet<&str> = HashSet::default();
  seen.insert(root);
  let mut kept = Vec::new();
  for &(owner, field) in edges {
    let ty = schema.types.get(owner);
    let bases = match ty {
      Some(ExtendedType::Object(o)) => Some(&o.implements_interfaces),
      Some(ExtendedType::Interface(i)) => Some(&i.implements_interfaces),
      _ => None,
    };
    if !seen.contains(owner) && !bases.into_iter().flatten().any(|b| seen.contains(b.as_str())) {
      continue;
    }
    seen.insert(owner);
    let to = field.ty.inner_named_type().as_str();
    seen.insert(to);
    if let Some(ExtendedType::Union(u)) = schema.types.get(to) {
      seen.extend(u.members.iter().map(|m| m.as_str()));
    }
    kept.push((owner, field));
  }
  kept
}

struct Excerpt<'a> {
  schema: &'a Schema,
  root: &'a str,
  budget: usize,
}

impl<'a> Excerpt<'a> {
  /// Every extra key only adds types and lines at a fixed budget, so the size is monotone in the prefix.
  fn largest(&self, edges: &[Edge<'a>]) -> Option<String> {
    let (mut lo, mut hi, mut best) = (0, edges.len(), None);
    while lo < hi {
      let mid = lo + (hi - lo).div_ceil(2);
      match self.render(&edges[..mid]) {
        Some(sdl) => (lo, best) = (mid, Some(sdl)),
        None => hi = mid - 1,
      }
    }
    best
  }

  /// `None` as soon as the excerpt exceeds the budget.
  fn render(&self, edges: &[Edge<'a>]) -> Option<String> {
    let mut kept: IndexMap<&str, Vec<&FieldDefinition>> = IndexMap::default();
    let mut types: IndexSet<&str> = IndexSet::default();
    types.insert(self.root);
    for &(owner, field) in edges {
      types.insert(owner);
      types.insert(field.ty.inner_named_type().as_str());
      types.extend(field.arguments.iter().map(|a| a.ty.inner_named_type().as_str()));
      kept.entry(owner).or_default().push(field);
    }
    self.close(&mut types);

    let mut out = String::new();
    self.declaration(&mut out, &types);
    for &name in &types {
      let Some(ty) = self.schema.types.get(name).filter(|t| !t.is_built_in()) else {
        continue;
      };
      if !out.is_empty() {
        out.push('\n');
      }
      self.definition(&mut out, name, ty, &types, kept.get(name).map_or(&[], Vec::as_slice));
      out.push('\n');
      if out.len() > self.budget {
        return None;
      }
    }
    Some(out)
  }

  /// Union members and required input fields are needed for the excerpt to stay usable.
  fn close(&self, types: &mut IndexSet<&'a str>) {
    let mut i = 0;
    while let Some(&name) = types.get_index(i) {
      i += 1;
      match self.schema.types.get(name) {
        Some(ExtendedType::Union(u)) => types.extend(u.members.iter().map(|m| m.as_str())),
        Some(ExtendedType::InputObject(input)) => types.extend(
          input
            .fields
            .values()
            .filter(|f| f.is_required())
            .map(|f| f.ty.inner_named_type().as_str()),
        ),
        _ => {}
      }
    }
  }

  /// Declare roots unless the default type names already imply exactly the schema's roots, so a kept
  /// type that happens to be called `Mutation` is not read as one.
  fn declaration(&self, out: &mut String, types: &IndexSet<&str>) {
    let implied = ROOTS.iter().all(|&(op, default)| {
      let real = self.schema.root_operation(op).map(|r| r.as_str());
      let shown = real.filter(|r| types.contains(r));
      shown.is_none_or(|r| r == default) && (!types.contains(default) || real == Some(default))
    });
    if implied {
      return;
    }
    out.push_str("schema {");
    for (op, _) in ROOTS {
      if let Some(real) = self.schema.root_operation(op).filter(|r| types.contains(r.as_str())) {
        let _ = write!(out, " {op}: {real}");
      }
    }
    out.push_str(" }\n");
  }

  fn definition(
    &self,
    out: &mut String,
    name: &str,
    ty: &ExtendedType,
    types: &IndexSet<&str>,
    kept: &[&FieldDefinition],
  ) {
    match ty {
      ExtendedType::Scalar(_) => {
        let _ = write!(out, "scalar {name}");
      }
      ExtendedType::Union(u) => {
        let _ = write!(out, "union {name} =");
        for (i, member) in u.members.iter().enumerate() {
          out.push_str(if i == 0 { " " } else { " | " });
          out.push_str(member.as_str());
        }
      }
      ExtendedType::Enum(e) => {
        let _ = write!(out, "enum {name}");
        // A large enum would crowd out fields, so it stays a bare stub.
        if enum_fits(e, name, self.budget / 3) {
          body(out, e.values.keys());
        }
      }
      ExtendedType::InputObject(input) => {
        let _ = write!(out, "input {name}");
        let required = input.fields.values().filter(|f| f.is_required());
        body(out, required.map(|f| input_signature(f)));
      }
      ExtendedType::Object(_) | ExtendedType::Interface(_) => {
        let (keyword, bases) = match ty {
          ExtendedType::Object(o) => ("type", &o.implements_interfaces),
          ExtendedType::Interface(i) => ("interface", &i.implements_interfaces),
          _ => unreachable!(),
        };
        let _ = write!(out, "{keyword} {name}");
        let bases = bases.iter().filter(|b| types.contains(b.as_str()));
        for (i, base) in bases.enumerate() {
          out.push_str(if i == 0 { " implements " } else { " & " });
          out.push_str(base.as_str());
        }
        body(out, kept.iter().map(|f| field_signature(f)));
      }
    }
  }
}

/// Whether `enum Name { ... }` with every value fits in `limit` bytes, without rendering it.
fn enum_fits(e: &EnumType, name: &str, limit: usize) -> bool {
  let mut size = "enum  {\n}".len() + name.len();
  e.values.keys().all(|value| {
    size += value.len() + 3;
    size <= limit
  }) && size <= limit
}

fn body<T: Display>(out: &mut String, lines: impl IntoIterator<Item = T>) {
  let mut lines = lines.into_iter().peekable();
  if lines.peek().is_none() {
    return;
  }
  out.push_str(" {\n");
  for line in lines {
    let _ = writeln!(out, "  {line}");
  }
  out.push('}');
}

#[cfg(test)]
mod tests {
  use super::*;
  use apollo_compiler::ast::Document;

  const SDL: &str = r#"
    schema { query: Root mutation: Mutation }
    scalar Date
    interface Node { id: ID! }
    interface Named implements Node { id: ID! name: String }
    type Hotel implements Node & Named { id: ID! name: String opened: Date rooms(filter: RoomFilter, first: Int = 10): [Room!]! }
    type Room { id: ID! kind: Kind price: Float }
    enum Kind { SINGLE DOUBLE }
    union Result = Hotel | Room
    input RoomFilter { range: Range! nested: RoomFilter note: String = "x" }
    input Range { from: Date! to: Date }
    type Root { hotel(id: ID!): Hotel search(q: String = "a"): [Result!]! node(id: ID!): Node }
    type Mutation { book(id: ID!): Room }
  "#;

  fn schema() -> Schema {
    parse(SDL)
  }

  fn parse(sdl: &str) -> Schema {
    Schema::parse_and_validate(sdl, "test.graphql").unwrap().into_inner()
  }

  const KEYS: &[Coord<'static>] = &[
    ("Root", "hotel"),
    ("Hotel", "rooms"),
    ("Room", "kind"),
    ("Hotel", "opened"),
    ("Root", "search"),
  ];

  #[test]
  fn renders_parseable_excerpt_with_dependencies() {
    let sdl = fit(&schema(), OperationType::Query, KEYS, 16_000);
    assert_eq!(
      sdl,
      r#"schema { query: Root }

type Root {
  hotel(id: ID!): Hotel
  search(q: String = "a"): [Result!]!
}

type Hotel {
  rooms(filter: RoomFilter, first: Int = 10): [Room!]!
  opened: Date
}

type Room {
  kind: Kind
}

input RoomFilter {
  range: Range!
}

enum Kind {
  SINGLE
  DOUBLE
}

scalar Date

union Result = Hotel | Room

input Range {
  from: Date!
}
"#
    );
    Document::parse(&sdl, "excerpt.graphql").unwrap();
  }

  #[test]
  fn keeps_retained_interfaces_and_default_roots() {
    let keys = [("Mutation", "book"), ("Hotel", "id"), ("Named", "name")];
    let sdl = fit(&schema(), OperationType::Mutation, &keys, 16_000);
    assert!(!sdl.contains("schema {"));
    assert!(sdl.contains("type Hotel implements Named {\n  id: ID!\n}"), "{sdl}");
    assert!(sdl.contains("interface Named {\n  name: String\n}"), "{sdl}");
    Document::parse(&sdl, "excerpt.graphql").unwrap();
  }

  #[test]
  fn declares_roots_when_a_kept_type_has_another_roots_default_name() {
    let schema = parse("schema { query: Query } type Query { m: Mutation } type Mutation { x: Int }");
    let sdl = fit(&schema, OperationType::Query, &[("Query", "m")], 16_000);
    assert_eq!(
      sdl,
      "schema { query: Query }\n\ntype Query {\n  m: Mutation\n}\n\ntype Mutation\n"
    );
    // A real mutation root reached from the query root is implied by its name.
    let schema = parse("type Query { m: Mutation } type Mutation { x: Int }");
    let sdl = fit(&schema, OperationType::Query, &[("Query", "m")], 16_000);
    assert!(sdl.starts_with("type Query {"), "{sdl}");
    // Every shown root is declared once any root needs declaring.
    let schema = parse(&format!("{SDL} extend type Room {{ root: Root }}"));
    let sdl = fit(
      &schema,
      OperationType::Mutation,
      &[("Mutation", "book"), ("Room", "root")],
      16_000,
    );
    assert!(
      sdl.starts_with("schema { query: Root mutation: Mutation }\n\n"),
      "{sdl}"
    );
  }

  #[test]
  fn falls_back_to_the_next_root_field_that_fits_without_disconnected_types() {
    let heavy = "x".repeat(200);
    let schema = parse(&format!(
      r#"type Query {{ heavy(arg: String = "{heavy}"): Hotel light: Int }} type Hotel {{ name: String }}"#
    ));
    let keys = [("Query", "heavy"), ("Hotel", "name"), ("Query", "light")];
    let sdl = fit(&schema, OperationType::Query, &keys, 100);
    assert_eq!(sdl, "type Query {\n  light: Int\n}\n");
    assert_eq!(fit(&schema, OperationType::Query, &keys[..2], 100), "");
  }

  #[test]
  fn large_enums_become_stubs_so_two_intents_fit() {
    let values: String = (0..30).map(|n| format!(" C{n:02}")).collect();
    let schema = parse(&format!(
      "type Query {{ hotels(country: Country): Hotel license: License }} type Hotel {{ name: String }} \
       type License {{ spdx: String }} enum Country {{{values} }}"
    ));
    let keys = [
      ("Query", "hotels"),
      ("Hotel", "name"),
      ("Query", "license"),
      ("License", "spdx"),
    ];
    let sdl = fit(&schema, OperationType::Query, &keys, 250);
    assert!(sdl.len() <= 250);
    assert!(sdl.contains("\nenum Country\n") && !sdl.contains("C00"), "{sdl}");
    assert!(sdl.contains("name: String") && sdl.contains("spdx: String"), "{sdl}");
    Document::parse(&sdl, "excerpt.graphql").unwrap();
    // The same enum is listed in full when the budget can afford it.
    assert!(fit(&schema, OperationType::Query, &keys, 1_000).contains("  C29\n}"));
  }

  #[test]
  fn fits_largest_prefix_within_exact_budget() {
    let schema = schema();
    let full = fit(&schema, OperationType::Query, KEYS, 16_000);
    assert_eq!(fit(&schema, OperationType::Query, KEYS, full.len()), full);
    let smaller = fit(&schema, OperationType::Query, KEYS, full.len() - 1);
    assert!(smaller.len() < full.len() && !smaller.is_empty());
    assert_eq!(smaller, fit(&schema, OperationType::Query, &KEYS[..4], 16_000));
    for budget in 1..=full.len() {
      let sdl = fit(&schema, OperationType::Query, KEYS, budget);
      assert!(sdl.len() <= budget);
      if !sdl.is_empty() {
        Document::parse(&sdl, "excerpt.graphql").unwrap();
      }
    }
  }

  #[test]
  fn empty_when_nothing_fits() {
    let schema = schema();
    assert_eq!(fit(&schema, OperationType::Query, &[], 16_000), "");
    assert_eq!(fit(&schema, OperationType::Query, KEYS, 1), "");
    assert_eq!(fit(&schema, OperationType::Subscription, KEYS, 16_000), "");
    assert_eq!(fit(&schema, OperationType::Query, &[("Nope", "x")], 16_000), "");
  }
}
