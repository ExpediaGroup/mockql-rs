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

//! Shared validation for strictly typed Rhai function options.

use rhai::Map;

pub(super) fn take_limit(options: &mut Map, caller: &str, default: usize, max: usize) -> super::ScriptResult<usize> {
  let Some(value) = options.remove("limit") else {
    return Ok(default);
  };
  value
    .as_int()
    .ok()
    .and_then(|n| usize::try_from(n).ok())
    .filter(|n| (1..=max).contains(n))
    .ok_or_else(|| format!("{caller}: limit must be an integer from 1 to {max}").into())
}

pub(super) fn finish(options: &Map, caller: &str) -> super::ScriptResult<()> {
  if let Some(key) = options.keys().next() {
    return Err(format!("{caller}: unknown option `{key}`").into());
  }
  Ok(())
}
