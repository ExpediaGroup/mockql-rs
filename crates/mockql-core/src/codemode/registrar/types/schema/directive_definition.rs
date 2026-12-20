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
use apollo_compiler::Node;
use apollo_compiler::ast::DirectiveDefinition;
use rhai::{Dynamic, FuncRegistration, INT, Module};

pub(super) fn register(module: &mut Module) {
  module.set_custom_type::<Node<DirectiveDefinition>>("DirectiveDefinition");
  FuncRegistration::new_getter("is_builtin")
    .with_params_info(["d: DirectiveDefinition", "bool"])
    .set_into_module(module, |d: &mut Node<DirectiveDefinition>| {
      matches!(
        d.name.as_str(),
        "include" | "skip" | "deprecated" | "specifiedBy" | "oneOf"
      )
    });
  FuncRegistration::new_getter("is_injected")
    .with_params_info(["d: DirectiveDefinition", "bool"])
    .set_into_module(module, |d: &mut Node<DirectiveDefinition>| {
      crate::schema::is_injected_directive(d)
    });
  FuncRegistration::new_getter("name")
    .with_params_info(["d: DirectiveDefinition", "String"])
    .set_into_module(module, |d: &mut Node<DirectiveDefinition>| d.name.to_string());
  FuncRegistration::new_getter("description")
    .with_params_info(["d: DirectiveDefinition", "String?"])
    .set_into_module(module, |d: &mut Node<DirectiveDefinition>| {
      optional(d.description.as_ref())
    });
  FuncRegistration::new_getter("argument_count")
    .with_params_info(["d: DirectiveDefinition", "int"])
    .set_into_module(module, |d: &mut Node<DirectiveDefinition>| d.arguments.len() as INT);
  for getter in getters(
    "arguments",
    "args",
    ["d: DirectiveDefinition", "[InputValueDefinition]"],
  ) {
    getter.set_into_module(module, |d: &mut Node<DirectiveDefinition>| {
      Dynamic::from_iter(d.arguments.iter().cloned())
    });
  }
  FuncRegistration::new_getter("repeatable")
    .with_params_info(["d: DirectiveDefinition", "bool"])
    .set_into_module(module, |d: &mut Node<DirectiveDefinition>| d.repeatable);
  FuncRegistration::new_getter("locations")
    .with_params_info(["d: DirectiveDefinition", "[String]"])
    .set_into_module(module, |d: &mut Node<DirectiveDefinition>| {
      Dynamic::from_iter(d.locations.iter().map(ToString::to_string))
    });
}
