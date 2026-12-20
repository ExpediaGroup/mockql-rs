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
type Field = super::Selected<apollo_compiler::executable::Field>;
use rhai::{Dynamic, FuncRegistration, INT, Module};

pub(super) fn register(module: &mut Module) {
  module.set_custom_type::<Field>("Field");
  FuncRegistration::new_getter("parent_type")
    .with_params_info(["field: Field", "String"])
    .set_into_module(module, |field: &mut Field| field.parent.to_string());
  FuncRegistration::new_getter("definition")
    .with_params_info(["field: Field", "FieldDefinition"])
    .set_into_module(module, |field: &mut Field| field.node.definition.clone());
  FuncRegistration::new_getter("name")
    .with_params_info(["field: Field", "String"])
    .set_into_module(module, |field: &mut Field| field.node.name.to_string());
  FuncRegistration::new_getter("alias")
    .with_params_info(["field: Field", "String?"])
    .set_into_module(module, |field: &mut Field| optional(field.node.alias.as_ref()));
  FuncRegistration::new_getter("response_key")
    .with_params_info(["field: Field", "String"])
    .set_into_module(module, |field: &mut Field| field.node.response_key().to_string());
  FuncRegistration::new_getter("return_type")
    .with_params_info(["field: Field", "String"])
    .set_into_module(module, |field: &mut Field| field.node.ty().to_string());
  FuncRegistration::new_getter("return_named_type")
    .with_params_info(["field: Field", "String"])
    .set_into_module(module, |field: &mut Field| {
      field.node.ty().inner_named_type().to_string()
    });
  FuncRegistration::new_getter("argument_count")
    .with_params_info(["field: Field", "int"])
    .set_into_module(module, |field: &mut Field| field.node.arguments.len() as INT);
  for getter in getters("arguments", "args", ["field: Field", "[Argument]"]) {
    getter.set_into_module(module, |field: &mut Field| {
      Dynamic::from_iter(field.node.arguments.iter().cloned())
    });
  }
  FuncRegistration::new_getter("directives")
    .with_params_info(["field: Field", "[Directive]"])
    .set_into_module(module, |field: &mut Field| {
      Dynamic::from_iter(field.node.directives.iter().cloned())
    });
}
