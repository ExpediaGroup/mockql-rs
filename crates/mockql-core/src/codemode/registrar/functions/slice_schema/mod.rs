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

//! Register both `slice_schema` overloads against the shared search index.
//! `definition` connects request validation, ranked search, root traversal and SDL rendering.

mod definition;
mod graph;
mod render;
mod request;
#[cfg(test)]
mod tests;

use super::search_schema::SharedIndex;
use crate::codemode::registrar::{MAX_INTENTS, MAX_PHRASE_BYTES};
use apollo_compiler::Schema;
use apollo_compiler::validation::Valid;
use request::{DEFAULT_MAX_BYTES, MAX_BYTES, SHORT_WORDS, WORD_BYTES};
use rhai::{Dynamic, FuncRegistration, Map, Module};
use std::rc::Rc;

/// An output field as `(owner type, field name)`.
type Coord<'s> = (&'s str, &'s str);

pub(super) fn register(module: &mut Module, schema: &Rc<Valid<Schema>>, index: Rc<SharedIndex>) {
  let schema = Rc::clone(schema);
  let slice = Rc::new(move |intent: Dynamic, options: Map| definition::slice_schema(&schema, &index, intent, options));
  let plain = Rc::clone(&slice);
  FuncRegistration::new("slice_schema")
    .in_global_namespace()
    .with_params_info(["intent: String | [String]", "String"])
    .with_comments([
      &format!(
        "/// Compact SDL excerpt for 1–{MAX_INTENTS} nonblank intents (each ≤{MAX_PHRASE_BYTES} UTF-8 bytes): ranked fields, their root paths and nearby fields."
      ),
      "/// Keeps each topic's leading hit, then favors shared query fields. Commands and coordinates use round robin. Returns \"\" when no reachable match fits.",
      "/// Excerpts can omit optional arguments and parts of types, inputs, enums or unions. Validate against the full schema.",
    ])
    .set_into_module(module, move |intent: Dynamic| plain(intent, Map::new()));
  FuncRegistration::new("slice_schema")
    .in_global_namespace()
    .with_params_info(["intent: String | [String]", "options: Map", "String"])
    .with_comments([
      "/// Options include max_bytes and operation. The default operation is query.",
      &format!(
        "/// max_bytes caps SDL at 1–{MAX_BYTES} UTF-8 bytes. Defaults to {MAX_BYTES} for one phrase of 2–{SHORT_WORDS} words, {WORD_BYTES} for a single query word (ASCII letters), {DEFAULT_MAX_BYTES} otherwise."
      ),
      "/// Use query, mutation or subscription with a root in the schema.",
    ])
    .set_into_module(module, move |intent: Dynamic, options: Map| slice(intent, options));
}
