// Copyright 2026 Expedia, Inc.
// SPDX-License-Identifier: Apache-2.0

// Run from the AI WG benchmark/evaluation directory. See docs/codemode-benchmark.md.
import assert from "node:assert/strict";
import { execFileSync, spawn } from "node:child_process";
import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { parseArgs } from "node:util";
import { resolve } from "node:path";
import { createInterface } from "node:readline";
import { pathToFileURL } from "node:url";

const { values, positionals } = parseArgs({
  allowPositionals: true,
  options: {
    embeddings: { type: "boolean" },
    "all-strategies": { type: "boolean" },
    "max-bytes": { type: "string" },
    short: { type: "boolean" },
    words: { type: "string" },
  },
});
assert.equal(positionals.length, 1, "Expected a mockql binary path");
const [binary] = positionals;
if (values.words != null) {
  assert(!values.short && ["1", "2"].includes(values.words), "Use --words 1 or --words 2 on WG tasks only");
}
const limit = values["max-bytes"];
if (limit != null) assert(/^[1-9]\d*$/.test(limit) && Number.isSafeInteger(Number(limit)), "Expected a positive byte limit");
const revision = "552a5d7bccf6c866a5c08e23b95a5c7ab259f388";
assert.equal(execFileSync("git", ["rev-parse", "HEAD"], { encoding: "utf8" }).trim(), revision, "WG revision");
assert.equal(execFileSync("git", ["--no-optional-locks", "status", "--porcelain", "--untracked-files=all",
  "--", "src", "scripts/op-coords.ts", "package.json", "pnpm-lock.yaml"]).length, 0, "Use a clean WG evaluator checkout");
const { parse, Kind } = createRequire(resolve("package.json"))("graphql");
const load = file => import(pathToFileURL(resolve("src", file)));
const wg = await load("core/shared/loader.ts");
const { computeRowMetrics, sliceMembers } = await load("benchmarks/strategies/metrics.ts");
const schemas = await wg.loadSchemas();
const keyword = q => q.id.endsWith("-kw");
const keywordFile = new URL("codemode-keywords.jsonl", import.meta.url);
let queries = values.short
  ? readFileSync(keywordFile, "utf8").trim().split(/\r?\n/).map(line => JSON.parse(line))
  : await wg.loadQueries();
assert.equal(new Set(queries.map(q => q.id)).size, queries.length);
const panels = [];
if (values.words) {
  // Drop context deterministically, keeping each task's original rubric. Match Python's seeded shuffle.
  const cases = queries.filter(keyword);
  assert.equal(cases.length, 408);
  const sample = JSON.parse(execFileSync("python3", ["-c", `
import hashlib, json, random, sys
samples = {}
for key, text in json.load(sys.stdin):
    words = text.split()
    random.Random(hashlib.sha256(key.encode()).digest()).shuffle(words)
    samples[key] = " ".join(words[:int(sys.argv[1])])
print(json.dumps(samples))
`, values.words], { input: JSON.stringify(cases.map(q => [q.id, q.query])), encoding: "utf8" }));
  queries = cases.map(q => ({ ...q, query: sample[q.id], queries: undefined }));
  assert(queries.every(q => q.query.split(" ").length === Number(values.words)));
  panels.push(["shuffled", values.words + "-word", queries]);
} else if (values.short) {
  const primary = queries.filter(q => q.distinct != null);
  const parts = [
    ["authored", primary], ["distinct", primary.filter(q => q.distinct)],
    ...["single", "literal", "paraphrase"].map(id => [id, queries.filter(q => q.group === id)]),
    ["two", primary.filter(q => q.query.trim().split(/\s+/).length === 2)],
  ];
  assert.deepEqual(parts.slice(0, 5).map(([, qs]) => qs.length), [300, 266, 100, 80, 80]);
  assert.equal(queries.length, 460);
  for (const [name, rows] of parts) panels.push([name, "keywords", rows]);
} else {
  const full = new Map(queries.filter(q => !keyword(q)).map(q => [q.id, q.schemaId]));
  for (const q of queries.filter(keyword)) assert.equal(full.get(q.id.slice(0, -3)), q.schemaId);
  const historical = queries.filter(q =>
    q.schemaId === "shopify" || createHash("sha256").update(q.id.replace(/-kw$/, "")).digest()[0] >= 96);
  const remaining = historical.filter(q => q.schemaId !== "github");
  assert.deepEqual([queries.length, full.size, historical.length, remaining.length], [816, 408, 592, 448]);
  for (const [split, group] of [["all", queries], ["historical", historical], ["remaining", remaining]]) {
    panels.push([split, "both", group], [split, "keywords", group.filter(keyword)],
      [split, "full", group.filter(q => !keyword(q))]);
  }
}

