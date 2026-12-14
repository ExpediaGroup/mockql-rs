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

use super::super::optional;
use apollo_compiler::Node;
use apollo_compiler::executable::Operation;
use rhai::{Dynamic, FuncRegistration, Module};

pub(super) fn register(module: &mut Module) {
  module.set_custom_type::<Node<Operation>>("Operation");
  FuncRegistration::new_getter("name")
    .with_params_info(["op: Operation", "String?"])
    .set_into_module(module, |op: &mut Node<Operation>| optional(op.name.as_ref()));
  FuncRegistration::new_getter("operation_type")
    .with_params_info(["op: Operation", "String"])
    .set_into_module(module, |op: &mut Node<Operation>| op.operation_type.to_string());
  FuncRegistration::new_getter("parent_type")
    .with_params_info(["op: Operation", "String"])
    .set_into_module(module, |op: &mut Node<Operation>| op.object_type().to_string());
  FuncRegistration::new_getter("variables")
    .with_params_info(["op: Operation", "[VariableDefinition]"])
    .set_into_module(module, |op: &mut Node<Operation>| {
      Dynamic::from_iter(op.variables.iter().cloned())
    });
  FuncRegistration::new_getter("directives")
    .with_params_info(["op: Operation", "[Directive]"])
    .set_into_module(module, |op: &mut Node<Operation>| {
      Dynamic::from_iter(op.directives.iter().cloned())
    });
}
