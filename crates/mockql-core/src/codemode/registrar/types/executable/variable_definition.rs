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

use super::super::getters;
use apollo_compiler::Node;
use apollo_compiler::ast::VariableDefinition;
use rhai::{Dynamic, FuncRegistration, Module};

pub(super) fn register(module: &mut Module) {
  module.set_custom_type::<Node<VariableDefinition>>("VariableDefinition");
  FuncRegistration::new_getter("name")
    .with_params_info(["var: VariableDefinition", "String"])
    .set_into_module(module, |var: &mut Node<VariableDefinition>| var.name.to_string());
  FuncRegistration::new_getter("type")
    .with_params_info(["var: VariableDefinition", "Type"])
    .set_into_module(module, |var: &mut Node<VariableDefinition>| var.ty.as_ref().clone());
  FuncRegistration::new_getter("variable_type")
    .with_params_info(["var: VariableDefinition", "Type"])
    .set_into_module(module, |var: &mut Node<VariableDefinition>| var.ty.as_ref().clone());
  for getter in getters(
    "has_default_value",
    "hasDefaultValue",
    ["var: VariableDefinition", "bool"],
  ) {
    getter.set_into_module(module, |var: &mut Node<VariableDefinition>| var.default_value.is_some());
  }
  for getter in getters("default_value", "defaultValue", ["var: VariableDefinition", "Value?"]) {
    getter.set_into_module(module, |var: &mut Node<VariableDefinition>| {
      var.default_value.clone().map_or(Dynamic::UNIT, Dynamic::from)
    });
  }
  FuncRegistration::new_getter("directives")
    .with_params_info(["var: VariableDefinition", "[Directive]"])
    .set_into_module(module, |var: &mut Node<VariableDefinition>| {
      Dynamic::from_iter(var.directives.iter().cloned())
    });
}