function report(name, rows) {
  assert.equal(rows.size, queries.length);
  for (const [split, kind, cases] of panels) {
    // Each twin has its own required coordinates.
    const metrics = cases.map(q => rows.get(q.id));
    const mean = key => metrics.reduce((sum, m) => sum + m[key], 0) / cases.length;
    const complete = metrics.filter(m => m.perfectRecall).length;
    const violations = metrics.filter(m => m.excludeViolations > 0);
    console.log(name, split, kind, complete + "/" + cases.length, "mean recall", mean("mustRecall").toFixed(4),
      "mean slice tokens", mean("sliceTokens").toFixed(1),
      ...(values.short ? [] : ["rows with excluded members", violations.length,
        "complete without excluded members", complete - violations.filter(m => m.perfectRecall).length]));
  }
}

// One request at a time, one offline MCP process per schema. Both old and new runtimes expose slice_schema.
const results = new Map();
const ranks = new Map();
const targets = new Map();
for (const schema of schemas) {
  const path = resolve("src/schemas", schema.id, "schema.graphql");
  const server = spawn(resolve(binary), ["codemode", "--schema", path], { stdio: ["pipe", "pipe", "inherit"] });
  const lines = createInterface({ input: server.stdout })[Symbol.asyncIterator]();
  let id = 0;
  const send = message => server.stdin.write(JSON.stringify({ jsonrpc: "2.0", ...message }) + "\n");
  async function call(method, params) {
    send({ id: ++id, method, params });
    const line = await lines.next();
    assert(!line.done, "MockQL closed the connection");
    const reply = JSON.parse(line.value);
    assert.equal(reply.id, id);
    assert(!reply.error, JSON.stringify(reply.error));
    return reply.result;
  }
  try {
    await call("initialize", {
      protocolVersion: "2025-06-18", capabilities: {}, clientInfo: { name: "codemode-retrieval", version: "1" },
    });
    send({ method: "notifications/initialized" });
    async function execute(code, id) {
      const response = await call("tools/call", { name: "execute", arguments: { code, text_only: true } });
      assert(!response.isError, id + " " + response.content[0].text);
      return JSON.parse(response.content[0].text).result;
    }
    const outputFields = new Set();
    for (const def of parse(schema.sdl).definitions) {
      if ([Kind.OBJECT_TYPE_DEFINITION, Kind.INTERFACE_TYPE_DEFINITION, Kind.OBJECT_TYPE_EXTENSION, Kind.INTERFACE_TYPE_EXTENSION].includes(def.kind)) {
        for (const field of def.fields) outputFields.add(def.name.value + "." + field.name.value);
      }
    }
    for (const query of queries.filter(q => q.schemaId === schema.id)) {
      const intent = query.queries?.length ? query.queries : query.query;
      const code = "slice_schema(" + JSON.stringify(intent) + (limit ? ", #{max_bytes:" + limit + "}" : "") + ")";
      const slicedSdl = await execute(code, query.id);
      assert.equal(typeof slicedSdl, "string");
      assert(!slicedSdl || sliceMembers(slicedSdl).size, "Invalid SDL for " + query.id);
      results.set(query.id, computeRowMetrics({ query, slicedSdl, selectedCoords: [] }));
      const required = [...new Set(query.mustInclude)].filter(c => outputFields.has(c));
      const fields = values.short ? required : query.targetFields ?? [];
      const navigation = required.filter(c => !fields.includes(c));
      const types = query.targetTypes ?? [];
      targets.set(query.id, { fields, types, navigation, mixed: [...fields, ...types], combined: [...new Set([...fields, ...navigation])] });
      // Raw ranking uses the canonical string even for multi-intent strategy rows.
      const q = JSON.stringify(query.query);
      ranks.set(query.id, Buffer.byteLength(query.query) > 500 ? { fields: [], types: [], mixed: [] } : await execute(
        `let q = ${q}; #{
          fields: search_schema(q, #{kinds: ["field"], limit: 50}).map(|x| x.coordinate),
          types: search_schema(q, #{kinds: ["object","interface"], limit: 50}).map(|x| x.coordinate),
          mixed: search_schema(q, #{limit: 50}).map(|x| x.coordinate)
        }`, query.id));
    }
  } finally {
    server.stdin.end();
    server.kill();
  }
}
report("mockql", results);

