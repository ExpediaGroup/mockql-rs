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

pub(super) fn manifest() -> Result<Skill, CliError> {
  // Normalize only for parsing. The digest and resource must preserve the original line endings.
  let text = MARKDOWN.replace("\r\n", "\n");
  let (header, _) = text
    .strip_prefix("---\n")
    .and_then(|s| s.split_once("\n---\n"))
    .ok_or_else(|| CliError::Message(format!("Missing frontmatter in {URI}")))?;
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
