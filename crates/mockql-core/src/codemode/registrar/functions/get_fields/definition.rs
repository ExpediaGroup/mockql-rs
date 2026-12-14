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

use super::super::ScriptResult;
use super::super::utilities::matches_pattern;
use apollo_compiler::ast::FieldDefinition;
use apollo_compiler::collections::IndexMap;
use apollo_compiler::schema::{Component, ExtendedType};
use apollo_compiler::{Name, Node};
use rhai::Dynamic;

pub(in super::super) fn fields(ty: &ExtendedType) -> Option<&IndexMap<Name, Component<FieldDefinition>>> {
  match ty {
    ExtendedType::Object(t) => Some(&t.fields),
    ExtendedType::Interface(t) => Some(&t.fields),
    _ => None,
  }
}

pub(in super::super) fn matching_fields(ty: &ExtendedType, pattern: &str) -> Dynamic {
  fields(ty)
    .into_iter()
    .flatten()
    .filter(|(name, _)| matches_pattern(name.as_str(), pattern))
    .map(|(_, field)| field.node.clone())
    .collect()
}

pub(super) fn get_field(ty: &ExtendedType, name: &str) -> ScriptResult<Node<FieldDefinition>> {
  fields(ty)
    .and_then(|map| map.get(name))
    .map(|f| f.node.clone())
    .ok_or_else(|| format!("get_field: type `{}` has no field named `{name}`", ty.name()).into())
}
