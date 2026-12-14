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

use apollo_compiler::executable::Selection;
use rhai::{FuncRegistration, Module};

pub(super) fn register(module: &mut Module) {
  module.set_custom_type::<Selection>("Selection");
  FuncRegistration::new_getter("selection_kind")
    .with_params_info(["selection: Selection", "field|fragment_spread|inline_fragment"])
    .set_into_module(module, |selection: &mut Selection| match selection {
      Selection::Field(_) => "field",
      Selection::FragmentSpread(_) => "fragment_spread",
      Selection::InlineFragment(_) => "inline_fragment",
    });
}