const methods = [["mockql", ranks]];
if (values.embeddings || values["all-strategies"]) {
  assert(process.env.COMPACT_SLICE == null && process.env.SLICE_FLOOR == null,
    "Unset COMPACT_SLICE and SLICE_FLOOR to use WG defaults");
  const { runBenchmark } = await load("benchmarks/strategies/runner.ts");
  const byId = (items, id) => {
    const item = items.find(x => x.id === id);
    assert(item, "Missing " + id);
    return item;
  };
  const model = byId(await wg.loadModels(), "qwen3-emb-graphql");
  assert.equal(model.modelName, "xthor/Qwen3-Embedding-0.6B-GraphQL");
  assert.equal(model.endpoint, "http://127.0.0.1:8765/embed");
  const template = byId(await wg.loadTemplates(), "coord-return-desc");
  const typeTemplate = byId(await wg.loadTypeTemplates(), "name-desc");
  const all = await wg.loadStrategies();
  const strategies = values["all-strategies"] ? all : ["slicer", "te-rfl-gl80"].map(id => byId(all, id));
  const categories = await wg.loadCategories();
  for (const strategy of strategies) {
    const { rows } = await runBenchmark({
      schemas, queries, categories, setup: { model, template, typeTemplate },
      strategies: [strategy], noCache: true, timestampIso: new Date().toISOString(), concurrency: 1,
    });
    assert.equal(rows.length, queries.length);
    assert(!rows.some(r => r.error), "WG retrieval failed for " + strategy.id);
    report(strategy.id, new Map(rows.map(r => [r.queryId, r.metrics])));
  }

  // The Models worker breaks cosine ties by coordinate. Count only actual returned hits.
  const { buildSnapshot } = await load("core/shared/snapshot.ts");
  const { embedTexts } = await load("core/shared/embeddings.ts");
  const top = scores => [...scores].sort(([a, x], [b, y]) => y - x || a.localeCompare(b)).slice(0, 50).map(([c]) => c);
  const vectors = new Map();
  methods.push([model.id, vectors]);
  for (const schema of schemas) {
    const snap = await buildSnapshot({ schema, model, template, typeTemplate });
    const cases = queries.filter(q => q.schemaId === schema.id);
    const embeddings = await embedTexts(model, template, cases.map(q => q.query), "query");
    const typeNames = new Set(snap.types);
    for (const [i, q] of cases.entries()) {
      const fields = top(snap.cosineToQuery(embeddings[i]));
      const types = top(snap.cosineToQueryTypes(embeddings[i]));
      // Diagnostic only. WG ranks the two spaces separately. Alternate them under one total hit limit.
      const mixed = [];
      for (let j = 0; j < 50; j++) {
        if (fields[j]) mixed.push(fields[j]);
        if (types[j]) mixed.push(types[j]);
      }
      vectors.set(q.id, { fields, types, mixed: mixed.slice(0, 50) });
      for (const row of [ranks.get(q.id), vectors.get(q.id)]) {
        assert(row.fields.every(c => snap.fieldByCoord.has(c)) && row.types.every(c => typeNames.has(c)));
        for (const list of Object.values(row)) assert(list.length <= 50 && new Set(list).size === list.length);
      }
    }
  }
}

const cutoffs = [1, 5, 10, 20, 50];
for (const [split, label, cases] of panels) {
  if (label === "both") continue;
  for (const space of values.short ? ["fields", "mixed"] : ["fields", "types", "navigation", "combined", "mixed"]) {
    const eligible = cases.filter(q => targets.get(q.id)[space].length);
    if (!eligible.length) continue;
    for (const [method, rows] of methods) {
      const metric = (q, k) => {
        const wanted = targets.get(q.id)[space];
        const row = rows.get(q.id);
        const hits = (row[space] ?? row.fields).slice(0, k);
        return wanted.filter(c => hits.includes(c)).length / wanted.length;
      };
      const means = cutoffs.map(k => eligible.reduce((sum, q) => sum + metric(q, k), 0) / eligible.length);
      console.log(method, split, label, space, eligible.length, "recall@1/5/10/20/50", means.map(v => v.toFixed(4)).join("/"));
    }
  }
}
