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

use apollo_compiler::Schema;
use apollo_compiler::schema::ExtendedType;
use apollo_compiler::validation::Valid;
use rhai::{FuncRegistration, Module};
use std::rc::Rc;

pub(super) fn register(module: &mut Module, schema: &Rc<Valid<Schema>>, implementers: Rc<super::ImplementerIndex>) {
  for name in ["get_implementations", "get_possible_types"] {
    let schema = Rc::clone(schema);
    let implementers = Rc::clone(&implementers);
    FuncRegistration::new(name)
      .in_global_namespace()
      .with_params_info(["t: ExtendedType", "[ExtendedType]"])
      .with_comments([
        "/// List possible concrete object types for an interface or union, otherwise [].".to_owned(),
        format!("/// Example: {name}(get_type(\"Node\")).map(|t| t.name)"),
      ])
      .set_into_module(module, move |ty: &mut ExtendedType| {
        definition::get_implementations(&schema, &implementers, ty)
      });
  }
}
