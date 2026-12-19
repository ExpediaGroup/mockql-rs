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
use super::super::get_type::lookup_type;
use super::super::utilities::matches_pattern;
use apollo_compiler::ast::FieldDefinition;
use apollo_compiler::collections::IndexMap;
use apollo_compiler::schema::{Component, ExtendedType};
use apollo_compiler::{Name, Node, Schema};
use rhai::Dynamic;

pub(in super::super) fn fields(ty: &ExtendedType) -> Option<&IndexMap<Name, Component<FieldDefinition>>> {
  match ty {
    ExtendedType::Object(t) => Some(&t.fields),
    ExtendedType::Interface(t) => Some(&t.fields),
    _ => None,
  }
}

pub(in super::super) fn matching_fields<'a>(
  ty: &'a ExtendedType,
  pattern: &'a str,
) -> impl Iterator<Item = Node<FieldDefinition>> + 'a {
  fields(ty)
    .into_iter()
    .flatten()
    .filter(|(name, _)| matches_pattern(name.as_str(), pattern))
    .map(|(_, field)| field.node.clone())
}

pub(super) fn get_fields(ty: &ExtendedType) -> Dynamic {
  Dynamic::from_iter(matching_fields(ty, ""))
}

pub(super) fn get_fields_by_name(schema: &Schema, name: &str) -> ScriptResult<Dynamic> {
  Ok(get_fields(lookup_type(schema, "get_fields", name)?))
}

pub(super) fn get_field(ty: &ExtendedType, name: &str) -> ScriptResult<Node<FieldDefinition>> {
  fields(ty)
    .and_then(|map| map.get(name))
    .map(|f| f.node.clone())
    .ok_or_else(|| format!("get_field: type `{}` has no field named `{name}`", ty.name()).into())
}
