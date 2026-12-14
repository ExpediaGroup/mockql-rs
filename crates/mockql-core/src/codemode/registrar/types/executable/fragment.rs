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

use apollo_compiler::Node;
use apollo_compiler::executable::Fragment;
use rhai::{Dynamic, FuncRegistration, Module};

pub(super) fn register(module: &mut Module) {
  module.set_custom_type::<Node<Fragment>>("Fragment");
  FuncRegistration::new_getter("name")
    .with_params_info(["fragment: Fragment", "String"])
    .set_into_module(module, |fragment: &mut Node<Fragment>| fragment.name.to_string());
  FuncRegistration::new_getter("type_condition")
    .with_params_info(["fragment: Fragment", "String"])
    .set_into_module(module, |fragment: &mut Node<Fragment>| {
      fragment.type_condition().to_string()
    });
  FuncRegistration::new_getter("directives")
    .with_params_info(["fragment: Fragment", "[Directive]"])
    .set_into_module(module, |fragment: &mut Node<Fragment>| {
      Dynamic::from_iter(fragment.directives.iter().cloned())
    });
}
