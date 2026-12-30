// Copyright 2026 Expedia, Inc.
// SPDX-License-Identifier: Apache-2.0

// In the pinned GraphQL AI WG benchmark/evaluation checkout:
// node --import tsx /path/to/codemode-grade.mjs [--short] < one-arm.jsonl
// One row per keyword task: {id, submission: {query, variables} | null, tokens?, ms?, calls?}.
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { existsSync, readFileSync, realpathSync } from 'node:fs';
import { parseArgs } from 'node:util';
import { createRequire } from 'node:module';
import { resolve } from 'node:path';
import { pathToFileURL } from 'node:url';

const revision = '552a5d7bccf6c866a5c08e23b95a5c7ab259f388';
assert.equal(execFileSync('git', ['rev-parse', 'HEAD'], { encoding: 'utf8' }).trim(), revision, 'WG revision');
const changes = execFileSync('git', ['--no-optional-locks', 'status', '--porcelain', '--untracked-files=all',
  '--', 'src', 'scripts/op-coords.ts', 'package.json', 'pnpm-lock.yaml']);
assert.equal(changes.length, 0, 'Use a clean WG evaluator checkout');
const load = file => import(pathToFileURL(resolve('src', file)));
const { loadSchemas, loadQueries } = await load('core/shared/loader.ts');
const { classifyMusts } = await load('benchmarks/agent/coords.ts');
const { makeMockServer } = await load('benchmarks/agent/mock/index.ts');
const { resolverMapFor } = await load('benchmarks/agent/mock/resolvers/registry.ts');
const require = createRequire(resolve('package.json'));
const {
  GraphQLError, GraphQLIncludeDirective, GraphQLSkipDirective, Kind,
  buildSchema, getArgumentValues, getDirectiveValues, getNamedType, getOperationAST, getVariableValues,
  isAbstractType, isEnumType, isInputObjectType, isListType, isNonNullType, isUnionType,
  parse, validate, valueFromASTUntyped,
} = require('graphql');

// Same terminal input checks and grading implementation as the conversational keyword experiment.
function object(value) {
  return value !== null && typeof value === 'object' && !Array.isArray(value);
}

export function submission(args) {
  if (!object(args) || typeof args.query !== 'string' ||
      Object.keys(args).some(k => !['query', 'variables'].includes(k)) ||
      (Object.hasOwn(args, 'variables') && !object(args.variables))) return null;
  return Object.hasOwn(args, 'variables') ? { query: args.query, variables: args.variables } : { query: args.query };
}

const fixtures = new Map();
let schemas;
async function fixture(id) {
  const defs = await (schemas ??= loadSchemas());
  if (!fixtures.has(id)) {
    const source = defs.find(s => s.id === id);
    if (!source) throw new Error(`Unknown WG schema: ${id}`);
    const schema = buildSchema(source.sdl, { assumeValid: true });
    fixtures.set(id, { schema, mock: makeMockServer(schema, resolverMapFor(id)) });
  }
  return fixtures.get(id);
}

// Count supplied non-null values, including false, zero and singleton list coercions.
// Reading the original JSON/literal shape avoids crediting schema-injected defaults.
function input(out, type, value) {
  if (value == null) return;
  if (isNonNullType(type)) return input(out, type.ofType, value);
  if (isListType(type)) {
    for (const item of Array.isArray(value) ? value : [value]) input(out, type.ofType, item);
  } else if (isInputObjectType(type)) {
    out.add(type.name);
    for (const [name, child] of Object.entries(value)) {
      if (child == null) continue;
      out.add(`${type.name}.${name}`);
      input(out, type.getFields()[name].type, child);
    }
  } else if (isEnumType(type)) {
    out.add(`${type.name}.${value}`);
  }
}

