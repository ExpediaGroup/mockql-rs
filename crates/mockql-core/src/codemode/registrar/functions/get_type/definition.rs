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

use super::super::ScriptResult;
use apollo_compiler::Schema;
use apollo_compiler::schema::ExtendedType;

pub(in super::super) fn lookup_type<'s>(
  schema: &'s Schema,
  caller: &str,
  name: &str,
) -> ScriptResult<&'s ExtendedType> {
  schema.types.get(name).ok_or_else(|| {
    if let Some(found) = schema.types.keys().find(|n| n.eq_ignore_ascii_case(name)) {
      format!("{caller}: schema has no type named `{name}`; did you mean `{found}`?").into()
    } else {
      format!("{caller}: schema has no type named `{name}`; use get_types_by_pattern to find names").into()
    }
  })
}

pub(super) fn get_type(schema: &Schema, name: &str) -> ScriptResult<ExtendedType> {
  lookup_type(schema, "get_type", name).cloned()
}
