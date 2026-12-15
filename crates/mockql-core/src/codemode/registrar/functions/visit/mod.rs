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

mod ast;
mod definition;
mod walk;

use super::ScriptResult;
use apollo_compiler::ExecutableDocument;
pub(super) use ast::document;
use rhai::{Dynamic, FuncRegistration, Map, Module, NativeCallContext};

const MAX_EVENTS: usize = 100_000;

#[derive(Clone)]
struct Remove;

fn kinds() -> String {
  ast::KEYS.iter().map(|(kind, _)| *kind).collect::<Vec<_>>().join(", ")
}

fn visit(context: NativeCallContext, root: Dynamic, visitor: Map, keys: Option<Map>) -> ScriptResult<Dynamic> {
  // Lowercase kinds are the original typed, spread-expanding interface.
  let mut expanded = false;
  let mut syntax = keys.is_some();
  for (key, handler) in &visitor {
    match key.as_str() {
      "enter" | "leave" => {
        if !handler.is::<rhai::FnPtr>() {
          return Err(format!("visit: `{key}` must be a function").into());
        }
        continue;
      }
      k if crate::codemode::registrar::VISITOR_KEYS.contains(&k) => expanded = true,
      k if ast::KEYS.iter().any(|(kind, _)| *kind == k) => syntax = true,
      _ => return Err(format!("visit: unknown callback `{key}`; use enter, leave or {}", kinds()).into()),
    }
    if let Ok(pair) = handler.as_map_ref()
      && let Some(unknown) = pair.keys().find(|name| !matches!(name.as_str(), "enter" | "leave"))
    {
      return Err(format!("visit: unknown `{key}.{unknown}`; use enter or leave").into());
    }
  }
  if expanded {
    if syntax {
      return Err("visit: don't mix lowercase typed callbacks with GraphQL.js kinds or visitorKeys".into());
    }
    let mut doc = root
      .try_cast::<ExecutableDocument>()
      .ok_or("visit: lowercase visitors require a parsed document")?;
    definition::visit(context, &mut doc, visitor)?;
    return Ok(Dynamic::UNIT);
  }
  walk::visit(context, root, visitor, keys)
}

pub(super) fn register(module: &mut Module) {
  module.set_var("BREAK", definition::Break);
  module.set_var("REMOVE", Remove);
  let mut kind_constants = Map::new();
  for &(kind, _) in ast::KEYS {
    let mut key = String::new();
    for c in kind.chars() {
      if c.is_uppercase() && !key.is_empty() {
        key.push('_');
      }
      key.push(c.to_ascii_uppercase());
    }
    kind_constants.insert(key.into(), kind.into());
  }
  module.set_var("Kind", kind_constants);
  FuncRegistration::new("visit")
    .in_global_namespace()
    .with_params_info(["root: Dynamic", "visitor: Map", "Dynamic"])
    .with_comments([
      "/// Walk an AST and return a map or reduced value. Example: visit(doc, #{Field: |f| print(f.name.value)})",
      &format!("/// GraphQL.js syntax walk (no loc): fragments once in source order. Kinds (e.g. Kind.FIELD): {}.", kinds()),
      "/// Callback |node, key, parent, path, ancestors| (omit trailing args) or #{enter: fn1, leave: fn2}.",
      "/// Top-level enter/leave are fallbacks. Return () to continue, false to skip on enter, BREAK to stop,",
      "/// REMOVE to delete or a replacement. Original unchanged. Return your collected result, not the whole AST.",
      "/// Lowercase keys select the typed walk instead: visit(doc, #{field: |f| print(f.response_key)}).",
      &format!("/// Expands each spread, returns (), no edits. Keys: {}.", crate::codemode::registrar::VISITOR_KEYS.join(", ")),
      "/// Field.parent_type is the enclosing type. InlineFragment.parent_type is refined; .enclosing_type is the outer type.",
    ])
    .set_into_module(module, |ctx: NativeCallContext, root: Dynamic, visitor: Map| {
      visit(ctx, root, visitor, None)
    });
  FuncRegistration::new("visit")
    .in_global_namespace()
    .with_params_info(["root: Dynamic", "visitor: Map", "visitorKeys: Map", "Dynamic"])
    .with_comments(["/// Override child keys for the syntax walk, e.g. #{Document: [\"definitions\"]}. Not valid with lowercase callbacks."])
    .set_into_module(
      module,
      |ctx: NativeCallContext, root: Dynamic, visitor: Map, keys: Map| visit(ctx, root, visitor, Some(keys)),
    );
}
