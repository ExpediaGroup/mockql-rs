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
use crate::codemode::registrar::types::native_definition;
use apollo_compiler::Schema;
use apollo_compiler::coordinate::{SchemaCoordinate, SchemaCoordinateLookup as Lookup};
use rhai::Dynamic;

pub(in super::super) fn lookup<'s>(schema: &'s Schema, text: &str) -> ScriptResult<Lookup<'s>> {
  let coordinate = text.parse::<SchemaCoordinate>().map_err(|_| {
    format!("resolve_schema_coordinate: invalid `{text}`; use Type, Type.field, Type.field(arg:), Input.field, Enum.VALUE, @directive or @directive(arg:)")
  })?;
  coordinate
    .lookup(schema)
    .map_err(|err| format!("resolve_schema_coordinate: `{text}`: {err}").into())
}

pub(super) fn resolve_schema_coordinate(schema: &Schema, text: &str) -> ScriptResult<Dynamic> {
  native_definition(lookup(schema, text)?)
    .ok_or_else(|| format!("resolve_schema_coordinate: unsupported coordinate `{text}`").into())
}
