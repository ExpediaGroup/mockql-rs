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

use super::super::{ScriptResult, get_fields::fields, get_type::lookup_type, options};
use apollo_compiler::Schema;
use apollo_compiler::schema::ExtendedType;
use rhai::Map;
use std::collections::HashSet;

const DEFAULT_LIMIT: usize = 3;
const MAX_LIMIT: usize = 10;
const DEFAULT_MAX_DEPTH: usize = 4;
const MAX_FIELD_DEPTH: usize = 6;
const MAX_AVOID_FIELDS: usize = 64;

pub(super) enum Target<'a> {
  Type(&'a str),
  Field { owner: &'a str, field: &'a str },
}

impl<'a> Target<'a> {
  pub(super) fn owner(&self) -> &'a str {
    match self {
      Self::Type(name) => name,
      Self::Field { owner, .. } => owner,
    }
  }

  pub(super) fn final_field(&self) -> Option<&'a str> {
    match self {
      Self::Type(_) => None,
      Self::Field { field, .. } => Some(field),
    }
  }
}

pub(super) struct Request<'a> {
  pub(super) from: &'a str,
  pub(super) target: Target<'a>,
  pub(super) limit: usize,
  pub(super) max_depth: usize,
  pub(super) avoid: HashSet<(&'a str, &'a str)>,
}

impl<'a> Request<'a> {
  pub(super) fn is_avoided(&self, owner: &str, field: &str) -> bool {
    self.avoid.contains(&(owner, field))
  }

  pub(super) fn target_avoided(&self) -> bool {
    match &self.target {
      Target::Type(_) => false,
      Target::Field { owner, field } => self.is_avoided(owner, field),
    }
  }

  pub(super) fn prefix_depth(&self) -> usize {
    self
      .max_depth
      .saturating_sub(usize::from(self.target.final_field().is_some()))
  }
}

pub(super) fn parse<'a>(schema: &'a Schema, from: &str, to: &str, mut map: Map) -> ScriptResult<Request<'a>> {
  let limit = options::take_limit(&mut map, "find_paths", DEFAULT_LIMIT, MAX_LIMIT)?;
  let max_depth = match map.remove("max_depth") {
    None => DEFAULT_MAX_DEPTH,
    Some(value) => value
      .as_int()
      .ok()
      .and_then(|n| usize::try_from(n).ok())
      .filter(|n| (1..=MAX_FIELD_DEPTH).contains(n))
      .ok_or_else(|| format!("find_paths: max_depth must be an integer from 1 to {MAX_FIELD_DEPTH}"))?,
  };
  let mut avoid = HashSet::new();
  if let Some(value) = map.remove("avoid_fields") {
    let items = value
      .as_array_ref()
      .map_err(|_| "find_paths: avoid_fields must be an array of exact output field coordinates")?;
    if items.len() > MAX_AVOID_FIELDS {
      return Err(format!("find_paths: avoid_fields must have at most {MAX_AVOID_FIELDS} entries").into());
    }
    for item in items.iter() {
      let coordinate = item
        .as_immutable_string_ref()
        .map_err(|_| "find_paths: every avoid_fields entry must be a string")?;
      avoid.insert(field_coordinate(schema, coordinate.as_str())?);
    }
  }
  options::finish(&map, "find_paths")?;
  let from = lookup_type(schema, "find_paths", from)?.name().as_str();
  let target = if to.contains('.') {
    let (owner, field) = field_coordinate(schema, to)?;
    Target::Field { owner, field }
  } else {
    let ty = lookup_type(schema, "find_paths", to)?;
    if matches!(ty, ExtendedType::InputObject(_)) {
      return Err(format!("find_paths: `{to}` is an input type, not an output type").into());
    }
    Target::Type(ty.name().as_str())
  };
  if !matches!(
    schema.types[from],
    ExtendedType::Object(_)
      | ExtendedType::Interface(_)
      | ExtendedType::Union(_)
      | ExtendedType::Scalar(_)
      | ExtendedType::Enum(_)
  ) {
    return Err(format!("find_paths: `{from}` is an input type, not an output type").into());
  }
  Ok(Request {
    from,
    target,
    limit,
    max_depth,
    avoid,
  })
}

fn field_coordinate<'a>(schema: &'a Schema, coordinate: &str) -> ScriptResult<(&'a str, &'a str)> {
  let Some((owner, field)) = coordinate.split_once('.') else {
    return Err(format!("find_paths: `{coordinate}` is not an exact output field coordinate; use Type.field").into());
  };
  if owner.is_empty() || field.is_empty() || field.contains('.') {
    return Err(format!("find_paths: `{coordinate}` is not an exact output field coordinate; use Type.field").into());
  }
  let ty = lookup_type(schema, "find_paths", owner)?;
  let Some(field_name) = fields(ty)
    .and_then(|field_map| field_map.get_key_value(field))
    .map(|(name, _)| name.as_str())
  else {
    let detail = match ty {
      ExtendedType::Union(_) => "union types have no fields; refine to a member first",
      ExtendedType::Scalar(_) | ExtendedType::Enum(_) | ExtendedType::InputObject(_) => {
        "the owner has no output fields"
      }
      _ => "no such field",
    };
    return Err(format!("find_paths: `{coordinate}` is not an exact output field coordinate: {detail}").into());
  };
  Ok((ty.name().as_str(), field_name))
}
