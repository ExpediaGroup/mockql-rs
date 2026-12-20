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

use super::super::{getters, optional};
use super::{deprecation, field_signature};
use apollo_compiler::Node;
use apollo_compiler::ast::FieldDefinition;
use rhai::{Dynamic, FuncRegistration, INT, Module};

pub(super) fn register(module: &mut Module) {
  module.set_custom_type::<Node<FieldDefinition>>("FieldDefinition");
  FuncRegistration::new_getter("name")
    .with_params_info(["field: FieldDefinition", "String"])
    .set_into_module(module, |field: &mut Node<FieldDefinition>| field.name.to_string());
  FuncRegistration::new_getter("signature")
    .with_params_info(["field: FieldDefinition", "String"])
    .set_into_module(module, |field: &mut Node<FieldDefinition>| field_signature(field));
  FuncRegistration::new_getter("type")
    .with_params_info(["field: FieldDefinition", "Type"])
    .set_into_module(module, |field: &mut Node<FieldDefinition>| field.ty.clone());
  FuncRegistration::new_getter("argument_count")
    .with_params_info(["field: FieldDefinition", "int"])
    .set_into_module(module, |field: &mut Node<FieldDefinition>| field.arguments.len() as INT);
  for getter in getters(
    "arguments",
    "args",
    ["field: FieldDefinition", "[InputValueDefinition]"],
  ) {
    getter.set_into_module(module, |field: &mut Node<FieldDefinition>| {
      Dynamic::from_iter(field.arguments.iter().cloned())
    });
  }
  FuncRegistration::new_getter("description")
    .with_params_info(["field: FieldDefinition", "String?"])
    .set_into_module(module, |field: &mut Node<FieldDefinition>| {
      optional(field.description.as_ref())
    });
  FuncRegistration::new_getter("directives")
    .with_params_info(["field: FieldDefinition", "[Directive]"])
    .set_into_module(module, |field: &mut Node<FieldDefinition>| {
      Dynamic::from_iter(field.directives.iter().cloned())
    });
  for getter in getters(
    "deprecation_reason",
    "deprecationReason",
    ["field: FieldDefinition", "String?"],
  ) {
    getter.set_into_module(module, |field: &mut Node<FieldDefinition>| {
      deprecation(&field.directives)
    });
  }
}
