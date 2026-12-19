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

pub(super) use definition::lookup_type;

use apollo_compiler::Schema;
use apollo_compiler::validation::Valid;
use rhai::{FuncRegistration, Module};
use std::rc::Rc;

pub(super) fn register(module: &mut Module, schema: &Rc<Valid<Schema>>) {
  let schema = Rc::clone(schema);
  FuncRegistration::new("get_type")
    .in_global_namespace()
    .with_params_info(["name: String", "ExtendedType"])
    .with_comments([
      "/// Look up a type by exact name. Use get_type(f.type.named_type).kind for the named kind;",
      "/// f.type.type_kind describes wrappers instead.",
    ])
    .set_into_module(module, move |name: &str| definition::get_type(&schema, name));
}
