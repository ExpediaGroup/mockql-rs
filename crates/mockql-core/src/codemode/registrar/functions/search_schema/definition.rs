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

//! Resolve only the coordinates that survive ranking and the result limit.

use super::super::{ScriptResult, resolve_schema_coordinate};
use super::index::SearchIndex;
use super::request::SearchRequest;
use crate::codemode::registrar::types::SearchResult;
use apollo_compiler::Schema;
use apollo_compiler::validation::Valid;
use rhai::{Array, Dynamic, Map};
use std::cell::OnceCell;
use std::rc::Rc;

pub(super) fn search_schema(
  schema: &Rc<Valid<Schema>>,
  index: &OnceCell<tantivy::Result<SearchIndex>>,
  query: Dynamic,
  options: Map,
) -> ScriptResult<Array> {
  let request = SearchRequest::parse(query, options)?;
  request.validate_owner(schema)?;
  // Both overloads share one build attempt per schema, including a failed build.
  let index = index
    .get_or_init(|| SearchIndex::build(Rc::clone(schema)))
    .as_ref()
    .map_err(|e| format!("search_schema: index build failed: {e}"))?;
  let candidates = index.search(&request).map_err(|e| format!("search_schema: {e}"))?;
  candidates
    .into_iter()
    .map(|candidate| {
      let definition = resolve_schema_coordinate::lookup(schema, &candidate.coordinate)?;
      let result = SearchResult::try_new("search_schema", candidate.coordinate, candidate.kind, definition)?;
      Ok(Dynamic::from(result))
    })
    .collect()
}
