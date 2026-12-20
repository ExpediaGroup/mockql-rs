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
use apollo_compiler::ast::Directive;
use rhai::{Dynamic, FuncRegistration, INT, Module};

pub(super) fn register(module: &mut Module) {
  module.set_custom_type::<Node<Directive>>("Directive");
  FuncRegistration::new_getter("name")
    .with_params_info(["d: Directive", "String"])
    .set_into_module(module, |d: &mut Node<Directive>| d.name.to_string());
  FuncRegistration::new_getter("argument_count")
    .with_params_info(["d: Directive", "int"])
    .set_into_module(module, |d: &mut Node<Directive>| d.arguments.len() as INT);
  for getter in getters("arguments", "args", ["d: Directive", "[Argument]"]) {
    getter.set_into_module(module, |d: &mut Node<Directive>| {
      Dynamic::from_iter(d.arguments.iter().cloned())
    });
  }
}
