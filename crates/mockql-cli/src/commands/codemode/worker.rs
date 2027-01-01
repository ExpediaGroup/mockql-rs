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

//! Single blocking Rhai worker that loads and caches one GraphQL schema.

use super::args::CodeModeCommonArgs;
use apollo_compiler::ast::OperationType;
use apollo_compiler::{Schema, validation::Valid};
use mockql_core::codemode::{self, ScriptOutput, ScriptRuntime};
use serde_json::Value;
use tokio::runtime::Handle;
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;

pub(super) enum Request {
  Reference,
  Search(Vec<String>),
  Execute(String),
}

pub(super) type Sender = mpsc::Sender<(Request, oneshot::Sender<ScriptOutput>)>;

pub(super) struct WorkerHandle {
  stop: oneshot::Sender<()>,
  task: JoinHandle<()>,
}

impl WorkerHandle {
  pub(super) async fn shutdown(self) {
    let _ = self.stop.send(());
    let _ = self.task.await;
  }
}

pub(super) fn spawn(args: CodeModeCommonArgs, mode: &'static str) -> (Sender, WorkerHandle) {
  let (scripts, mut requests) = mpsc::channel::<(Request, oneshot::Sender<ScriptOutput>)>(1);
  let (stop_tx, mut stop) = oneshot::channel::<()>();
  // One blocking worker owns the non-Send Rhai engine. It loads the schema on the first tool call and
  // keeps it until the process exits. A failed load is not cached, so the next call retries.
  let task = tokio::task::spawn_blocking(move || {
    let handle = Handle::current();
    let mut loaded = None;
    loop {
      let Some((request, mut reply)) = handle.block_on(async {
        tokio::select! {
          req = requests.recv() => req,
          _ = &mut stop => None,
        }
      }) else {
        break;
      };
      if reply.is_closed() {
        continue;
      }
      if loaded.is_none() {
        let result = handle.block_on(async {
          tokio::select! {
            result = args.load() => Some(Some(result)),
            () = reply.closed() => Some(None),
            _ = &mut stop => None,
          }
        });
        match result {
          None => break,
          Some(None) => continue,
          Some(Some(Ok((schema, execution)))) => {
            loaded = Some((summary(&schema, mode), ScriptRuntime::with_execution(schema, execution)))
          }
          Some(Some(Err(err))) => {
            let _ = reply.send(ScriptOutput {
              result: Err(format!("Schema load failed: {err}")),
              logs: Vec::new(),
            });
            continue;
          }
        }
      }
      let Some((summary, runtime)) = loaded.as_mut() else {
        continue;
      };
      let output = match request {
        Request::Execute(code) => runtime.execute(&code),
        Request::Search(query) => runtime.slice_schema(query),
        Request::Reference => ScriptOutput {
          result: Ok(Value::String(format!("{summary}\n{}", codemode::reference()))),
          logs: Vec::new(),
        },
      };
      let _ = reply.send(output);
    }
  });
  (scripts, WorkerHandle { stop: stop_tx, task })
}

fn summary(schema: &Valid<Schema>, mode: &str) -> String {
  let count = |kind| {
    schema
      .root_operation(kind)
      .and_then(|name| schema.get_object(name))
      .map_or(0, |t| t.fields.len())
  };
  format!(
    "Loaded schema: {} query, {} mutation, {} subscription fields; {} types including introspection. Execution: {mode}.",
    count(OperationType::Query),
    count(OperationType::Mutation),
    count(OperationType::Subscription),
    schema.types.len()
  )
}
