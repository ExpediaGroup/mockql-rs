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

//! Register both `search_schema` overloads against the same schema and lazy index.
//! `definition` connects Rhai request validation, coordinate collection, and ranked search.

mod coordinates;
mod definition;
mod index;
mod request;
#[cfg(test)]
mod tests;

use crate::codemode::registrar::{DEFAULT_SEARCH_LIMIT, MAX_PHRASE_BYTES, MAX_SEARCH_LIMIT, SEARCH_KINDS};
use apollo_compiler::Schema;
use apollo_compiler::validation::Valid;
use rhai::{Dynamic, FuncRegistration, Map, Module};
use std::cell::OnceCell;
use std::rc::Rc;

pub(super) fn register(module: &mut Module, schema: &Rc<Valid<Schema>>) {
  let schema = Rc::clone(schema);
  let index = OnceCell::new();
  let search = Rc::new(move |query: Dynamic, options: Map| definition::search_schema(&schema, &index, query, options));
  let plain = Rc::clone(&search);
  FuncRegistration::new("search_schema")
    .in_global_namespace()
    .with_params_info(["query: String", "[SearchResult]"])
    .with_comments([
      &format!("/// Local BM25 search. Append likely schema terms to the question in one string (≤{MAX_PHRASE_BYTES} UTF-8 bytes)."),
      "/// Return hits directly for compact JSON or inspect hit.definition at hit.coordinate.",
    ])
    .set_into_module(module, move |query: Dynamic| plain(query, Map::new()));
  FuncRegistration::new("search_schema")
    .in_global_namespace()
    .with_params_info(["query: String", "options: Map", "[SearchResult]"])
    .with_comments([
      &format!(
        "/// A multiword query follows return types for field-only or object/interface searches. Options: #{{kinds: [\"field\"], limit: {DEFAULT_SEARCH_LIMIT}, on: \"OwnerType\"}}."
      ),
      "/// `on` takes an exact case-sensitive object or interface name, implies kinds: [\"field\"], and ranks that owner's output fields lexically (no return-type graph) before the limit.",
      &format!(
        "/// Limit 1–{MAX_SEARCH_LIMIT}, default {DEFAULT_SEARCH_LIMIT}. Kinds: {}.",
        SEARCH_KINDS.join(", ")
      ),
    ])
    .set_into_module(module, move |query: Dynamic, options: Map| search(query, options));
}
