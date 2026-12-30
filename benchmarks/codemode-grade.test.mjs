// Copyright 2026 Expedia, Inc.
// SPDX-License-Identifier: Apache-2.0

// Run in benchmark/evaluation at the pinned WG revision.
import assert from 'node:assert/strict';
import { test } from 'node:test';
import { readFileSync } from 'node:fs';
import { evaluate, grade } from './codemode-grade.mjs';

const id = 'sg-region-forecast-kw';
const variables = { name: 'CENTRAL' };
const query = 'query($name: RegionName!) { area: regionByName(name: $name) { name forecast { forecast } } }';
const trial = { id, submission: { query, variables }, tokens: 100, ms: 10, calls: 3 };

test('grade the submitted read and active selections, ignoring supplied grades', async () => {
  const result = async submission => (await evaluate([{ id, submission, grade: { success: true } }])).all;
  assert.equal((await result(trial.submission)).success, 1);
  const skipped = await result({ query: query.replace('forecast {', 'forecast @skip(if: true) {'), variables });
  assert.equal(skipped.clean, 1);
  assert.equal(skipped.complete, 0);
  assert.equal(skipped.success, 0);
  for (const submission of [null, { query }, { query, variables: { name: null } },
    { query: 'mutation { reset }' }, { query: 'query A{__typename} query B{__typename}' }]) {
    assert.equal((await result(submission)).valid, 0);
  }
  const r = await grade('github', ['User.isFollowingViewer'], '{viewer {isFollowingViewer}}');
  assert(r.valid && r.complete && !r.clean && !r.success);
  assert.deepEqual(r.unmocked, ['User.isFollowingViewer']);
});

test('count failures and report partial usage, per-session calls, median and nearest-rank p95', async () => {
  const miss = { id: 'sg-uv-index-by-region-kw', submission: null, tokens: 55, ms: 50, calls: [] };
  const { all } = await evaluate([trial, miss]);
  assert.deepEqual([all.n, all.expected, all.success, all.tokens, all.callsPerTrial, all.medianMs, all.p95Ms],
    [2, 408, 1, 155, 1.5, 30, 50]);
  const { all: partial } = await evaluate([trial, { ...miss, incompleteUsage: true }]);
  assert.equal(partial.tokens, null);
  assert.equal(partial.knownTokens, 155);
  await assert.rejects(evaluate([trial, trial]), /repeated/);
  await assert.rejects(evaluate([trial, { ...miss, seed: 2 }]), /one arm/);
  await assert.rejects(evaluate([{ ...trial, infra: true }]), /infrastructure/);
});

test('grade the additional short prompts separately and exclude paired wording controls', async () => {
  const fixtures = readFileSync(new URL('codemode-keywords.jsonl', import.meta.url), 'utf8')
    .trim().split(/\r?\n/).map(s => JSON.parse(s));
  const first = group => fixtures.find(q => q.group === group).id;
  const row = { id: first('single'), submission: null };
  const { all, single } = await evaluate([row], true);
  assert.deepEqual([all.n, all.expected, all.success, single.n, single.expected], [1, 300, 0, 1, 100]);
  await assert.rejects(evaluate([{ ...row, id: first('literal') }], true), /Invalid/);
  await assert.rejects(evaluate([trial], true), /Invalid/);
});
