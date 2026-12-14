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

use super::execute::{MAX_ARRAY, MAX_MAP, MAX_OPERATIONS, MAX_STRING};
use super::registrar::{self, DEFAULT_SEARCH_LIMIT, MAX_PHRASE_BYTES, MAX_SEARCH_LIMIT, MAX_SEARCH_PHRASES};
use rhai::Engine;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::sync::LazyLock;

#[derive(Deserialize)]
struct Metadata {
  functions: Vec<Getter>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Getter {
  name: String,
  params: Vec<Receiver>,
  return_type: String,
}

#[derive(Deserialize)]
struct Receiver {
  #[serde(rename = "type")]
  type_name: String,
}

// Only the getter module is needed. Schema queries capture a schema and are registered separately.
fn property_reference() -> Result<String, serde_json::Error> {
  let mut engine = Engine::new_raw();
  engine.register_global_module(registrar::types::module().into());
  let metadata: Metadata = serde_json::from_str(&engine.gen_fn_metadata_to_json(false)?)?;
  let mut types = BTreeMap::<String, String>::new();
  for getter in metadata.functions {
    let [receiver] = getter.params.as_slice() else { continue };
    let name = getter.name.trim_start_matches("get$");
    types
      .entry(receiver.type_name.clone())
      .or_default()
      .push_str(&format!(" {name}: {},", getter.return_type));
  }
  Ok(
    types
      .into_iter()
      .map(|(name, properties)| format!("  {name} {{{properties} }}\n"))
      .collect(),
  )
}

/// Rhai API reference shared by CLI help and MCP `search`, available without loading a schema.
pub fn reference() -> String {
  static PROPERTIES: LazyLock<String> = LazyLock::new(|| {
    property_reference().unwrap_or_else(|err| format!("Could not read Rhai property metadata: {err}"))
  });
  format!(
    r#"Rhai API:
  Return plain data, not nodes. Quote reserved map keys: #{{name: a.name, "default": a.default_value?.text}}.
  Use .extract(0, 5) to slice arrays. print() goes to logs. Each script has a fresh scope.
  Avoid reserved names (use, is, call, default, _). Define helpers with fn or invoke closures via .call(...).
  fn arguments are copies (no .clone()); return changed arrays/maps. Don't capture the receiver in its own filter.
  Call depth limit: {} (closures count). Use a loop and array stack for traversal. Seed .reduce(|acc, x| ..., initial).
  Limits: {MAX_OPERATIONS} operations, 5s, {MAX_ARRAY} array items, {MAX_MAP} map entries, {MAX_STRING} string bytes. Filter before collecting.
  .sort() and .replace() mutate in place; like try/catch they return (). Return the changed variable afterwards.
  Patterns are case-insensitive substrings; "" matches all. Exact names are case-sensitive and throw if missing.
  .signature includes types, arguments and defaults. Check .deprecation_reason and input type .is_one_of separately.
  Example: get_root_fields_by_pattern("trip").query.map(|f| #{{
    field: f.signature, children: get_fields(get_type(f.type.named_type)).extract(0, 5).map(|c| c.signature)
  }})

