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

//! Depth-first traversal of validated operations, including fragment spreads.

use super::super::ScriptResult;
use crate::codemode::registrar::types::Selected;
use apollo_compiler::ast::{Argument, Directive, Type, Value, VariableDefinition};
use apollo_compiler::executable::{
  Field, Fragment, FragmentSpread, InlineFragment, Operation, Selection, SelectionSet,
};
use apollo_compiler::{ExecutableDocument, Name, Node};
use rhai::{Dynamic, FnPtr, Map, NativeCallContext};

#[derive(Clone)]
pub(super) struct Break;

enum Event<'a> {
  Document(&'a ExecutableDocument),
  Operation(&'a Node<Operation>),
  Variable(&'a Node<VariableDefinition>),
  Type(&'a Type),
  Fragment(&'a Node<Fragment>),
  SelectionSet(&'a SelectionSet),
  Selection(&'a Selection, &'a Name),
  Field(&'a Node<Field>, &'a Name),
  Spread(&'a Node<FragmentSpread>),
  Inline(&'a Node<InlineFragment>, &'a Name),
  Directive(&'a Node<Directive>),
  Argument(&'a Node<Argument>),
  Value(&'a Node<Value>),
  Leave(FnPtr, Dynamic),
}

pub(super) fn handlers(visitor: &Map, kind: &str) -> ScriptResult<(Option<FnPtr>, Option<FnPtr>)> {
  let specific;
  let map = if let Some(entry) = visitor.get(kind) {
    if let Some(handler) = entry.read_lock::<FnPtr>() {
      return Ok((Some(handler.clone()), None));
    }
    specific = entry
      .as_map_ref()
      .map_err(|_| format!("visit: `{kind}` must be a function or an enter/leave map"))?;
    &*specific
  } else {
    visitor
  };
  let get = |key: &str| -> ScriptResult<_> {
    map
      .get(key)
      .map(|value| {
        value
          .clone()
          .try_cast::<FnPtr>()
          .ok_or_else(|| format!("visit: `{key}` must be a function").into())
      })
      .transpose()
  };
  Ok((get("enter")?, get("leave")?))
}

enum Action {
  Continue,
  Skip,
  Stop,
}

fn call(context: &NativeCallContext, handler: FnPtr, node: Dynamic, kind: &str) -> ScriptResult<Action> {
  let result = handler.call_within_context::<Dynamic>(context, (node,))?;
  if result.is_unit() {
    Ok(Action::Continue)
  } else if result.is::<Break>() {
    Ok(Action::Stop)
  } else if result.as_bool() == Ok(false) {
    Ok(Action::Skip)
  } else {
    Err(format!("visit: {kind}.enter returned {}; enter callbacks must return (), false, or BREAK. End the block with `()` to continue.", result.type_name()).into())
  }
}

pub(super) fn visit(context: NativeCallContext, doc: &mut ExecutableDocument, visitor: Map) -> ScriptResult<()> {
  let mut stack = vec![Event::Document(doc)];
  let mut remaining = super::MAX_EVENTS;
  while let Some(event) = stack.pop() {
    // Validation rules out cycles, but repeated spreads can expand exponentially without running Rhai.
    if remaining == 0 {
      return Err("visit: traversal limit exceeded".into());
    }
    remaining -= 1;

    macro_rules! enter {
      ($kind:literal, $node:expr) => {
        let (enter, leave) = handlers(&visitor, $kind)?;
        if let Some(f) = enter {
          match call(&context, f, Dynamic::from($node.clone()), $kind)? {
            Action::Stop => break,
            Action::Skip => continue,
            Action::Continue => (),
          }
        }
        if let Some(f) = leave {
          stack.push(Event::Leave(f, Dynamic::from($node.clone())));
        }
      };
    }

    // Push children in reverse so the next event is the first child in source order.
    match event {
      Event::Document(d) => {
        enter!("document", d);
        stack.extend(d.operations.named.values().rev().map(Event::Operation));
        stack.extend(d.operations.anonymous.iter().map(Event::Operation));
      }
      Event::Operation(o) => {
        enter!("operation", o);
        stack.push(Event::SelectionSet(&o.selection_set));
        stack.extend(o.directives.iter().rev().map(Event::Directive));
        stack.extend(o.variables.iter().rev().map(Event::Variable));
      }
      Event::Variable(v) => {
        enter!("variable_definition", v);
        stack.extend(v.directives.iter().rev().map(Event::Directive));
        stack.extend(v.default_value.iter().map(Event::Value));
        stack.push(Event::Type(&v.ty));
      }
      Event::Type(t) => {
        enter!("type", t);
        if let Type::List(inner) | Type::NonNullList(inner) = t {
          stack.push(Event::Type(inner));
        }
      }
      Event::SelectionSet(s) => {
        enter!("selection_set", s);
        stack.extend(s.selections.iter().rev().map(|sel| Event::Selection(sel, &s.ty)));
      }
      Event::Selection(s, parent) => {
        enter!("selection", s);
        stack.push(match s {
          Selection::Field(f) => Event::Field(f, parent),
          Selection::FragmentSpread(s) => Event::Spread(s),
          Selection::InlineFragment(f) => Event::Inline(f, parent),
        });
      }
      Event::Field(f, parent) => {
        enter!(
          "field",
          Selected {
            node: f.clone(),
            parent: parent.clone()
          }
        );
        stack.push(Event::SelectionSet(&f.selection_set));
        stack.extend(f.directives.iter().rev().map(Event::Directive));
        stack.extend(f.arguments.iter().rev().map(Event::Argument));
      }
      Event::Spread(s) => {
        enter!("fragment_spread", s);
        stack.push(Event::Fragment(&doc.fragments[&s.fragment_name]));
        stack.extend(s.directives.iter().rev().map(Event::Directive));
      }
      Event::Fragment(f) => {
        enter!("fragment", f);
        stack.push(Event::SelectionSet(&f.selection_set));
        stack.extend(f.directives.iter().rev().map(Event::Directive));
      }
      Event::Inline(f, parent) => {
        enter!(
          "inline_fragment",
          Selected {
            node: f.clone(),
            parent: parent.clone()
          }
        );
        stack.push(Event::SelectionSet(&f.selection_set));
        stack.extend(f.directives.iter().rev().map(Event::Directive));
      }
      Event::Directive(d) => {
        enter!("directive", d);
        stack.extend(d.arguments.iter().rev().map(Event::Argument));
      }
      Event::Argument(a) => {
        enter!("argument", a);
        stack.push(Event::Value(&a.value));
      }
      Event::Value(v) => {
        enter!("value", v);
        match v.as_ref() {
          Value::Object(fields) => stack.extend(fields.iter().rev().map(|(_, v)| Event::Value(v))),
          Value::List(items) => stack.extend(items.iter().rev().map(Event::Value)),
          _ => (),
        }
      }
      Event::Leave(f, node) => {
        // Leave callbacks often end with stack.pop(); only BREAK controls traversal here.
        if f.call_within_context::<Dynamic>(&context, (node,))?.is::<Break>() {
          break;
        }
      }
    }
  }
  Ok(())
}
