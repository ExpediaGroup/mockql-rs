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

use super::super::utilities::matches_pattern;
use apollo_compiler::Schema;
use rhai::Dynamic;

pub(super) fn get_types(schema: &Schema) -> Dynamic {
  Dynamic::from_iter(schema.types.values().filter(|t| !t.name().starts_with("__")).cloned())
}

pub(super) fn get_types_by_pattern(schema: &Schema, pattern: &str) -> Dynamic {
  Dynamic::from_iter(
    schema
      .types
      .values()
      .filter(|t| matches_pattern(t.name().as_str(), pattern))
      .cloned(),
  )
}
