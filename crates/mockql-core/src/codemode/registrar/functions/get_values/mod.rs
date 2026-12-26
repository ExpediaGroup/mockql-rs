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

use super::get_type::lookup_type;
use apollo_compiler::Schema;
use apollo_compiler::schema::ExtendedType;
use apollo_compiler::validation::Valid;
use rhai::{FuncRegistration, Module};
use std::rc::Rc;

pub(super) fn register(module: &mut Module, schema: &Rc<Valid<Schema>>) {
  FuncRegistration::new("get_values")
    .in_global_namespace()
    .with_params_info(["t: ExtendedType", "[EnumValueDefinition]"])
    .with_comments(["/// List the declared values of an enum, otherwise []."])
    .set_into_module(module, |ty: &mut ExtendedType| definition::get_values(ty));
  let schema = Rc::clone(schema);
  FuncRegistration::new("get_values")
    .in_global_namespace()
    .with_params_info(["name: String", "[EnumValueDefinition]"])
    .with_comments(["/// Same as get_values(get_type(name)). Throws for unknown types. Example: get_values(\"Status\").map(|v| v.value)"])
    .set_into_module(module, move |name: &str| {
      lookup_type(&schema, "get_values", name).map(definition::get_values)
    });
}
