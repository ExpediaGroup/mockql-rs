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

//! `execute` runs Rhai scripts. `reference` describes the registered bindings and their limits.

mod execute;
mod reference;

use super::Execution;
pub use execute::{ScriptOutput, ScriptRuntime};
pub use reference::reference;
use std::cell::Cell;
use std::time::Instant;

pub(super) struct ScriptContext {
  pub(super) execution: Execution,
  pub(super) deadline: Cell<Instant>,
}

impl ScriptContext {
  pub(super) fn new(execution: Execution) -> Self {
    Self {
      execution,
      deadline: Cell::new(Instant::now()),
    }
  }
}

const MAX_ARRAY: usize = 100_000;
const MAX_MAP: usize = 10_000;
pub(super) const MAX_STRING: usize = 1 << 20;
const MAX_OPERATIONS: u64 = 1_000_000;
