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

use super::definition::{Break, handlers};
use super::{Remove, ScriptResult, ast};
use apollo_compiler::ExecutableDocument;
use rhai::{Array, Dynamic, FnPtr, INT, ImmutableString, Map, NativeCallContext};
use std::collections::HashMap;

struct Callback {
  function: FnPtr,
  arity: usize,
}

impl Callback {
  fn new(ctx: &NativeCallContext, function: FnPtr) -> Self {
    // Captured variables are curried arguments, not part of the visitor signature.
    let arity = (0..=5)
      .rev()
      .find(|n| {
        ctx.iter_namespaces().any(|m| {
          m.get_script_fn(function.fn_name(), n + function.curry().len())
            .is_some()
        })
      })
      .unwrap_or(1);
    Self { function, arity }
  }

  fn call(
    &self,
    ctx: &NativeCallContext,
    visitor: &mut Dynamic,
    node: &Dynamic,
    path: &Array,
    parents: &[&Dynamic],
  ) -> ScriptResult<Dynamic> {
    let mut args = Vec::with_capacity(self.arity);
    if self.arity >= 1 {
      args.push(node.clone());
    }
    if self.arity >= 2 {
      args.push(path.last().cloned().unwrap_or_default());
    }
    if self.arity >= 3 {
      args.push(parents.last().copied().cloned().unwrap_or_default());
    }
    if self.arity >= 4 {
      args.push(Dynamic::from_array(path.clone()));
    }
    if self.arity >= 5 {
      let ancestors = &parents[..parents.len().saturating_sub(1)];
      args.push(Dynamic::from_iter(ancestors.iter().copied().cloned()));
    }
    self.function.call_raw(ctx, Some(visitor), args)
  }
}

struct Visitor<'a> {
  ctx: NativeCallContext<'a>,
  visitor: Dynamic,
  callbacks: HashMap<String, [Option<Callback>; 2]>,
  keys: Option<HashMap<String, Vec<ImmutableString>>>,
  path: Array,
  remaining: usize,
  stopped: bool,
}

pub(super) fn visit(ctx: NativeCallContext, root: Dynamic, visitor: Map, keys: Option<Map>) -> ScriptResult<Dynamic> {
  let mut callbacks = HashMap::new();
  // The empty key holds the generic enter/leave pair. A kind overrides both phases.
  for kind in visitor
    .keys()
    .map(|k| k.as_str())
    .filter(|k| !matches!(*k, "enter" | "leave"))
    .chain([""])
  {
    let (enter, leave) = handlers(&visitor, kind)?;
    callbacks.insert(
      kind.to_owned(),
      [enter, leave].map(|f| f.map(|f| Callback::new(&ctx, f))),
    );
  }
  let keys = keys
    .map(|keys| rhai::serde::from_dynamic(&Dynamic::from_map(keys)))
    .transpose()?;
  let root = match root.try_cast_result::<ExecutableDocument>() {
    Ok(doc) => ast::document(&doc),
    Err(node) => node,
  };
  let mut walk = Visitor {
    ctx,
    visitor: Dynamic::from_map(visitor),
    callbacks,
    keys,
    path: vec![],
    remaining: super::MAX_EVENTS,
    stopped: false,
  };
  let result = walk.node(&root, &[], None)?.unwrap_or(root);
  Ok(if result.is::<Remove>() { Dynamic::UNIT } else { result })
}

fn kind(node: &Dynamic) -> Option<ImmutableString> {
  node.as_map_ref().ok()?.get("kind")?.clone().try_cast()
}

