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
type InlineFragment = super::Selected<apollo_compiler::executable::InlineFragment>;
use rhai::{Dynamic, FuncRegistration, Module};

pub(super) fn register(module: &mut Module) {
  module.set_custom_type::<InlineFragment>("InlineFragment");
  FuncRegistration::new_getter("enclosing_type")
    .with_params_info(["fragment: InlineFragment", "String"])
    .set_into_module(module, |fragment: &mut InlineFragment| fragment.parent.to_string());
  FuncRegistration::new_getter("type_condition")
    .with_params_info(["fragment: InlineFragment", "String?"])
    .set_into_module(module, |fragment: &mut InlineFragment| {
      optional(fragment.node.type_condition.as_ref())
    });
  FuncRegistration::new_getter("parent_type")
    .with_params_info(["fragment: InlineFragment", "String"])
    .set_into_module(module, |fragment: &mut InlineFragment| {
      fragment.node.selection_set.ty.to_string()
    });
  FuncRegistration::new_getter("directives")
    .with_params_info(["fragment: InlineFragment", "[Directive]"])
    .set_into_module(module, |fragment: &mut InlineFragment| {
      Dynamic::from_iter(fragment.node.directives.iter().cloned())
    });
}
