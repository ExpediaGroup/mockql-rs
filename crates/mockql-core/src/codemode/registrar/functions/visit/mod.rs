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

pub(in crate::codemode) fn kinds() -> String {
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
  let mut kinds = Map::new();
  for &(kind, _) in ast::KEYS {
    let mut key = String::new();
    for c in kind.chars() {
      if c.is_uppercase() && !key.is_empty() {
        key.push('_');
      }
      key.push(c.to_ascii_uppercase());
    }
    kinds.insert(key.into(), kind.into());
  }
  module.set_var("Kind", kinds);
  FuncRegistration::new("visit")
    .in_global_namespace()
    .with_params_info(["root: Dynamic", "visitor: Map", "Dynamic"])
    .set_into_module(module, |ctx: NativeCallContext, root: Dynamic, visitor: Map| {
      visit(ctx, root, visitor, None)
    });
  FuncRegistration::new("visit")
    .in_global_namespace()
    .with_params_info(["root: Dynamic", "visitor: Map", "visitorKeys: Map", "Dynamic"])
    .set_into_module(
      module,
      |ctx: NativeCallContext, root: Dynamic, visitor: Map, keys: Map| visit(ctx, root, visitor, Some(keys)),
    );
}
