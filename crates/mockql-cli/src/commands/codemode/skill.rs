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

//! The embedded Code Mode skill and its Markdown resource share the same bytes.

use crate::CliError;
use rmcp::ErrorData;
use rmcp::model::{
  ReadResourceResponse, ReadResourceResult, Resource, ResourceContents, Skill, SkillFrontmatter, SkillResource,
  SkillResources,
};

const URI: &str = "skill://codemode/SKILL.md";
const MARKDOWN: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/skills/codemode/SKILL.md"));
const MIME_TYPE: &str = "text/markdown";

fn frontmatter_yaml(markdown: &str) -> Option<&str> {
  let (opening, rest) = markdown.split_once('\n')?;
  if opening.trim_end() != "---" {
    return None;
  }
  // Match rmcp's SkillCatalog: the newline before the closing fence can be part of a YAML value.
  let mut end = 0;
  for line in rest.split_inclusive('\n') {
    if line.trim_end() == "---" {
      return Some(&rest[..end]);
    }
    end += line.len();
  }
  None
}

pub(super) fn manifest() -> Result<Skill, CliError> {
  let header = frontmatter_yaml(MARKDOWN).ok_or_else(|| CliError::Message(format!("Missing frontmatter in {URI}")))?;
  let frontmatter: SkillFrontmatter =
    yaml_serde::from_str(header).map_err(|err| CliError::Message(format!("Invalid frontmatter in {URI}: {err}")))?;
  let file = SkillResource::from_bytes(URI, MARKDOWN.as_bytes());
  let skill = Skill::new(URI, frontmatter, SkillResources::Files(vec![file]));
  skill
    .validate()
    .map_err(|err| CliError::Message(format!("Invalid skill {URI}: {err}")))?;
  Ok(skill)
}

pub(super) fn resource(skill: &Skill) -> Resource {
  Resource::new(&skill.uri, skill.name())
    .with_description(&skill.frontmatter.description)
    .with_mime_type(MIME_TYPE)
    .with_size(MARKDOWN.len() as u64)
}

pub(super) fn read_resource(uri: String) -> Result<ReadResourceResponse, ErrorData> {
  if uri != URI {
    // rmcp translates this to INVALID_PARAMS for peers on 2026-07-28 and later.
    return Err(ErrorData::resource_not_found("Unknown resource URI", None));
  }
  let content = ResourceContents::text(MARKDOWN, uri).with_mime_type(MIME_TYPE);
  Ok(ReadResourceResult::new(vec![content]).into())
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn preserves_multiline_values_and_extra_metadata() {
    let markdown =
      "---\nname: codemode\nmetadata:\n  author: MockQL\ndescription: |\n  café\n  ---\n  fields\n---\n# Body";
    let header = frontmatter_yaml(markdown).unwrap();
    let metadata: SkillFrontmatter = yaml_serde::from_str(header).unwrap();
    assert_eq!(metadata.description, "café\n---\nfields\n");
    assert_eq!(metadata.extra["metadata"]["author"], "MockQL");
  }

  #[test]
  fn accepts_crlf_and_trailing_fence_whitespace_without_rewriting_the_header() {
    let header = "name: codemode\r\ndescription: >\r\n  find types\r\n  or fields\r\n";
    let markdown = format!("---  \r\n{header}--- \t");
    assert_eq!(frontmatter_yaml(&markdown), Some(header));
  }

  #[test]
  fn requires_both_frontmatter_fences() {
    assert_eq!(frontmatter_yaml("name: codemode\n---\n"), None);
    assert_eq!(frontmatter_yaml("---\nname: codemode\n# Body"), None);
  }
}
