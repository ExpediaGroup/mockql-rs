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
use apollo_compiler::schema::ExtendedType;
use rhai::{Dynamic, FuncRegistration, Module};

pub(in crate::codemode::registrar) fn type_kind(t: &ExtendedType) -> &'static str {
  match t {
    ExtendedType::Scalar(_) => "scalar",
    ExtendedType::Object(_) => "object",
    ExtendedType::Interface(_) => "interface",
    ExtendedType::Union(_) => "union",
    ExtendedType::Enum(_) => "enum",
    ExtendedType::InputObject(_) => "input_object",
  }
}

pub(super) fn register(module: &mut Module) {
  module.set_custom_type::<ExtendedType>("ExtendedType");
  FuncRegistration::new_getter("is_one_of")
    .with_params_info(["t: ExtendedType", "bool"])
    .set_into_module(module, |t: &mut ExtendedType| {
      t.as_input_object().is_some_and(|input| input.directives.has("oneOf"))
    });
  FuncRegistration::new_getter("name")
    .with_params_info(["t: ExtendedType", "String"])
    .set_into_module(module, |t: &mut ExtendedType| t.name().to_string());
  FuncRegistration::new_getter("kind")
    .with_params_info(["t: ExtendedType", "scalar|object|interface|union|enum|input_object"])
    .set_into_module(module, |t: &mut ExtendedType| type_kind(t));
  FuncRegistration::new_getter("description")
    .with_params_info(["t: ExtendedType", "String?"])
    .set_into_module(module, |t: &mut ExtendedType| optional(t.description()));
  FuncRegistration::new_getter("directives")
    .with_params_info(["t: ExtendedType", "[Directive]"])
    .set_into_module(module, |t: &mut ExtendedType| {
      Dynamic::from_iter(t.directives().iter().map(|d| d.node.clone()))
    });
  FuncRegistration::new_getter("sdl")
    .with_params_info(["t: ExtendedType", "String"])
    .set_into_module(module, |t: &mut ExtendedType| t.to_string());
}
