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

use super::super::get_type::lookup_type;
use super::super::{ScriptResult, get_fields::fields};
use apollo_compiler::collections::HashMap;
use apollo_compiler::{Name, Schema};
use rhai::{Dynamic, Map};
use std::cell::OnceCell;

#[derive(Debug, Default)]
pub(in super::super) struct References {
  fields: Vec<String>,
  arguments: Vec<String>,
  input_fields: Vec<String>,
  directive_arguments: Vec<String>,
}

impl References {
  pub(in super::super) fn entries(&self) -> impl Iterator<Item = (&str, &'static str)> {
    [
      ("field", &self.fields),
      ("argument", &self.arguments),
      ("input_field", &self.input_fields),
      ("directive_argument", &self.directive_arguments),
    ]
    .into_iter()
    .flat_map(|(kind, coordinates)| coordinates.iter().map(move |coordinate| (coordinate.as_str(), kind)))
  }

  pub(in super::super) fn to_map(&self) -> Map {
    Map::from_iter([
      ("fields".into(), Dynamic::from_iter(self.fields.iter().cloned())),
      ("arguments".into(), Dynamic::from_iter(self.arguments.iter().cloned())),
      (
        "input_fields".into(),
        Dynamic::from_iter(self.input_fields.iter().cloned()),
      ),
      (
        "directive_arguments".into(),
        Dynamic::from_iter(self.directive_arguments.iter().cloned()),
      ),
    ])
  }
}

pub(in super::super) struct ReferenceIndex(OnceCell<HashMap<Name, References>>);

impl ReferenceIndex {
  pub(in super::super) fn new() -> Self {
    Self(OnceCell::new())
  }

  pub(in super::super) fn lookup<'a>(
    &'a self,
    schema: &Schema,
    caller: &str,
    name: &str,
  ) -> ScriptResult<&'a References> {
    lookup_type(schema, caller, name)?;
    let references = self
      .0
      .get_or_init(|| index(schema))
      .get(name)
      .ok_or_else(|| format!("{caller}: schema has no type named `{name}`"))?;
    Ok(references)
  }
}

fn index(schema: &Schema) -> HashMap<Name, References> {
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

#[cfg(test)]
mod tests {
  use super::*;
  use crate::to_schema_with_mock_directive;

  #[test]
  fn lookup_validates_before_building_index_and_handles_zero_references() {
    let schema = to_schema_with_mock_directive("type Query { ok: Boolean } type Unused { ok: Boolean }").unwrap();
    let index = ReferenceIndex::new();
    let error = index.lookup(&schema, "find_references", "query").unwrap_err();
    assert!(error.to_string().contains("did you mean `Query`?"), "{error}");
    assert!(index.0.get().is_none());
    let empty = index.lookup(&schema, "find_references", "Unused").unwrap();
    assert_eq!(empty.entries().count(), 0);
    assert_eq!(empty.to_map().len(), 4);
    assert!(index.0.get().is_some());
  }
}
