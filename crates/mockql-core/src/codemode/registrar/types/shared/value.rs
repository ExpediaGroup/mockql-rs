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

use apollo_compiler::Node;
use apollo_compiler::ast::Value;
use rhai::{FuncRegistration, Module};

pub(super) fn register(module: &mut Module) {
  module.set_custom_type::<Node<Value>>("Value");
  FuncRegistration::new_getter("text")
    .with_params_info(["v: Value", "String"])
    .set_into_module(module, |v: &mut Node<Value>| v.to_string());
  FuncRegistration::new_getter("value_kind")
    .with_params_info(["v: Value", "null|enum|variable|string|float|int|boolean|list|object"])
    .set_into_module(module, |v: &mut Node<Value>| match v.as_ref() {
      Value::Null => "null",
      Value::Enum(_) => "enum",
      Value::Variable(_) => "variable",
      Value::String(_) => "string",
      Value::Float(_) => "float",
      Value::Int(_) => "int",
      Value::Boolean(_) => "boolean",
      Value::List(_) => "list",
      Value::Object(_) => "object",
    });
}
