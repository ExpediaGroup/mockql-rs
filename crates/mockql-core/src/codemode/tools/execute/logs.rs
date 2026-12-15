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

use rhai::Engine;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const MAX_LOG_BYTES: usize = 64 * 1024;

pub(super) fn capture(engine: &mut Engine) -> Rc<RefCell<Vec<String>>> {
  let logs = Rc::new(RefCell::new(Vec::new()));
  let sink = Rc::clone(&logs);
  let bytes = Cell::new(0);
  engine.on_print(move |line| {
    if bytes.get() <= MAX_LOG_BYTES {
      bytes.set(bytes.get() + line.len() + 1);
      sink.borrow_mut().push(if bytes.get() > MAX_LOG_BYTES {
        "logs truncated: print output exceeded 64 KiB".into()
      } else {
        line.to_owned()
      });
    }
  });
  logs
}
