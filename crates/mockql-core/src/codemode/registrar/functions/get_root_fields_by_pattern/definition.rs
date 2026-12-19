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

const OPERATIONS: [OperationType; 3] = [
  OperationType::Query,
  OperationType::Mutation,
  OperationType::Subscription,
];

pub(super) fn get_root_types(schema: &Schema) -> rhai::Map {
  OPERATIONS
    .into_iter()
    .filter_map(|kind| {
      schema
        .root_operation(kind)
        .map(|name| (kind.to_string().into(), name.to_string().into()))
    })
    .collect()
}

pub(super) fn get_root_fields_by_pattern(schema: &Schema, pattern: &str) -> RootFields {
  let mut roots = RootFields::default();
  for kind in OPERATIONS {
    if let Some(name) = schema.root_operation(kind) {
      for field in matching_fields(&schema.types[name], pattern) {
        roots.push(kind, name, field);
      }
    }
  }
  roots
}