// Explore paths possible in the full schema, independent of which rows the fixture happens
// to contain. Carry concrete types through nested fragment conditions to reject dead paths.
function coordinates(schema, ast, operation, variables, coerced) {
  const out = new Set();
  const seen = new Map();
  const fragments = new Map(ast.definitions.filter(d => d.kind === Kind.FRAGMENT_DEFINITION)
    .map(d => [d.name.value, d]));
  const supplied = Object.assign(Object.create(null), variables);
  for (const def of operation.variableDefinitions) {
    const name = def.variable.name.value;
    if (def.defaultValue && !Object.hasOwn(supplied, name)) supplied[name] = valueFromASTUntyped(def.defaultValue);
  }

  function visit(set, scope, concrete) {
    if (!seen.has(set)) seen.set(set, new Set());
    if (seen.get(set).has(concrete)) return;
    seen.get(set).add(concrete);
    for (const node of set.selections) {
      if (getDirectiveValues(GraphQLSkipDirective, node, coerced)?.if === true ||
          getDirectiveValues(GraphQLIncludeDirective, node, coerced)?.if === false) continue;
      if (node.kind !== Kind.FIELD) {
        const fragment = node.kind === Kind.FRAGMENT_SPREAD ? fragments.get(node.name.value) : node;
        const condition = fragment.typeCondition ? schema.getType(fragment.typeCondition.name.value) : scope;
        if (condition !== concrete && !(isAbstractType(condition) && schema.isSubType(condition, concrete))) continue;
        if (isUnionType(condition)) out.add(condition.name);
        visit(fragment.selectionSet, condition, concrete);
        continue;
      }
      const name = node.name.value; // Never score a response alias as a schema name.
      if (name.startsWith('__')) continue;
      const field = scope.getFields()[name];
      // A nullable variable with a non-null default can still be supplied as null.
      // Check its actual use before crediting arguments, including on an empty page.
      if (node.arguments.length) getArgumentValues(field, node, coerced);
      const owners = new Set([scope, concrete, ...scope.getInterfaces()]);
      for (const owner of owners) {
        const member = owner.getFields()[name];
        if (!member) continue;
        const coord = `${owner.name}.${name}`;
        out.add(coord);
        for (const arg of node.arguments) {
          const def = member.args.find(a => a.name === arg.name.value);
          if (!def) continue;
          const value = valueFromASTUntyped(arg.value, supplied);
          if (value == null) continue;
          out.add(`${coord}(${def.name}:)`);
          input(out, def.type, value);
        }
      }
      if (!node.selectionSet) continue;
      const declared = getNamedType(field.type);
      const actual = getNamedType(concrete.getFields()[name].type);
      if (isUnionType(declared)) out.add(declared.name);
      for (const type of isAbstractType(actual) ? schema.getPossibleTypes(actual) : [actual]) {
        visit(node.selectionSet, declared, type);
      }
    }
  }
  visit(operation.selectionSet, schema.getQueryType(), schema.getQueryType());
  return out;
}

function hasValue(value) {
  return value != null && (typeof value !== 'object' || Object.values(value).some(hasValue));
}

/** Grade one read. Complete measures active selections. Success also requires a clean WG execution. */
export async function grade(schemaId, mustInclude, document, variables = {}) {
  const { schema, mock } = await fixture(schemaId);
  if (!Array.isArray(mustInclude)) throw new TypeError('Expected a list of required coordinates');
  const must = [...new Set(mustInclude)];
  if (!must.length || !must.every(x => typeof x === 'string' && x)) throw new Error('Missing required coordinates');
  const { unsatisfiable: bareUnions } = classifyMusts(schema, must);
  const failed = (errorKind, error) => ({
    valid: false, clean: false, complete: false, success: false, recall: 0, missing: must,
    hasData: false, hasValue: false, bareUnions, unmocked: [], errorKind, error,
  });
  if (typeof document !== 'string') return failed('parse', 'Expected a GraphQL source string');
  let ast;
  try { ast = parse(document); }
  catch (e) { return failed('parse', e.message); }
  const operation = getOperationAST(ast);
  if (operation?.operation !== 'query') return failed('read', 'Submit exactly one query operation');
  const errors = validate(schema, ast);
  if (errors.length) return failed('validate', errors[0].message);
  if (!variables || typeof variables !== 'object' || Array.isArray(variables)) {
    return failed('variables', 'Expected a variables object');
  }
  const vars = getVariableValues(schema, operation.variableDefinitions, variables);
  if (vars.errors) return failed('variables', vars.errors[0].message);
  let selected;
  try { selected = coordinates(schema, ast, operation, variables, vars.coerced); }
  catch (e) {
    if (!(e instanceof GraphQLError)) throw e;
    return failed('variables', e.message);
  }
  const missing = must.filter(m => !selected.has(m));
  const complete = !missing.length;
  const result = await mock.execute(document, variables);
  const hasData = !!result.data && Object.keys(result.data).length > 0;
  const clean = hasData && !result.errors?.length;
  const unmocked = [...new Set((result.errors ?? []).map(e => /^Unmocked field ([\w.]+)/.exec(e.message)?.[1]).filter(Boolean))];
  return {
    valid: true, clean, complete, success: clean && complete, recall: (must.length - missing.length) / must.length,
    missing, hasData, hasValue: hasValue(result.data), bareUnions, unmocked,
    ...(!clean && {
      errorKind: unmocked.length ? 'unmocked' : result.errors?.length ? 'execution' : 'empty',
      error: result.errors?.[0]?.message ?? 'No root data fields',
    }),
  };
}

