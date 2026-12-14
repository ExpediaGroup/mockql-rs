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

mod executable_document;
mod field;
mod fragment;
mod fragment_spread;
mod inline_fragment;
mod operation;
mod selection;
mod selection_set;
mod variable_definition;

use apollo_compiler::{Name, Node};
use rhai::Module;

// Apollo stores the enclosing type on the selection set, not its individual selections.
#[derive(Clone)]
pub(in crate::codemode::registrar) struct Selected<T: 'static> {
  pub node: Node<T>,
  pub parent: Name,
}

pub(super) fn register(module: &mut Module) {
  executable_document::register(module);
  operation::register(module);
  variable_definition::register(module);
  fragment::register(module);
  fragment_spread::register(module);
  inline_fragment::register(module);
  selection_set::register(module);
  selection::register(module);
  field::register(module);
}
