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

//! Engine setup, per-script resource limits, captured logs and JSON results.

mod logs;
#[cfg(test)]
mod tests;

use super::{Execution, MAX_ARRAY, MAX_MAP, MAX_OPERATIONS, MAX_STRING, ScriptContext};
use crate::codemode::registrar;
use apollo_compiler::Schema;
use apollo_compiler::validation::Valid;
use rhai::Dynamic;
use rhai::Engine;
use rhai::EvalAltResult;
use rhai::packages::{Package, StandardPackage};
use serde_json::Value;
use std::rc::Rc;
use std::time::{Duration, Instant};

/// Output of a single script, including any messages printed before an error.
pub struct ScriptOutput {
  /// The final expression as JSON or a script error.
  pub result: Result<Value, String>,
  /// Lines captured from `print`.
  pub logs: Vec<String>,
}

/// A reusable scripting environment for one validated schema.
pub struct ScriptRuntime {
  engine: Engine,
  context: Rc<ScriptContext>,
}

impl ScriptRuntime {
  /// Register the schema and helpers without enabling upstream requests.
  pub fn new(schema: Valid<Schema>) -> Self {
    Self::with_execution(schema, Execution::Offline)
  }

  /// Configure which validated operations may run through the host transport.
  pub fn with_execution(schema: Valid<Schema>, execution: Execution) -> Self {
    let mut engine = Engine::new_raw();
    engine
      .register_global_module(StandardPackage::new().as_shared_module())
      .disable_symbol("import")
      .disable_symbol("eval")
      .disable_symbol("curry")
      .set_max_operations(MAX_OPERATIONS)
      .set_max_expr_depths(64, 32)
      .set_max_variables(256)
      .set_max_array_size(MAX_ARRAY)
      .set_max_map_size(MAX_MAP)
      .set_max_string_size(MAX_STRING);
    let context = Rc::new(ScriptContext::new(execution));
    let clock = Rc::clone(&context);
    engine.on_progress(move |_| (Instant::now() >= clock.deadline.get()).then_some(Dynamic::UNIT));
    registrar::register(&mut engine, schema, Rc::clone(&context));
    Self { engine, context }
  }

  /// Evaluate a script with a fresh scope, log buffer and execution budget.
  pub fn execute(&mut self, code: &str) -> ScriptOutput {
    let logs = logs::capture(&mut self.engine);
    self.context.deadline.set(Instant::now() + Duration::from_secs(5));
    let result = self
      .engine
      .eval::<Dynamic>(code)
      .and_then(|mut value| {
        // Native results are opaque to Rhai's size checks until expanded into maps.
        // Once over budget, stop expanding: the size check below rejects the whole output.
        let mut entries = 0;
        value.deep_scan(|item| {
          if entries <= MAX_MAP && let Some(map) = registrar::types::compact_search_result(item) {
            entries += map.len();
            *item = Dynamic::from_map(map);
          }
        });
        if entries > 0 {
          self.engine.ensure_data_size_within_limits(&value)?;
        }
        Ok(value)
      })
      .map_err(|err| match err.unwrap_inner() {
        EvalAltResult::ErrorFunctionNotFound(signature, _) if signature.starts_with("get_fields (") => {
          format!("{err}\nPass a type, not its name: get_fields(get_type(\"User\")).map(|f| f.signature)")
        }
        EvalAltResult::ErrorFunctionNotFound(signature, _) if signature.starts_with("get_input_types (") => {
          format!("{err}\nPass a field, directive, argument or input field definition: get_input_types(resolve_schema_coordinate(\"Query.search\")).map(|t| t.name)")
        }
        EvalAltResult::ErrorStackOverflow(..) => format!(
          "{err}\nRhai call depth limit: {} (closures count). Use a loop with an array as a stack instead of recursion.",
          self.engine.max_call_levels()
        ),
        EvalAltResult::ErrorTooManyOperations(..) => format!(
          "{err}\nRhai operation limit: {}. Narrow the scan or split it across calls.", self.engine.max_operations()
        ),
        EvalAltResult::ErrorTerminated(..) => format!("{err}\nFive-second deadline exceeded. Narrow the scan or split it across calls."),
        EvalAltResult::ErrorDataTooLarge(..) => format!(
          "{err}\nLimits: {MAX_ARRAY} array items, {MAX_MAP} map entries, {MAX_STRING} string bytes. Filter or aggregate before collecting; page with .extract(offset, count)."
        ),
        _ => err.to_string(),
      })
      .and_then(|value| {
        rhai::serde::from_dynamic(&value).map_err(|_| {
          "Return JSON-compatible values, not GraphQL nodes. Use fields.map(|f| f.signature), t.name, or parse(source); true for validation.".into()
        })
      });
    ScriptOutput {
      result,
      logs: logs.take(),
    }
  }
}
