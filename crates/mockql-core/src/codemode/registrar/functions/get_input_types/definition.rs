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

use apollo_compiler::ast::InputValueDefinition;
use apollo_compiler::collections::IndexSet;
use apollo_compiler::{Node, Schema};
use rhai::Dynamic;

pub(super) fn get_input_types(schema: &Schema, inputs: &[Node<InputValueDefinition>]) -> Dynamic {
  // The ordered set is both the breadth-first queue and the cycle guard.
  let mut names: IndexSet<_> = inputs.iter().map(|a| a.ty.inner_named_type()).collect();
  let mut i = 0;
  while let Some(&name) = names.get_index(i) {
    if let Some(input) = schema.get_input_object(name) {
      names.extend(input.fields.values().map(|f| f.ty.inner_named_type()));
    }
    i += 1;
  }
  Dynamic::from_iter(names.into_iter().map(|name| schema.types[name].clone()))
}