impl Visitor<'_> {
  fn callback(&mut self, kind: &str, phase: usize, node: &Dynamic, parents: &[&Dynamic]) -> ScriptResult<Dynamic> {
    let Some(handler) = self
      .callbacks
      .get(kind)
      .or_else(|| self.callbacks.get(""))
      .and_then(|pair| pair[phase].as_ref())
    else {
      return Ok(Dynamic::UNIT);
    };
    let result = handler.call(&self.ctx, &mut self.visitor, node, &self.path, parents)?;
    self.stopped = result.is::<Break>();
    Ok(result)
  }

  // GraphQL.js defers edits until leaving the parent. BREAK returns the last pending edit
  // in the current sibling list, or the original root if that list is empty.
  fn node(
    &mut self,
    original: &Dynamic,
    parents: &[&Dynamic],
    previous: Option<&Dynamic>,
  ) -> ScriptResult<Option<Dynamic>> {
    if self.path.len() > 128 {
      return Err("visit: AST path exceeds 128 steps; visit a smaller subtree".into());
    }
    if self.remaining == 0 {
      return Err("visit: traversal limit exceeded".into());
    }
    self.remaining -= 1;
    if original.is_array() {
      return self.array(original, parents);
    }
    let original_kind = kind(original).ok_or("visit: expected a parsed document or AST map with a string kind")?;
    let entered = self.callback(&original_kind, 0, original, parents)?;
    if self.stopped {
      return Ok(previous.cloned());
    }
    if entered.as_bool() == Ok(false) {
      return Ok(None);
    }
    let changed = !entered.is_unit();
    let node = if changed { &entered } else { original };
    let Some(current_kind) = kind(node) else {
      return Ok(Some(entered));
    };
    let keys = match &self.keys {
      Some(keys) => keys.get(current_kind.as_str()).cloned().unwrap_or_default(),
      None => ast::KEYS
        .iter()
        .find(|(k, _)| *k == current_kind.as_str())
        .into_iter()
        .flat_map(|(_, keys)| keys.iter().map(|k| ImmutableString::from(*k)))
        .collect(),
    };
    let mut edits: Vec<(ImmutableString, Dynamic)> = Vec::new();
    if !keys.is_empty() {
      let map = node.as_map_ref().map_err(|_| "visit: expected an AST map")?;
      let mut chain = parents.to_vec();
      chain.push(node);
      for key in keys {
        let Some(child) = map.get(key.as_str()).filter(|v| !v.is_unit()) else {
          continue;
        };
        self.path.push(key.clone().into());
        let edit = self.node(child, &chain, edits.last().map(|(_, value)| value))?;
        self.path.pop();
        if self.stopped {
          return Ok(edit);
        }
        if let Some(value) = edit {
          edits.push((key, value));
        }
      }
    }
    let edited = if edits.is_empty() {
      None
    } else {
      let mut map = node.as_map_ref().map_err(|_| "visit: expected an AST map")?.clone();
      for (key, value) in edits {
        map.insert(
          key.as_str().into(),
          if value.is::<Remove>() { Dynamic::UNIT } else { value },
        );
      }
      Some(Dynamic::from_map(map))
    };
    let left = self.callback(&current_kind, 1, edited.as_ref().unwrap_or(node), parents)?;
    if self.stopped {
      return Ok(if changed { Some(entered) } else { previous.cloned() });
    }
    if left.is_unit() {
      return Ok(edited.or_else(|| changed.then_some(entered)));
    }
    if left.as_bool() == Ok(false) {
      return Ok(changed.then_some(entered));
    }
    Ok(Some(left))
  }

  fn array(&mut self, node: &Dynamic, parents: &[&Dynamic]) -> ScriptResult<Option<Dynamic>> {
    let array = node.as_array_ref().map_err(|_| "visit: expected an array")?;
    let mut chain = parents.to_vec();
    chain.push(node);
    let mut edits: Vec<(usize, Dynamic)> = Vec::new();
    for (i, child) in array.iter().enumerate() {
      if child.is_unit() {
        continue;
      }
      self.path.push((i as INT).into());
      let edit = self.node(child, &chain, edits.last().map(|(_, value)| value))?;
      self.path.pop();
      if self.stopped {
        return Ok(edit);
      }
      if let Some(value) = edit {
        edits.push((i, value));
      }
    }
    if edits.is_empty() {
      return Ok(None);
    }
    let mut output = Vec::with_capacity(array.len());
    let mut start = 0;
    for (index, value) in edits {
      output.extend_from_slice(&array[start..index]);
      if !value.is::<Remove>() {
        output.push(value);
      }
      start = index + 1;
    }
    output.extend_from_slice(&array[start..]);
    Ok(Some(Dynamic::from_array(output)))
  }
}
