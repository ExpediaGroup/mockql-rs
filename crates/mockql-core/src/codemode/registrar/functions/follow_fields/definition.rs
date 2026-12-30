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

use super::super::get_fields::fields;
use super::super::get_type::lookup_type;
use super::super::{ImplementerIndex, ScriptResult};
use crate::codemode::registrar::types::schema::field_signature;
use crate::codemode::registrar::types::{FieldPath, PathStep};
use apollo_compiler::Schema;
use apollo_compiler::schema::ExtendedType;
use rhai::{Array, Map};
use std::collections::HashSet;

const CALLER: &str = "follow_fields";
const MAX_STEPS: usize = 16;

pub(super) fn follow_fields(
  schema: &Schema,
  implementers: &ImplementerIndex,
  from: &str,
  steps: Array,
) -> ScriptResult<Map> {
  if steps.len() > MAX_STEPS {
    return Err(format!("{CALLER}: path has {} steps; at most {MAX_STEPS} allowed", steps.len()).into());
  }
  let mut parsed = Vec::with_capacity(steps.len());
  for (index, step) in steps.iter().enumerate() {
    let Some(text) = step.as_immutable_string_ref().ok() else {
      return Err(
        format!(
          "{CALLER}: step {} must be a string, got {}",
          index + 1,
          step.type_name()
        )
        .into(),
      );
    };
    parsed.push(text.to_string());
  }
  resolve(schema, implementers, from, &parsed, CALLER)
}

pub(in super::super) fn resolve(
  schema: &Schema,
  implementers: &ImplementerIndex,
  from: &str,
  steps: &[String],
  caller: &str,
) -> ScriptResult<Map> {
  let from_type = lookup_type(schema, caller, from)?;
  if steps.len() > MAX_STEPS {
    return Err(format!("{caller}: path has {} steps; at most {MAX_STEPS} allowed", steps.len()).into());
  }
  let mut path = FieldPath::new(from_type.name().to_string());
  let mut current = from_type.name().as_str();
  let mut possible: Option<HashSet<&str>> = None;
  let mut required_fields = HashSet::new();
  for (index, step) in steps.iter().enumerate() {
    let position = index + 1;
    if step.trim().is_empty() {
      return Err(step_error(caller, position, step, current, "step must be nonblank"));
    }
    if step.starts_with("...") {
      current = refine(schema, implementers, current, step, &mut possible, caller, position)?;
      path.push_step(PathStep::TypeCondition {
        type_condition: current.to_owned(),
      });
    } else {
      current = follow_field(schema, current, step, caller, position, &mut path, &mut required_fields)?;
      // A concrete implementation can narrow an interface field's declared return type.
      if let Some(objects) = possible.take()
        && matches!(
          schema.types[current],
          ExtendedType::Union(_) | ExtendedType::Interface(_)
        )
      {
        let targets: HashSet<_> = objects
          .into_iter()
          .filter_map(|name| fields(&schema.types[name])?.get(step.as_str()))
          .map(|field| field.ty.inner_named_type().as_str())
          .collect();
        if !targets.contains(current) {
          possible = Some(
            targets
              .into_iter()
              .flat_map(|name| concrete_types(schema, implementers, &schema.types[name]))
              .collect(),
          );
        }
      }
    }
  }
  Ok(path.into_map())
}

fn refine<'a>(
  schema: &'a Schema,
  implementers: &'a ImplementerIndex,
  current: &str,
  step: &str,
  possible: &mut Option<HashSet<&'a str>>,
  caller: &str,
  position: usize,
) -> ScriptResult<&'a str> {
  let Some(condition) = step.strip_prefix("... on ") else {
    return Err(step_error(
      caller,
      position,
      step,
      current,
      "unsupported fragment step; use `... on Type`",
    ));
  };
  let ty = &schema.types[current];
  if !is_composite(ty) {
    return Err(step_error(
      caller,
      position,
      step,
      current,
      "inline fragments require an object, interface or union type",
    ));
  }
  if condition.trim().is_empty() {
    return Err(step_error(
      caller,
      position,
      step,
      current,
      "type condition must be nonblank",
    ));
  }
  let Some(target) = schema.types.get(condition) else {
    return Err(step_error(
      caller,
      position,
      step,
      current,
      format!("schema has no type named `{condition}`"),
    ));
  };
  if !is_composite(target) {
    return Err(step_error(
      caller,
      position,
      step,
      current,
      format!("type condition `{condition}` must be an object, interface or union"),
    ));
  }
  let target_types = concrete_types(schema, implementers, target);
  let mut feasible = match possible.take() {
    Some(feasible) => feasible,
    None => concrete_types(schema, implementers, ty),
  };
  feasible.retain(|name| target_types.contains(*name));
  if feasible.is_empty() {
    return Err(step_error(
      caller,
      position,
      step,
      current,
      format!("cannot refine `{current}` to `{condition}`: no overlapping concrete types"),
    ));
  }
  *possible = Some(feasible);
  Ok(target.name().as_str())
}

fn follow_field<'a>(
  schema: &'a Schema,
  current: &str,
  step: &str,
  caller: &str,
  position: usize,
  path: &mut FieldPath,
  required_fields: &mut HashSet<String>,
) -> ScriptResult<&'a str> {
  let ty = &schema.types[current];
  let field_map = fields(ty);
  let field = match step {
    "__typename" => schema.type_field(current, step).ok(),
    _ => field_map.and_then(|map| map.get(step)),
  };
  if field_map.is_none() && field.is_none() {
    let hint = if matches!(ty, ExtendedType::Union(_)) {
      "; refine with `... on Type` first"
    } else {
      ""
    };
    return Err(step_error(
      caller,
      position,
      step,
      current,
      format!("unsupported field step: `{current}` has no fields{hint}"),
    ));
  }
  let Some(field) = field.map(|field| &field.node) else {
    return Err(step_error(
      caller,
      position,
      step,
      current,
      format!("type `{current}` has no field named `{step}`"),
    ));
  };
  let name = field.name.as_str();
  let coordinate = format!("{current}.{name}");
  let named_type = field.ty.inner_named_type().as_str();
  if required_fields.insert(coordinate.clone()) {
    for argument in &field.arguments {
      if argument.is_required() {
        path.push_required_argument(format!("{coordinate}({}:)", argument.name), argument.ty.to_string());
      }
    }
  }
  path.push_step(PathStep::Field {
    coordinate,
    name: name.to_owned(),
    signature: field_signature(field),
    ty: field.ty.to_string(),
    named_type: named_type.to_owned(),
  });
  Ok(named_type)
}

fn is_composite(ty: &ExtendedType) -> bool {
  ty.is_object() || ty.is_interface() || ty.is_union()
}

fn concrete_types<'a>(
  schema: &'a Schema,
  implementers: &'a ImplementerIndex,
  ty: &'a ExtendedType,
) -> HashSet<&'a str> {
  match ty {
    ExtendedType::Object(_) => HashSet::from([ty.name().as_str()]),
    ExtendedType::Union(union) => union.members.iter().map(|member| member.as_str()).collect(),
    ExtendedType::Interface(_) => {
      let map = implementers.get_or_init(|| schema.implementers_map());
      match map.get(ty.name()) {
        Some(implementers) => implementers.objects.iter().map(|object| object.as_str()).collect(),
        None => HashSet::new(),
      }
    }
    _ => HashSet::new(),
  }
}

fn step_error(
  caller: &str,
  step: usize,
  text: &str,
  owner: &str,
  detail: impl std::fmt::Display,
) -> Box<rhai::EvalAltResult> {
  format!("{caller}: step {step} `{text}` on `{owner}`: {detail}").into()
}
