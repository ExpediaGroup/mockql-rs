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

use apollo_compiler::schema::ExtendedType;
pub(super) use definition::{fields, matching_fields};
use rhai::{FuncRegistration, Module};

pub(super) fn register(module: &mut Module) {
  FuncRegistration::new("get_fields")
    .in_global_namespace()
    .with_params_info(["t: ExtendedType", "[FieldDefinition]"])
    .with_comments(["/// List fields of an object or interface, otherwise []. Example: get_fields(get_type(\"User\")).map(|f| f.signature)"])
    .set_into_module(module, |ty: &mut ExtendedType| matching_fields(ty, ""));
  FuncRegistration::new("get_field")
    .in_global_namespace()
    .with_params_info(["t: ExtendedType", "name: String", "FieldDefinition"])
    .with_comments(["/// Look up a field by exact name on an object or interface. Throws if the field is missing."])
    .set_into_module(module, |ty: &mut ExtendedType, name: &str| {
      definition::get_field(ty, name)
    });
}
