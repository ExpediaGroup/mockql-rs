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
use super::{deprecation, input_signature};
use apollo_compiler::Node;
use apollo_compiler::ast::InputValueDefinition;
use rhai::{Dynamic, FuncRegistration, Module};

pub(super) fn register(module: &mut Module) {
  module.set_custom_type::<Node<InputValueDefinition>>("InputValueDefinition");
  FuncRegistration::new_getter("name")
    .with_params_info(["input: InputValueDefinition", "String"])
    .set_into_module(module, |input: &mut Node<InputValueDefinition>| input.name.to_string());
  FuncRegistration::new_getter("signature")
    .with_params_info(["input: InputValueDefinition", "String"])
    .set_into_module(module, |input: &mut Node<InputValueDefinition>| input_signature(input));
  FuncRegistration::new_getter("type")
    .with_params_info(["input: InputValueDefinition", "Type"])
    .set_into_module(module, |input: &mut Node<InputValueDefinition>| {
      input.ty.as_ref().clone()
    });
  for getter in getters("is_required", "isRequired", ["input: InputValueDefinition", "bool"]) {
    getter.set_into_module(module, |input: &mut Node<InputValueDefinition>| input.is_required());
  }
  for getter in getters(
    "has_default_value",
    "hasDefaultValue",
    ["input: InputValueDefinition", "bool"],
  ) {
    getter.set_into_module(module, |input: &mut Node<InputValueDefinition>| {
      input.default_value.is_some()
    });
  }
  for getter in getters(
    "default_value",
    "defaultValue",
    ["input: InputValueDefinition", "Value?"],
  ) {
    getter.set_into_module(module, |input: &mut Node<InputValueDefinition>| {
      input.default_value.clone().map_or(Dynamic::UNIT, Dynamic::from)
    });
  }
  FuncRegistration::new_getter("description")
    .with_params_info(["input: InputValueDefinition", "String?"])
    .set_into_module(module, |input: &mut Node<InputValueDefinition>| {
      optional(input.description.as_ref())
    });
  FuncRegistration::new_getter("directives")
    .with_params_info(["input: InputValueDefinition", "[Directive]"])
    .set_into_module(module, |input: &mut Node<InputValueDefinition>| {
      Dynamic::from_iter(input.directives.iter().cloned())
    });
  for getter in getters(
    "deprecation_reason",
    "deprecationReason",
    ["input: InputValueDefinition", "String?"],
  ) {
    getter.set_into_module(module, |input: &mut Node<InputValueDefinition>| {
      deprecation(&input.directives)
    });
  }
}
