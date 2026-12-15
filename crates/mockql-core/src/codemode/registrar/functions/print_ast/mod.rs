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

use rhai::{FuncRegistration, Module};

pub(super) fn register(module: &mut Module) {
  FuncRegistration::new("print_ast")
    .in_global_namespace()
    .with_params_info(["node: Dynamic", "String"])
    .with_comments([
      "/// Print GraphQL source from a parsed document, visit AST map or subtree. Recheck edits with validate(source).",
    ])
    .set_into_module(module, definition::print_ast);
}
