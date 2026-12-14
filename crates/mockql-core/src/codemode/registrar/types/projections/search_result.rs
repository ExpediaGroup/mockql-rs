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

//! Keep the native definition available to Rhai, but return only compact evidence as JSON.

use super::super::optional;
use super::super::schema::{directive_signature, field_signature, input_signature, native_definition, type_signature};
use crate::codemode::registrar::SEARCH_KINDS;
use apollo_compiler::coordinate::SchemaCoordinateLookup as Lookup;
use apollo_compiler::{Name, Node};
use rhai::{Dynamic, FuncRegistration, ImmutableString, Map, Module};

#[derive(Clone)]
pub(in crate::codemode::registrar) struct SearchResult {
  coordinate: ImmutableString,
  kind: &'static str,
  name: Name,
  signature: ImmutableString,
  description: Option<Node<str>>,
  definition: Dynamic,
}

impl SearchResult {
  pub(in crate::codemode::registrar) fn try_new(
    coordinate: String,
    kind: &'static str,
    element: Lookup<'_>,
  ) -> Result<Self, String> {
    let unsupported = || format!("search_schema: unsupported coordinate `{coordinate}`");
    let (name, signature, description) = match element {
      Lookup::Type(t) => (t.name(), type_signature(t), t.description()),
      Lookup::Field(f) => (&f.name, field_signature(f), f.description.as_ref()),
      Lookup::InputField(i) => (&i.name, input_signature(i), i.description.as_ref()),
      Lookup::Argument(a) => (&a.name, input_signature(a), a.description.as_ref()),
      Lookup::EnumValue(v) => (&v.value, v.value.to_string(), v.description.as_ref()),
      Lookup::Directive(d) => (&d.name, directive_signature(d), d.description.as_ref()),
      _ => return Err(unsupported()),
    };
    let definition = native_definition(element).ok_or_else(unsupported)?;
    Ok(Self {
      coordinate: coordinate.into(),
      kind,
      name: name.clone(),
      signature: signature.into(),
      description: description.cloned(),
      definition,
    })
  }
}

pub(in crate::codemode) fn compact_search_result(value: &Dynamic) -> Option<Map> {
  let hit = value.read_lock::<SearchResult>()?;
  Some(Map::from_iter([
    ("coordinate".into(), hit.coordinate.clone().into()),
    ("kind".into(), hit.kind.into()),
    ("signature".into(), hit.signature.clone().into()),
  ]))
}

pub(super) fn register(module: &mut Module) {
  module.set_custom_type::<SearchResult>("SearchResult");
  FuncRegistration::new_getter("coordinate")
    .with_params_info(["hit: SearchResult", "String"])
    .set_into_module(module, |hit: &mut SearchResult| hit.coordinate.clone());
  FuncRegistration::new_getter("kind")
    .with_params_info(["hit: SearchResult", &SEARCH_KINDS.join("|")])
    .set_into_module(module, |hit: &mut SearchResult| hit.kind);
  FuncRegistration::new_getter("name")
    .with_params_info(["hit: SearchResult", "String"])
    .set_into_module(module, |hit: &mut SearchResult| hit.name.to_string());
  FuncRegistration::new_getter("signature")
    .with_params_info(["hit: SearchResult", "String"])
    .set_into_module(module, |hit: &mut SearchResult| hit.signature.clone());
  FuncRegistration::new_getter("description")
    .with_params_info(["hit: SearchResult", "String?"])
    .set_into_module(module, |hit: &mut SearchResult| optional(hit.description.as_ref()));
  FuncRegistration::new_getter("definition")
    .with_params_info([
      "hit: SearchResult",
      "ExtendedType|FieldDefinition|InputValueDefinition|EnumValueDefinition|DirectiveDefinition",
    ])
    .set_into_module(module, |hit: &mut SearchResult| hit.definition.clone());
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn compact_directive_keeps_defaults_and_locations_without_descriptions() {
    let schema = crate::to_schema_with_mock_directive(
      r#""Directive docs" directive @tag("Argument docs" n: Int = 3) repeatable on FIELD | OBJECT
       type Query { id: ID }"#,
    )
    .unwrap();
    let definition = Lookup::Directive(&schema.directive_definitions["tag"]);
    let hit = Dynamic::from(SearchResult::try_new("@tag".into(), "directive", definition).unwrap());
    let compact = Dynamic::from_map(compact_search_result(&hit).unwrap());
    assert_eq!(
      rhai::serde::from_dynamic::<serde_json::Value>(&compact).unwrap(),
      serde_json::json!({
        "coordinate": "@tag",
        "kind": "directive",
        "signature": "directive @tag(n: Int = 3) repeatable on FIELD | OBJECT"
      })
    );
  }
}