function summarize(rows, expected) {
  const n = rows.length;
  if (!n) return { n, expected };
  const sum = f => rows.reduce((total, r) => total + Number(f(r)), 0);
  const flags = ['valid', 'complete', 'clean', 'success', 'hasData', 'hasValue'];
  const incompleteUsage = sum(r => r.tokens == null || r.incompleteUsage === true);
  const knownTokens = sum(r => r.tokens ?? 0);
  const calls = rows.every(r => r.calls != null) ? sum(r => r.calls) : null;
  const times = rows.every(r => r.ms != null) && rows.map(r => r.ms).sort((a, b) => a - b);
  return {
    n, expected, ...Object.fromEntries(flags.map(k => [k, sum(r => r.grade[k])])),
    meanRecall: sum(r => r.grade.recall) / n,
    unmocked: sum(r => r.grade.unmocked.length > 0),
    successWithValue: sum(r => r.grade.success && r.grade.hasValue),
    tokens: incompleteUsage ? null : knownTokens, knownTokens, incompleteUsage,
    calls, callsPerTrial: calls == null ? null : calls / n,
    medianMs: times ? (times[(n - 1) >> 1] + times[n >> 1]) / 2 : null,
    p95Ms: times ? times[Math.ceil(n * 0.95) - 1] : null,
  };
}

function lines(file) {
  return readFileSync(file, 'utf8').split(/\r?\n/).filter(s => s.trim()).map(s => JSON.parse(s));
}

let official;
export async function evaluate(records, short = false) {
  const queries = short
    ? lines(new URL('codemode-keywords.jsonl', import.meta.url)).filter(q => typeof q.distinct === 'boolean')
    : (await (official ??= loadQueries())).filter(q => q.id.endsWith('-kw'));
  const tasks = new Map(queries.map(q => [q.id, q]));
  assert.equal(tasks.size, short ? 300 : 408);
  const seen = new Set(), rows = [];
  let panel;
  for (const r of records) {
    const { id, tokens, ms, incompleteUsage } = r;
    assert(tasks.has(id) && !seen.has(id), 'Invalid or repeated keyword ID');
    seen.add(id);
    const key = { arm: r.arm, provider: r.provider, model: r.model, seed: r.seed };
    panel ??= key;
    assert.deepEqual(key, panel, 'Supply one arm, provider, model and seed per input');
    assert(!r.infra, 'Keep infrastructure attempts separate');
    assert(Object.hasOwn(r, 'submission') || r.answered === false, 'Use submission: null for a missed task');
    assert((!r.timedOut && r.answered !== false) || r.submission == null, 'Conflicting submission status');
    const calls = Array.isArray(r.calls) ? r.calls.length : r.calls;
    for (const v of [tokens, calls]) assert(v == null || (Number.isSafeInteger(v) && v >= 0), 'Invalid count');
    assert(incompleteUsage == null || typeof incompleteUsage === 'boolean', 'Invalid incompleteUsage');
    assert(tokens !== 0 || incompleteUsage, 'Use null for missing usage');
    assert(calls !== 0 || r.submission == null, 'Include the terminal answer in tool calls');
    assert(ms == null || (Number.isFinite(ms) && ms > 0), 'Invalid session latency');

    // Look up only the requested keyword variant. Never use its full-question twin or a supplied grade.
    const task = tasks.get(id);
    const { query, variables } = submission(r.submission) ?? {};
    const result = await grade(task.schemaId, task.mustInclude, query, variables);
    rows.push({ grade: result, task, calls, ms, tokens, incompleteUsage });
  }
  assert(rows.length, 'Expected one JSON object per line');
  const summary = { revision, ...panel, all: summarize(rows, tasks.size) };
  if (short) {
    return { ...summary, distinct: summarize(rows.filter(r => r.task.distinct), 266),
      single: summarize(rows.filter(r => r.task.group === 'single'), 100) };
  }
  const historical = rows.filter(({ task }) =>
    task.schemaId === 'shopify' || createHash('sha256').update(task.id.slice(0, -3)).digest()[0] >= 96);
  return { ...summary, historical: summarize(historical, 296),
    remaining: summarize(historical.filter(r => r.task.schemaId !== 'github'), 224) };
}

const entry = process.argv[1];
if (entry && existsSync(entry) && realpathSync(entry) === import.meta.filename) {
  const { values, positionals } = parseArgs({ allowPositionals: true, options: { short: { type: 'boolean' } } });
  assert(positionals.length <= 1, 'Expected an optional JSONL file, otherwise reads stdin');
  console.log(JSON.stringify(await evaluate(lines(positionals[0] ?? 0), values.short), null, 2));
}