  get_root_types() -> Map (present operation kinds to type names, e.g. .query)
  get_root_fields_by_pattern(pattern) -> RootFields (roots.query or roots["query"], likewise mutation/subscription)
  get_directive_definitions_by_pattern(pattern) -> [DirectiveDefinition]
  URL introspection omits custom directive applications. .is_builtin = standard GraphQL (including oneOf);
  built-in signatures may be normalized. .is_injected = supplied by MockQL (e.g. @mock if absent).
  Built-in scalar descriptions (ID, String, Int, Float, Boolean) come from Apollo, not the upstream server.
  get_types() -> [ExtendedType] (excludes __ introspection types; includes scalars)
  get_types_by_pattern(pattern) -> [ExtendedType] (includes __ introspection types)
  search_schema(query), search_schema(query, options) -> [SearchResult]. Local BM25; pass a string or 1–{MAX_SEARCH_PHRASES} independent phrases
    (≤{MAX_PHRASE_BYTES} UTF-8 bytes each). Expand synonyms yourself. Options: #{{kinds: ["field", "input_field"], limit: {DEFAULT_SEARCH_LIMIT}}}.
    Filter before ranking. Limit 1–{MAX_SEARCH_LIMIT}, default {DEFAULT_SEARCH_LIMIT}. Kinds: {}.
    Return hits directly for compact JSON or inspect hit.definition, the native definition at hit.coordinate.
  get_type(name) -> ExtendedType
  resolve_schema_coordinate(coordinate) -> native definition. Exact: Type, Type.field, Type.field(arg:),
    Input.field, Enum.VALUE, @directive or @directive(arg:). Accepts coordinates from get_references.
  get_input_types(field), get_input_types(directive), get_input_types(input) -> [ExtendedType]
    From field/directive arguments or one argument/input field. Nested objects, scalars and enums once each, breadth-first.
  get_references(name) -> Map of direct, non-introspection coordinates by named type:
    .fields, .arguments ("Owner.field(arg:)"), .input_fields, .directive_arguments (includes local directives)
  shortest_path(from, to) -> [String]? Type names in; fewest fields, then fewest "... on Type" steps.
    Output fields only; ignores arguments. Abstract targets allow overlapping types. Same: []; unreachable: (); unknown: error.
  Use get_type(f.type.named_type).kind for the named kind; f.type.type_kind only describes wrappers.
  For t: ExtendedType (list helpers return [] for inapplicable kinds):
    get_fields(t) -> [FieldDefinition]
    get_field(t, name) -> FieldDefinition
    get_input_fields(t) -> [InputValueDefinition]
    get_values(t) -> [EnumValueDefinition]
    get_interfaces(t) -> [ExtendedType]
    get_implementations(t) -> [ExtendedType] (concrete objects for an interface or union)
    is_abstract(t), is_interface(t), is_union(t), is_input_object(t), is_leaf(t) -> bool

  validate(source) -> [String] (compact diagnostics, [] if valid; fix build errors first, then revalidate)
  parse(source) -> ExecutableDocument (same validation, throws detailed errors)
  print_ast(node) -> GraphQL source from a parsed document or a visit() AST map/subtree. Recheck edits with validate(source).
  visit(root, visitor) -> AST map or reduced value. Example: visit(doc, #{{Field: |f| print(f.name.value)}})
  visit(root, visitor, visitorKeys) replaces child keys, e.g. #{{Document: ["definitions"]}}.
    GraphQL.js syntax walk (no loc): fragments once in source order. Kinds (e.g. Kind.FIELD): {}.
    Callback |node, key, parent, path, ancestors| (omit trailing args) or #{{enter: fn1, leave: fn2}}.
    Top-level enter/leave are fallbacks. Return () to continue, false to skip on enter, BREAK to stop,
    REMOVE to delete or a replacement. Original unchanged. Return your collected result after visit, not the whole AST.
    Lowercase keys select the typed walk instead: visit(doc, #{{field: |f| print(f.response_key)}}).
    Expands each spread, returns (), no edits. Keys: {}. Field.parent_type is the enclosing type.
    InlineFragment.parent_type is refined; .enclosing_type is the outer type.

Read-only properties (? means absent = (); kind values are lowercase strings):
{}"#,
    Engine::new_raw().max_call_levels(),
    registrar::SEARCH_KINDS.join(", "),
    registrar::visitor_kinds(),
    registrar::VISITOR_KEYS.join(", "),
    *PROPERTIES
  )
}

#[test]
fn reference_lists_exactly_the_registered_functions() {
  let schema = crate::to_schema_with_mock_directive(include_str!("../../graphql/schema.graphql")).unwrap();
  let mut engine = Engine::new_raw();
  registrar::register(&mut engine, schema);
  let signatures = engine.gen_fn_signatures(false);
  let signature = |s: &str| {
    let (name, rest) = s.split_once('(').unwrap();
    let (params, _) = rest.split_once(')').unwrap();
    (
      name.trim().to_owned(),
      params.split(',').filter(|p| !p.trim().is_empty()).count(),
    )
  };
  let mut registered: Vec<_> = signatures
    .iter()
    .filter(|s| !s.starts_with("get$") && !s.starts_with("index$get$"))
    .map(|s| signature(s))
    .collect();

  // The reference puts functions at the start of a line or groups them with commas.
  let reference = reference();
  let mut documented: Vec<_> = regex::Regex::new(r"(?m)(?:^ +|, )([a-z_][a-z_0-9]*\([^()]*\))")
    .unwrap()
    .captures_iter(&reference)
    .map(|m| signature(&m[1]))
    .collect();
  registered.sort_unstable();
  documented.sort_unstable();
  assert_eq!(registered, documented);
}
