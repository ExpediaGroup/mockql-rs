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

use super::super::schema::field_signature;
use apollo_compiler::ast::{FieldDefinition, OperationType};
use apollo_compiler::{Name, Node};
use rhai::{Array, Dynamic, EvalAltResult, FnPtr, FuncRegistration, Module, NativeCallContext};

#[derive(Clone, Default)]
pub(in crate::codemode::registrar) struct RootFields(Vec<RootField>);

impl RootFields {
  pub(in crate::codemode::registrar) fn push(
    &mut self,
    operation: OperationType,
    parent: &Name,
    definition: Node<FieldDefinition>,
  ) {
    self.0.push(RootField {
      operation,
      parent: parent.clone(),
      definition,
    });
  }

  fn group(&self, kind: OperationType) -> Dynamic {
    self
      .0
      .iter()
      .filter(|f| f.operation == kind)
      .map(|f| f.definition.clone())
      .collect()
  }
}

#[derive(Clone)]
struct RootField {
  operation: OperationType,
  parent: Name,
  definition: Node<FieldDefinition>,
}

fn map(context: NativeCallContext, roots: &mut RootFields, mapper: FnPtr) -> Result<Array, Box<EvalAltResult>> {
  let mut projected = Dynamic::from_iter(roots.0.iter().cloned());
  context.call_native_method::<Array>("map", &mut projected, (mapper,))
}

pub(super) fn register(module: &mut Module) {
  module.set_custom_type::<RootFields>("RootFields");
  module.set_custom_type::<RootField>("RootField");
  FuncRegistration::new("map")
    .in_global_namespace()
    .with_params_info(["roots: RootFields", "mapper: Fn", "[Dynamic]"])
    .with_comments([
      "/// Map RootField values in query, mutation, subscription order: roots.map(|f| [f.operation, f.coordinate, f.signature]).",
    ])
    .set_into_module(module, map);
  FuncRegistration::new_index_getter()
    .with_params_info(["roots: RootFields", "kind: String", "[FieldDefinition]"])
    .set_into_module(
      module,
      |roots: &mut RootFields, kind: &str| -> Result<Dynamic, Box<EvalAltResult>> {
        match kind {
          "query" => Ok(roots.group(OperationType::Query)),
          "mutation" => Ok(roots.group(OperationType::Mutation)),
          "subscription" => Ok(roots.group(OperationType::Subscription)),
          _ => Err(format!("Unknown root `{kind}`; use query, mutation or subscription").into()),
        }
      },
    );
  FuncRegistration::new_getter("query")
    .with_params_info(["roots: RootFields", "[FieldDefinition]"])
    .set_into_module(module, |roots: &mut RootFields| roots.group(OperationType::Query));
  FuncRegistration::new_getter("mutation")
    .with_params_info(["roots: RootFields", "[FieldDefinition]"])
    .set_into_module(module, |roots: &mut RootFields| roots.group(OperationType::Mutation));
  FuncRegistration::new_getter("subscription")
    .with_params_info(["roots: RootFields", "[FieldDefinition]"])
    .set_into_module(module, |roots: &mut RootFields| {
      roots.group(OperationType::Subscription)
    });
  FuncRegistration::new_getter("operation")
    .with_params_info(["field: RootField", "query|mutation|subscription"])
    .set_into_module(module, |field: &mut RootField| field.operation.name());
  FuncRegistration::new_getter("coordinate")
    .with_params_info(["field: RootField", "String"])
    .set_into_module(module, |field: &mut RootField| {
      format!("{}.{}", field.parent, field.definition.name)
    });
  FuncRegistration::new_getter("definition")
    .with_params_info(["field: RootField", "FieldDefinition"])
    .set_into_module(module, |field: &mut RootField| field.definition.clone());
  FuncRegistration::new_getter("name")
    .with_params_info(["field: RootField", "String"])
    .set_into_module(module, |field: &mut RootField| field.definition.name.to_string());
  FuncRegistration::new_getter("signature")
    .with_params_info(["field: RootField", "String"])
    .set_into_module(module, |field: &mut RootField| field_signature(&field.definition));
  FuncRegistration::new_getter("type")
    .with_params_info(["field: RootField", "Type"])
    .set_into_module(module, |field: &mut RootField| field.definition.ty.clone());
}
