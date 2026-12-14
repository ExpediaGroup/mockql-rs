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

use super::super::get_fields::matching_fields;
use crate::codemode::registrar::types::RootFields;
use apollo_compiler::Schema;
use apollo_compiler::ast::OperationType;
use rhai::Dynamic;

pub(super) fn get_root_types(schema: &Schema) -> rhai::Map {
  [
    OperationType::Query,
    OperationType::Mutation,
    OperationType::Subscription,
  ]
  .into_iter()
  .filter_map(|kind| {
    schema
      .root_operation(kind)
      .map(|name| (kind.to_string().into(), name.to_string().into()))
  })
  .collect()
}

pub(super) fn get_root_fields_by_pattern(schema: &Schema, pattern: &str) -> RootFields {
  let root = |kind| {
    schema
      .root_operation(kind)
      .map(|name| matching_fields(&schema.types[name], pattern))
      .unwrap_or_else(|| Dynamic::from_array(vec![]))
  };
  RootFields {
    query: root(OperationType::Query),
    mutation: root(OperationType::Mutation),
    subscription: root(OperationType::Subscription),
  }
}
