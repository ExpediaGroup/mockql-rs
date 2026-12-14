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
use apollo_compiler::collections::HashMap;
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
  // Minimize selected fields first, then inline fragments. Finalize on pop, not enqueue.
  let abstract_target = matches!(schema.types[to], ExtendedType::Interface(_) | ExtendedType::Union(_));
  let mut queue = BinaryHeap::from([Reverse((0usize, 0usize, from, from, None::<&str>))]);
  let mut previous = HashMap::default();
  while let Some(Reverse((depth, fragments, mut name, parent, field))) = queue.pop() {
    // A shared object proves overlap: refine directly to the target instead of using two fragments.
    if field.is_none() && name != from && abstract_target && schema.is_subtype(to, name) {
      name = to;
    }
    if previous.contains_key(name) {
      continue;
    }
    previous.insert(name, (parent, field));
    if name == to {
      let mut path = Vec::new();
      while name != from {
        let (parent, field) = previous[name];
        path.push(field.map_or_else(|| format!("... on {name}"), str::to_owned));
        name = parent;
      }
      return Ok(Dynamic::from_iter(path.into_iter().rev()));
    }
    let ty = &schema.types[name];
    match ty {
      // Only refine to the requested abstract type: expanding its other members would invent paths.
      ExtendedType::Object(_) if abstract_target && schema.is_subtype(to, name) => {
        queue.push(Reverse((depth, fragments + 1, to, name, None)));
      }
      ExtendedType::Union(t) => {
        for member in &t.members {
          queue.push(Reverse((depth, fragments + 1, member.as_str(), name, None)));
        }
      }
      ExtendedType::Interface(_) => {
        if let Some(impls) = implementers.get_or_init(|| schema.implementers_map()).get(name) {
          for member in &impls.objects {
            queue.push(Reverse((depth, fragments + 1, member.as_str(), name, None)));
          }
        }
      }
      _ => (),
    }
    for (field, def) in fields(ty).into_iter().flatten() {
      let next = def.ty.inner_named_type().as_str();
      if !previous.contains_key(next) {
        queue.push(Reverse((depth + 1, fragments, next, name, Some(field.as_str()))));
      }
    }
  }
  Ok(Dynamic::UNIT)
}
