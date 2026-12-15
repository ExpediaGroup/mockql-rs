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

use super::super::validate::checked_document;
use apollo_compiler::validation::Valid;
use apollo_compiler::{ExecutableDocument, Schema};

pub(super) fn parse(schema: &Valid<Schema>, source: &str) -> Result<ExecutableDocument, String> {
  checked_document(schema, source, |errors| vec![errors.to_string()]).map_err(|messages| messages.join("\n"))
}
