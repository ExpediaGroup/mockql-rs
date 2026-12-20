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

//! Rank fields per intent, keep their root paths and neighbours, then render the largest prefix that fits.

use super::super::search_schema::{SharedIndex, ranked_fields};
use super::super::{ImplementerIndex, ScriptResult};
use super::request::SliceRequest;
use super::{graph, render};
use apollo_compiler::Schema;
use apollo_compiler::validation::Valid;
use rhai::{Dynamic, Map};
use std::rc::Rc;

pub(super) fn slice_schema(
  schema: &Rc<Valid<Schema>>,
  index: &SharedIndex,
  implementers: &ImplementerIndex,
  intent: Dynamic,
  options: Map,
) -> ScriptResult<String> {
  // Reject bad input and a missing root before the lazy index is built.
  let request = SliceRequest::parse(intent, options)?;
  let root = request.root(schema)?;
  let owners = graph::owners(schema, implementers, root);
  let ranked = ranked_fields(schema, index, request.intents, &owners)?;
  let keys = graph::select(schema, &owners, root, &ranked);
  Ok(render::fit(schema, request.operation, &keys, request.max_bytes))
}
