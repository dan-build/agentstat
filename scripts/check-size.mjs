// Size and packaging guardrails, run after `npm run build`:
//   - the bundle (as a consumer ships it: minified + gzip) stays within budget;
//   - the client directive survived bundling (Next.js App Router needs it);
//   - tree-shaking works: importing only the detector doesn't pull in the
//     React component.
import { readFileSync } from 'node:fs';
import { gzipSync } from 'node:zlib';
import { fileURLToPath } from 'node:url';
import { build } from 'esbuild';

// Raise deliberately, with a reason in the commit. History (consumer-bundled
// min+gzip): 0.4.1 17.3 KB → store/renderer split 17.8 KB → typed-array ring
// buffer + M4 downsampling 18.0 KB (buffer recompute 4–6× faster, 3.4× less
// memory; see scripts/bench-buffer.mjs) → detectors v2 19.6 KB (false alarms
// on all three eval sets 49 → 2.9 per agent-hour; see scripts/eval-detectors.mjs)
// → event ingest 21.2 KB (`push` derives rate/TTFT/status from raw stream
// events, plus the `waiting` status: event-driven agents at ~2 false alarms
// per agent-hour on a fresh holdout, without hand-computed rates) → event
// streams 22.4 KB (`createAgentStream` + `source`: agents and history arrive
// without wiring; the base for the AI SDK / AG-UI adapters) → unknown
// progress 22.7 KB (`metric="auto"`: no flat 0% line for agents that never
// report progress).
// → telemetry hook + components 25.4 KB → 25.5 KB exporting the helpers the
// shadcn registry components share, for every export together; an app
// that renders the chart from a stream ships ~22.6 KB (CHART_ONLY_BUDGET).
// → +200 B (0.7.2): the spike detector reads the status log so thinking
// output isn't the agent's norm (start-up false alarms), and pinned marker
// labels carry the severity shape.
// → +0.6 KB all exports / +0.3 KB chart-only (0.8.0): attention (an agent
// that needs you, `onAttention`, "Needs you" in the badge and roster) and
// cost (`cost` events, `costUsd`, the roster's Cost column).
// → +100 B chart-only and detectors alone (0.9.2): the spike detector tells a
// pause from the gaps between output reported in blocks or around tools, so a
// looping Claude Code session is caught as a runaway.
// → +100 B all exports / +100 B chart-only (0.12.0): an agent going in circles
// (`looping` attention) shows "Going in circles" in the badge and roster until
// its turn ends, and the chart announces it. The detector itself isn't here:
// it ships in the adapters and `@dan-build/agentstat/loops`.
const BUDGETS = { 'dist/index.js': 27_200, 'dist/index.cjs': 27_500 };
// The standalone detectors (detectAnomalies) on their own.
const TREESHAKE_BUDGET = 2_600; // +100 B in 0.9.2, see BUDGETS

