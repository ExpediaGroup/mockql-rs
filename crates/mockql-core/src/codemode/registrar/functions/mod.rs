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

//! Each function folder pairs its Rhai registration with its GraphQL implementation.

mod describe_type;
mod execute_operation;
mod find_paths;
mod find_references;
mod follow_fields;
mod get_directive_definitions_by_pattern;
mod get_fields;
mod get_fields_by_pattern;
mod get_implementations;
mod get_input_fields;
mod get_input_types;
mod get_interfaces;
mod get_references;
mod get_root_fields_by_pattern;
mod get_type;
mod get_types_by_pattern;
mod get_values;
mod options;
mod parse;
mod print_ast;
mod resolve_schema_coordinate;
mod search_schema;
mod shortest_path;
mod slice_schema;
mod utilities;
mod validate;
mod validate_request;
mod visit;

use apollo_compiler::Schema;
use apollo_compiler::validation::Valid;
use apollo_compiler::{Name, collections::HashMap, schema::Implementers};
use rhai::{EvalAltResult, Module};
use std::cell::OnceCell;
use std::rc::Rc;

type ScriptResult<T> = Result<T, Box<EvalAltResult>>;
type ImplementerIndex = OnceCell<HashMap<Name, Implementers>>;

pub(super) fn register(module: &mut Module, schema: &Rc<Valid<Schema>>, context: Rc<super::ScriptContext>) {
  let implementers = Rc::new(ImplementerIndex::new());
  describe_type::register(module, schema, Rc::clone(&implementers));
  execute_operation::register(module, schema, context);
  find_paths::register(module, schema, Rc::clone(&implementers));
  let references = Rc::new(get_references::ReferenceIndex::new());
  find_references::register(module, schema, Rc::clone(&references));
  follow_fields::register(module, schema, Rc::clone(&implementers));
  get_directive_definitions_by_pattern::register(module, schema);
  get_fields::register(module, schema);
  get_fields_by_pattern::register(module, schema);
  get_implementations::register(module, schema, Rc::clone(&implementers));
  get_input_fields::register(module, schema);
  get_input_types::register(module, schema);
  get_interfaces::register(module, schema);
  get_references::register(module, schema, references);
  get_root_fields_by_pattern::register(module, schema);
  get_type::register(module, schema);
  get_types_by_pattern::register(module, schema);
  get_values::register(module, schema);
  parse::register(module, schema);
  print_ast::register(module);
  resolve_schema_coordinate::register(module, schema);
  // search_schema and slice_schema share one lazy index build per schema.
  let index = Rc::new(search_schema::SharedIndex::new(Rc::clone(&implementers)));
  search_schema::register(module, schema, Rc::clone(&index));
  shortest_path::register(module, schema, implementers);
  slice_schema::register(module, schema, index);
  utilities::register(module);
  validate::register(module, schema);
  validate_request::register(module, schema);
  visit::register(module);
}
