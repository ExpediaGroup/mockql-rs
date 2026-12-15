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

//! Expose schema inspection, validation and host-provided execution to Rhai.

mod functions;
pub(super) mod types;

use super::tools::ScriptContext;
use apollo_compiler::Schema;
use apollo_compiler::validation::Valid;
use rhai::Engine;
use std::rc::Rc;

// The search bindings and the generated Rhai reference share these limits and kinds.
pub(super) const MAX_SEARCH_PHRASES: usize = 8;
pub(super) const MAX_PHRASE_BYTES: usize = 500;
pub(super) const DEFAULT_SEARCH_LIMIT: usize = 10;
pub(super) const MAX_SEARCH_LIMIT: usize = 50;
pub(super) const SEARCH_KINDS: &[&str] = &[
  "scalar",
  "object",
  "interface",
  "union",
  "enum",
  "input_object",
  "field",
  "argument",
  "input_field",
  "enum_value",
  "directive",
  "directive_argument",
];

pub(super) const VISITOR_KEYS: &[&str] = &[
  "document",
  "operation",
  "fragment",
  "selection_set",
  "selection",
  "field",
  "inline_fragment",
  "fragment_spread",
  "variable_definition",
  "type",
  "directive",
  "argument",
  "value",
];

pub(super) fn register(engine: &mut Engine, schema: Valid<Schema>, context: Rc<ScriptContext>) {
  let mut module = types::module();
  functions::register(&mut module, &Rc::new(schema), context);
  engine.register_global_module(module.into());
}
