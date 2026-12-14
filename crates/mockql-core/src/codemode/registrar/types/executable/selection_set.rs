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

use apollo_compiler::executable::SelectionSet;
use rhai::{Dynamic, FuncRegistration, INT, Module};

pub(super) fn register(module: &mut Module) {
  module.set_custom_type::<SelectionSet>("SelectionSet");
  FuncRegistration::new_getter("parent_type")
    .with_params_info(["set: SelectionSet", "String"])
    .set_into_module(module, |set: &mut SelectionSet| set.ty.to_string());
  FuncRegistration::new_getter("selection_count")
    .with_params_info(["set: SelectionSet", "int"])
    .set_into_module(module, |set: &mut SelectionSet| set.selections.len() as INT);
  FuncRegistration::new_getter("selections")
    .with_params_info(["set: SelectionSet", "[Selection]"])
    .set_into_module(module, |set: &mut SelectionSet| {
      Dynamic::from_iter(set.selections.iter().cloned())
    });
}
