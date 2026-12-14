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
use apollo_compiler::{Name, Schema, collections::HashMap};
use rhai::{Dynamic, Map};

#[derive(Default)]
pub(super) struct References {
  fields: Vec<String>,
  arguments: Vec<String>,
  input_fields: Vec<String>,
  directive_arguments: Vec<String>,
}

pub(super) fn index(schema: &Schema) -> HashMap<Name, References> {
  let mut index: HashMap<_, _> = schema
    .types
    .keys()
    .cloned()
    .map(|n| (n, References::default()))
    .collect();
  for (owner, ty) in &schema.types {
    if owner.starts_with("__") {
      continue;
    }
    for (name, f) in fields(ty).into_iter().flatten() {
      index
        .entry(f.ty.inner_named_type().clone())
        .or_default()
        .fields
        .push(format!("{owner}.{name}"));
      for a in &f.arguments {
        index
          .entry(a.ty.inner_named_type().clone())
          .or_default()
          .arguments
          .push(format!("{owner}.{name}({}:)", a.name));
      }
    }
    if let Some(input) = ty.as_input_object() {
      for (name, f) in &input.fields {
        index
          .entry(f.ty.inner_named_type().clone())
          .or_default()
          .input_fields
          .push(format!("{owner}.{name}"));
      }
    }
  }
  for (name, d) in &schema.directive_definitions {
    for a in &d.arguments {
      index
        .entry(a.ty.inner_named_type().clone())
        .or_default()
        .directive_arguments
        .push(format!("@{name}({}:)", a.name));
    }
  }
  index
}

pub(super) fn get_references(index: &HashMap<Name, References>, name: &str) -> ScriptResult<Map> {
  let refs = index
    .get(name)
    .ok_or_else(|| format!("get_references: schema has no type named `{name}`"))?;
  Ok(Map::from_iter([
    ("fields".into(), Dynamic::from_iter(refs.fields.iter().cloned())),
    ("arguments".into(), Dynamic::from_iter(refs.arguments.iter().cloned())),
    (
      "input_fields".into(),
      Dynamic::from_iter(refs.input_fields.iter().cloned()),
    ),
    (
      "directive_arguments".into(),
      Dynamic::from_iter(refs.directive_arguments.iter().cloned()),
    ),
  ]))
}
