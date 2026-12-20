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
use super::deprecation;
use apollo_compiler::Node;
use apollo_compiler::ast::EnumValueDefinition;
use rhai::{Dynamic, FuncRegistration, Module};

pub(super) fn register(module: &mut Module) {
  module.set_custom_type::<Node<EnumValueDefinition>>("EnumValueDefinition");
  FuncRegistration::new_getter("value")
    .with_params_info(["item: EnumValueDefinition", "String"])
    .set_into_module(module, |item: &mut Node<EnumValueDefinition>| item.value.to_string());
  FuncRegistration::new_getter("description")
    .with_params_info(["item: EnumValueDefinition", "String?"])
    .set_into_module(module, |item: &mut Node<EnumValueDefinition>| {
      optional(item.description.as_ref())
    });
  FuncRegistration::new_getter("directives")
    .with_params_info(["item: EnumValueDefinition", "[Directive]"])
    .set_into_module(module, |item: &mut Node<EnumValueDefinition>| {
      Dynamic::from_iter(item.directives.iter().cloned())
    });
  for getter in getters(
    "deprecation_reason",
    "deprecationReason",
    ["item: EnumValueDefinition", "String?"],
  ) {
    getter.set_into_module(module, |item: &mut Node<EnumValueDefinition>| {
      deprecation(&item.directives)
    });
  }
}