let failed = false;
const report = (ok, msg) => {
  failed ||= !ok;
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${msg}`);
};

// Measured the way consumers ship it: bundled and minified with React
// external, then gzipped. (Minifying the file on its own overstates the size:
// it can't shorten top-level names or merge imports.)
for (const [file, budget] of Object.entries(BUDGETS)) {
  const src = readFileSync(file, 'utf8');
  const out = await build({
    entryPoints: [file],
    bundle: true,
    minify: true,
    write: false,
    format: file.endsWith('.cjs') ? 'cjs' : 'esm',
    external: ['react', 'react-dom', 'react/jsx-runtime'],
    logLevel: 'silent',
  });
  const gz = gzipSync(out.outputFiles[0].contents).length;
  report(gz <= budget, `${file}: ${gz} B bundled min+gzip (budget ${budget} B)`);
  report(/^['"]use client['"]/.test(src), `${file}: starts with 'use client'`);
}

// Adapters: small, and free of the client directive so they run on servers.
// langchain 1.5 → 2.2 KB: per-agent run counting, per-invocation roots and
// handover (concurrent runs, supervisors, parallel agents, failed and stopped
// runs end correctly — verified live against LangGraph). sse 2.5 KB: it
// carries the stream core (createAgentStream for server code).
// langchain 2.2 → 2.5 KB and otel 2.5 KB: both bundle the shared run tracker
// (src/core/runs.ts), incl. block output (`since`) and unreported tools.
// 0.12.0: the loop detector (src/loops.ts, ~4.3 KB: command parsing that never
// shows arguments, blanking of times/ids/durations, four patterns, bounded
// hashing of any value: dates, maps, binary data, huge output) ships in
// every adapter that sees tool inputs and results, on by default; an app
// using several adapters bundles it once. OTel spans carry no tool input, so
// it stays out of otel.
const ADAPTER_BUDGETS = {
  'dist/ai-sdk.js': 6_400,
  'dist/ag-ui.js': 2_000,
  'dist/langchain.js': 7_000,
  'dist/sse.js': 2_500,
  'dist/otel.js': 2_500,
  'dist/claude-agent-sdk.js': 6_000,
  'dist/openai-agents.js': 5_400,
  'dist/loops.js': 4_600,
};
for (const [file, ADAPTER_BUDGET] of Object.entries(ADAPTER_BUDGETS)) {
  const out = await build({ entryPoints: [file], bundle: true, minify: true, write: false, format: 'esm', logLevel: 'silent' });
  const gz = gzipSync(out.outputFiles[0].contents).length;
  report(gz <= ADAPTER_BUDGET, `${file}: ${gz} B bundled min+gzip (budget ${ADAPTER_BUDGET} B)`);
  report(!/use client/.test(readFileSync(file, 'utf8')), `${file}: no 'use client' (server-safe)`);
}

const entry = fileURLToPath(new URL('../dist/index.js', import.meta.url));

// What an app that renders the chart from a stream ships: the other exports
// (telemetry hook and components) must tree-shake away.
const CHART_ONLY_BUDGET = 23_800; // +200 B in 0.7.2, +400 B in 0.8.0, +100 B in 0.9.2, +100 B in 0.12.0, see BUDGETS
{
  const out = await build({
    stdin: { contents: `export { AgentStat, useAgentStream } from ${JSON.stringify(entry)};`, resolveDir: '.' },
    bundle: true,
    minify: true,
    write: false,
    format: 'esm',
    external: ['react', 'react-dom', 'react/jsx-runtime'],
    logLevel: 'silent',
  });
  const gz = gzipSync(out.outputFiles[0].contents).length;
  report(gz <= CHART_ONLY_BUDGET, `chart-only import (AgentStat + useAgentStream): ${gz} B (budget ${CHART_ONLY_BUDGET} B)`);
}
const out = await build({
  stdin: { contents: `export { detectAnomalies } from ${JSON.stringify(entry)};`, resolveDir: '.' },
  bundle: true,
  minify: true,
  write: false,
  format: 'esm',
  external: ['react', 'react-dom', 'react/jsx-runtime'],
  logLevel: 'silent',
});
const shaken = gzipSync(out.outputFiles[0].contents).length;
report(shaken <= TREESHAKE_BUDGET, `tree-shaken detectAnomalies import: ${shaken} B (budget ${TREESHAKE_BUDGET} B)`);

// Internal members are renamed at build time (mangleProps /^_/). A public
// name starting with "_" would be renamed in the code but not in the types.
const dts = ['dist/index.d.ts', 'dist/ai-sdk.d.ts', 'dist/ag-ui.d.ts', 'dist/langchain.d.ts', 'dist/sse.d.ts', 'dist/otel.d.ts', 'dist/claude-agent-sdk.d.ts', 'dist/openai-agents.d.ts', 'dist/loops.d.ts'].map((f) => readFileSync(f, 'utf8')).join('\n');
const underscored = dts.match(/\b_[A-Za-z]\w*/g) ?? [];
report(underscored.length === 0, `dist/*.d.ts expose no _-prefixed names${underscored.length ? `: ${[...new Set(underscored)].join(', ')}` : ''}`);

process.exit(failed ? 1 : 0);
