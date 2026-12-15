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

mod definition;

use apollo_compiler::ast::{DirectiveDefinition, FieldDefinition, InputValueDefinition};
use apollo_compiler::validation::Valid;
use apollo_compiler::{Node, Schema};
use rhai::{FuncRegistration, Module};
use std::rc::Rc;

pub(super) fn register(module: &mut Module, schema: &Rc<Valid<Schema>>) {
  let fields = Rc::clone(schema);
  FuncRegistration::new("get_input_types")
    .in_global_namespace()
    .with_params_info(["field: FieldDefinition", "[ExtendedType]"])
    .with_comments([
      "/// Follow field arguments to nested input objects, scalars and enums, once each in breadth-first order.",
    ])
    .set_into_module(module, move |field: &mut Node<FieldDefinition>| {
      definition::get_input_types(&fields, &field.arguments)
    });
  let directives = Rc::clone(schema);
  FuncRegistration::new("get_input_types")
    .in_global_namespace()
    .with_params_info(["directive: DirectiveDefinition", "[ExtendedType]"])
    .with_comments(["/// Follow directive arguments to all reachable input types, once each in breadth-first order."])
    .set_into_module(module, move |directive: &mut Node<DirectiveDefinition>| {
      definition::get_input_types(&directives, &directive.arguments)
    });
  let inputs = Rc::clone(schema);
  FuncRegistration::new("get_input_types")
    .in_global_namespace()
    .with_params_info(["input: InputValueDefinition", "[ExtendedType]"])
    .with_comments([
      "/// Follow one argument or input field to all reachable input types, once each in breadth-first order.",
    ])
    .set_into_module(module, move |input: &mut Node<InputValueDefinition>| {
      definition::get_input_types(&inputs, std::slice::from_ref(input))
    });
}
