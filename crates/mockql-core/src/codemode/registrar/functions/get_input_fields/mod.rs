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
use rhai::{FuncRegistration, Module};

pub(super) fn register(module: &mut Module) {
  FuncRegistration::new("get_input_fields")
    .in_global_namespace()
    .with_params_info(["t: ExtendedType", "[InputValueDefinition]"])
    .with_comments([
      "/// List fields of an input object, otherwise []. Check .is_required on each field and .is_one_of on the type.",
    ])
    .set_into_module(module, |ty: &mut ExtendedType| definition::get_input_fields(ty));
}
