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

use super::super::{ScriptResult, get_fields::fields};
use apollo_compiler::Schema;
use apollo_compiler::collections::IndexMap;
use apollo_compiler::schema::ExtendedType;
use rhai::Dynamic;
use std::cmp::Reverse;
use std::collections::BinaryHeap;

pub(super) fn shortest_path(
  schema: &Schema,
  implementers: &super::super::ImplementerIndex,
  from: &str,
  to: &str,
) -> ScriptResult<Dynamic> {
  for name in [from, to] {
    if !schema.types.contains_key(name) {
      return Err(format!("shortest_path: schema has no type named `{name}`").into());
    }
  }
  let previous = predecessors(schema, implementers, from, Goal::Type(to));
  if !previous.contains_key(to) {
    return Ok(Dynamic::UNIT);
  }
  let mut name = to;
  let mut path = Vec::new();
  while name != from {
    let (parent, field) = previous[name];
    path.push(field.map_or_else(|| format!("... on {name}"), str::to_owned));
    name = parent;
  }
  Ok(Dynamic::from_iter(path.into_iter().rev()))
}

/// Ordered by fewest selected fields, then fewest type conditions (`None`).
pub(in super::super) type Parents<'s> = IndexMap<&'s str, (&'s str, Option<&'s str>)>;

pub(in super::super) enum Goal<'s> {
  Type(&'s str),
  Slice,
  Examples,
}

/// Find a target or collect reachable owners. Drafts need a live concrete route.
pub(in super::super) fn predecessors<'s>(
  schema: &'s Schema,
  implementers: &'s super::super::ImplementerIndex,
  from: &'s str,
  goal: Goal<'s>,
) -> Parents<'s> {
  let to = if let Goal::Type(t) = goal { Some(t) } else { None };
  let examples = matches!(goal, Goal::Examples);
  let abstract_target = to.filter(|&t| matches!(schema.types[t], ExtendedType::Interface(_) | ExtendedType::Union(_)));
  let mut queue = BinaryHeap::from([Reverse((false, 0usize, 0usize, 0usize, from, from, None::<&str>))]);
  let mut previous = Parents::default();
  while let Some(Reverse((retired, depth, required, fragments, mut name, parent, field))) = queue.pop() {
    // A shared object proves overlap: refine directly to the target instead of using two fragments.
    if field.is_none()
      && name != from
      && let Some(target) = abstract_target.filter(|t| schema.is_subtype(t, name))
    {
      name = target;
    }
    if previous.contains_key(name) {
      continue;
    }
    if examples
      && schema.types[name].is_interface()
      && implementers
        .get_or_init(|| schema.implementers_map())
        .get(name)
        .is_none_or(|i| i.objects.is_empty())
    {
      continue;
    }
    previous.insert(name, (parent, field));
    if Some(name) == to {
      break;
    }
    let ty = &schema.types[name];
    match ty {
      // Only refine to the requested abstract type: expanding its other members would invent paths.
      ExtendedType::Object(_) => {
        if let Some(target) = abstract_target.filter(|t| schema.is_subtype(t, name)) {
          queue.push(Reverse((retired, depth, required, fragments + 1, target, name, None)));
        }
      }
      ExtendedType::Union(t) => {
        for member in &t.members {
          queue.push(Reverse((
            retired,
            depth,
            required,
            fragments + 1,
            member.as_str(),
            name,
            None,
          )));
        }
      }
      ExtendedType::Interface(_) => {
        if let Some(impls) = implementers.get_or_init(|| schema.implementers_map()).get(name) {
          for member in &impls.objects {
            queue.push(Reverse((
              retired,
              depth,
              required,
              fragments + 1,
              member.as_str(),
              name,
              None,
            )));
          }
        }
      }
      _ => (),
    }
    // An implementation can narrow a field's return type. Only its concrete edges
    // can establish which runtime objects are possible for the next selection.
    if examples && ty.is_interface() {
      continue;
    }
    for (field, def) in fields(ty).into_iter().flatten() {
      if examples && def.directives.has("deprecated") {
        continue;
      }
      let next = def.ty.inner_named_type().as_str();
      if !previous.contains_key(next) && (to.is_some() || !schema.types[next].is_leaf()) {
        // Among equally short drafts, prefer a path requiring fewer variable values.
        let bindings = if examples {
          def.arguments.iter().filter(|a| a.is_required()).count()
        } else {
          0
        };
        queue.push(Reverse((
          retired || matches!(goal, Goal::Slice) && def.directives.has("deprecated"),
          depth + 1,
          required + bindings,
          fragments,
          next,
          name,
          Some(field.as_str()),
        )));
      }
    }
  }
  previous
}
