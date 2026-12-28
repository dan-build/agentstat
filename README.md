# AgentStat

[![npm version](https://img.shields.io/npm/v/@dan-build/agentstat?style=flat-square)](https://www.npmjs.com/package/@dan-build/agentstat)
[![bundle size](https://img.shields.io/bundlephobia/minzip/@dan-build/agentstat?style=flat-square&label=min%2Bgzip)](https://bundlephobia.com/package/@dan-build/agentstat)
[![types](https://img.shields.io/npm/types/@dan-build/agentstat?style=flat-square)](https://www.npmjs.com/package/@dan-build/agentstat)
[![license](https://img.shields.io/npm/l/@dan-build/agentstat?style=flat-square)](./LICENSE)

**See when your AI agents stall, run away or thrash — live.**

[Get the Mac app](#on-your-mac) · [React component](#in-your-own-agent-ui) · [Live demo](https://agentstat.sdaniel.cc/) · [Docs](https://agentstat.sdaniel.cc/docs/overview/) · [Changelog](./CHANGELOG.md)

AgentStat watches agents while they run and says, in plain words, when one has
stopped producing while it still claims to be working, when its output runs
away, or when its status keeps flipping.

## On your Mac

A menu bar app for every Claude Code, Codex, Cursor, Gemini CLI and Grok Build
session on your machine. It shows each one live and tells you when one is stuck: it says
it's working, but nothing is coming out, or it's going in circles, failing the
same way again and again. It also tells you when one is waiting on you, and
for Claude Code and Codex, what the day has cost so far.

<img src="https://raw.githubusercontent.com/dan-build/agentstat/main/docs/app.png" alt="AgentStat on a Mac with demo sessions from Claude Code, Codex, Cursor and Gemini CLI in one window. The menu bar says “1 needs you” and a notification says “web · needs you: needs your permission for shell”." width="100%">

```bash
curl -fsSL https://github.com/dan-build/agentstat/releases/download/app-v0.7.0/install.sh | sh -s -- --app
agentstat connect claude   # or codex, cursor, gemini, grok
```

macOS 12 or later, Apple Silicon and Intel. Everything stays on your Mac: the
service listens on 127.0.0.1 and sends nothing anywhere. The app isn't
notarized by Apple, on purpose, so [here's how to check it
yourself](#verify-dont-trust). [Everything the app does ↓](#the-macos-app)

## In your own agent UI

A React component for the agents in your own product: token rate, status and
health on one canvas, about 22 KB min+gzip, no dependencies besides React.
[Quick start ↓](#quick-start)

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/dan-build/agentstat/main/docs/demo-dark.png">
  <img src="https://raw.githubusercontent.com/dan-build/agentstat/main/docs/demo-light.png" alt="AgentStat charting three agents' token rates live. The Coder agent's output drops to zero while it still reports Active; seconds later an amber marker appears: “Coder · stalled 19s while active”. The Planner keeps alternating bursts and thinking, and the Researcher streams steadily." width="100%">
</picture>

## How it differs

Tracing platforms such as Langfuse and LangSmith record runs so you can
inspect, evaluate and compare them. AgentStat is the live layer next to them:
it runs where the agent's output is — in your app's UI, or on your own
machine — and answers one question while the run is still going: *is this
agent healthy right now?*

| | Tracing platforms | AgentStat |
|---|---|---|
| **Built for** | Inspecting, evaluating and comparing runs | Watching runs as they happen |
| **Where** | A hosted or self-hosted service | Inside your UI, or on your Mac |
| **Answers** | What happened, what it cost, how good it was | Working, waiting, stalled or running away? |
| **Data** | Typically prompts, responses and traces | Token counts, tool calls and status. Streamed text is only counted, never stored or sent |

They complement each other: many setups will want both.

## Quick start

```bash
npm install @dan-build/agentstat
```

```tsx
'use client';
import { AgentStat, demoAgents } from '@dan-build/agentstat';

export default function Demo() {
  return <AgentStat agents={demoAgents} simulateData height={400} />;
}
```

`simulateData` drives the chart with demo data, so you can check the install
before wiring anything. Pass `simulateData={{ seed: 1 }}` for a reproducible run
(screenshots, visual tests).

## Your own agents

The `agents` prop is the roster — which agents exist and in what order. Live
values arrive through the ref:

```tsx
'use client';
import { useMemo, useRef } from 'react';
import { AgentStat, createAgent, type AgentStatRef } from '@dan-build/agentstat';

export default function Monitor() {
  const ref = useRef<AgentStatRef>(null);
  const agents = useMemo(() => [createAgent('planner', 'Planner'), createAgent('coder', 'Coder')], []);

  // Forward what your stream emits (stream callbacks, WebSocket, SSE, MCP, …):
  // ref.current?.push('planner', { type: 'tokens', count: 12 });

  return <AgentStat ref={ref} agents={agents} metric="tokens" anomalyDetection height={420} />;
}
```

### Event streams

`createAgentStream()` (or `useAgentStream()` in a component) gives you a
source to push events into from anywhere, even before a chart mounts. Agents
appear on the chart as their first events arrive, so no roster is needed:

```tsx
const stream = createAgentStream(); // e.g. module-level, or useAgentStream()

stream.push('coder', { type: 'tokens', count: 7 });
stream.describe('coder', { name: 'Coder' }); // optional: name, color, config
stream.attention('coder', { reason: 'needs-you', message: 'needs your permission for bash' }); // optional
stream.remove('coder');                      // optional

<AgentStat source={stream} metric="tokens" anomalyDetection />
```

The stream keeps the last 5 minutes of events, and a chart that mounts later
replays them at their original times (`time`, if you pass one, uses the
`performance.now()` clock). Agents in the `agents` prop come first (and their
names and colors win); stream agents follow in arrival order, including an
agent you removed from the prop if its events keep coming. The event types are
those of `push` below.

Create the stream once — `useAgentStream()`, or at module scope — and pass the
same object on every render: a different `source` (or none) starts the
chart's stream data over — the agents it added, and everything recorded for
`agents`-prop agents it fed, including what you sent them through the ref — and
replays the new one's history.

### From a server

When the agents run on a server (a route handler, a worker), stream their
events to the browser over Server-Sent Events with
`@dan-build/agentstat/sse`:

```ts
// server — e.g. app/api/agents/route.ts (any Fetch-API runtime)
import { createAgentStream, createSseHandler } from '@dan-build/agentstat/sse';

export const stream = createAgentStream(); // feed it with the adapters below
export const GET = createSseHandler(stream);
```

```tsx
// browser
import { connectSse } from '@dan-build/agentstat/sse';

const source = useMemo(() => connectSse('/api/agents'), []);
<AgentStat source={source} metric="tokens" anomalyDetection />
```

Import server code from `@dan-build/agentstat/sse` (or the adapter entries):
the main entry is client-only. A chart that connects gets the stream's last
5 minutes, then live events. Charts using the same `connectSse` source share
one connection. After a drop or an error response (a proxy during a deploy)
it reconnects with backoff and resumes where it stopped — as far back as the
stream keeps. Event times don't depend on the two machines' clocks agreeing.

The endpoint exposes your agents' telemetry, so protect it like any route:
`createSseHandler(request => …)` can pick a stream per request (return
`undefined` for a 404) — return the same stream object for the same agents
each time. The stream lives in the server process: several replicas or
serverless instances each have their own. A client that stops reading is
disconnected (it reconnects and resumes) rather than buffered; so is one
that falls behind a burst of more than `maxQueued` (1 000) messages, which
costs a couple of seconds' pause, not data.

### Stream events

`push` takes raw events, and AgentStat derives the token rate, time to first
token, inter-token latency and status from them, so you don't compute rates:

```ts
ref.current?.push('coder', { type: 'start' });                     // → thinking
ref.current?.push('coder', { type: 'tokens', count: 7 });          // → active (or { total: 1240 })
ref.current?.push('coder', { type: 'tool-start', name: 'bash' });  // → waiting
ref.current?.push('coder', { type: 'tool-end', name: 'bash' });    // → thinking
ref.current?.push('coder', { type: 'finish' });                    // → complete
ref.current?.push('coder', { type: 'cost', usd: 0.0125 });         // adds to its cost, nothing else
ref.current?.getStats('coder'); // { totalTokens, ttftMs, interTokenMs, tool, statusMs, costUsd }
```

Every event takes an optional `time` (`performance.now()` clock; a time before
something already recorded for the agent is moved up to it). Tool calls can
nest or run in parallel; the agent is `waiting` while any is open. TTFT also
feeds the health score's latency trend. Send `finish` when a run ends: an
agent left `active` with no output is a stall.

`total` is a running count for the agent: the first one only sets the starting
point, and a smaller one than before starts a new count. `cost` adds US dollars
to the agent's total (`costUsd`) and changes nothing else: not its status, and
not when it was last heard from.

**Attention.** `stream.attention(id, { reason, message })` says an agent needs
the person: `needs-you` (a permission prompt or a question), `done` (a long
turn finished), `failed`, `stalled`, `runaway`, `budget` or `looping`
(the AgentStat service's [loop alerts](#going-in-circles)). An agent that
needs you is marked as such until it does anything after asking. Pass
`onAttention` to `<AgentStat>` or `useAgentTelemetry` to notify: it fires for
fresh notices only, not for history a source replays when you connect. A status you set with
`updateAgent` (`stuck`, `hallucinating`) holds until you change it there.

### Samples

If you already have rates, `updateAgent` takes a partial sample, so report
only what changed:

```ts
ref.current?.updateAgent('planner', { tokensRate: 18.4 });
ref.current?.updateAgent('planner', { status: 'thinking' });
ref.current?.updateAgent('planner', { latencyMs: 820, progress: 40 });
ref.current?.updateAgent('planner', { status: 'waiting' }); // tool call, subagents, a person
```

Use `push` or `updateAgent`'s `tokensRate` for an agent, not both.

The positional form `updateAgent(id, tokensRate, progress, status)` still works.

Input is validated: `NaN`, `Infinity`, unknown statuses and unknown ids are
ignored with a one-time console warning instead of breaking the chart.

Changing `name`, `color`, `config` or `visible` on an existing agent in the
`agents` prop is applied. Passing a new array with the same agents on every
render is fine.

### Vercel AI SDK

`@dan-build/agentstat/ai-sdk` (AI SDK v5–v7; no dependency on `ai`, and it
also runs on the server):

```tsx
import { createChatTracker, tapAiSdkStream } from '@dan-build/agentstat/ai-sdk';

// useChat: call the tracker whenever messages or status change.
const track = useMemo(() => createChatTracker(stream, 'chat'), [stream]);
const { messages, status } = useChat();
useEffect(() => track(messages, status), [track, messages, status]);

// streamText: feed its full stream (or use createAiSdkTap per part).
const result = streamText({ model, prompt, tools });
await tapAiSdkStream(stream, 'writer', result.fullStream);
```

Text and reasoning count as output (with the stream taps, tool-call arguments
too); a tool call is `waiting` until its result. After a request ends, the
chat tracker keeps waiting only on a call awaiting approval or on tools you
list in `{ clientTools: ['askUser'] }` (tools your frontend runs), so a person
taking over 5 minutes shows as a stall (`waitingStallMs`); other open calls
end with the request (e.g. the user pressed Stop). The chat tracker
doesn't report messages that were there on its first call or that change
while no request runs (restored history, `setMessages`). Token counts are
estimated from characters (~4 per token); pass `{ countTokens }` for exact
ones. Full example:
[`examples/vercel-ai-sdk.tsx`](./examples/vercel-ai-sdk.tsx).

### LangChain and LangGraph

`@dan-build/agentstat/langchain` (LangChain.js / LangGraph.js; no dependency on
`@langchain/*`) works from callbacks or from `streamEvents`:

```ts
import { bySubgraph, createLangChainCallbacks, tapLangChainStream } from '@dan-build/agentstat/langchain';

// Callbacks: pass to an invocation (once); child runs inherit them.
await agent.invoke(input, { callbacks: [createLangChainCallbacks(stream, { agentId: 'researcher' })] });

// LangGraph multi-agent: one chart agent per sub-agent (supervisor, swarm).
await tapLangChainStream(stream, graph.streamEvents(input, { version: 'v2' }), { agentId: bySubgraph('supervisor') });
```

An agent is busy while it has a model or tool run open — streamed tokens (or
the reported output tokens of a call that didn't stream), and tool calls as
`waiting` — and complete once nothing is running; the end of the invocation
closes whatever it left open, failing the agents if it errored (a stopped
run, via an AbortSignal, isn't an error). Between its runs an agent counts as busy
(`thinking` after a tool), so a graph node that works for over 30 s without
a model or tool call reads as a thinking stall until the run ends.
`streamEvents` has no error events, so feed it through `tapLangChainStream`
(or call `tap.end(true)` from `createLangChainTap` when the stream throws).

`agentId` can be a function of the run (`{ name, metadata, tags }`).
`bySubgraph(fallback)` routes a run to its `createAgent` agent's name, else to
the LangGraph subgraph it runs in (each agent of a supervisor or swarm), else
to `fallback`. An agent called from inside a tool routes by name only if it
has one; nested teams collapse to the outer team.

### OpenTelemetry

`@dan-build/agentstat/otel` is a span processor for anything instrumented
with the OpenTelemetry GenAI conventions (no dependency on
`@opentelemetry/*`; SDK 1.x and 2.x):

```ts
import { createOtelProcessor } from '@dan-build/agentstat/otel';

const provider = new NodeTracerProvider({
  spanProcessors: [createOtelProcessor(stream), new BatchSpanProcessor(exporter)],
});
```

| `gen_ai.operation.name` | AgentStat |
|---|---|
| `chat`, `text_completion`, `generate_content` | a model call: `start` at the span's start; at its end, its output (`gen_ai.usage.output_tokens`, else the text of `gen_ai.output.messages`) at its average rate since the first chunk; then complete — or, if `gen_ai.response.finish_reasons` asks for tools, `waiting` until the agent's next call (apps often run tools without a span) |
| `execute_tool` | a tool call (`gen_ai.tool.name`): `waiting` |
| `invoke_agent` | the agent (`gen_ai.agent.name`, else `.id`) that the spans under it belong to; its end completes it. With nothing under it (a remote agent), the span is the agent's run |
| anything else | structure only: the outermost span's end closes what it left open |

Spans don't stream, so a call shows as one point at its average rate; its
time to first token comes from `gen_ai.response.time_to_first_chunk` when the
instrumentation reports it. A span with status ERROR counts an error. A span
belongs to its own `gen_ai.agent.name`, else its agent span's, else `'agent'`
(or the `agentId` you pass; a function decides every span). Two concurrent
invocations of one agent name share its line.

Instrumentations that set `gen_ai.operation.name` work (the official OpenAI
instrumentation, OpenLLMetry, AI SDK v7's `@ai-sdk/otel`). AI SDK v6 and
earlier telemetry doesn't set it: use `@dan-build/agentstat/ai-sdk` there.

### AG-UI

`@dan-build/agentstat/ag-ui` maps AG-UI protocol events (no dependency on
`@ag-ui/*`):

```ts
import { createAgUiTap } from '@dan-build/agentstat/ag-ui';

const tap = createAgUiTap(stream, 'researcher');
agent.subscribe({
  onEvent: ({ event }) => tap(event),
  // A failed connection sends no event: end the run yourself.
  onRunFailed: () => tap({ type: 'RUN_ERROR' }),
});
```

Runs map to start/finish (`RUN_ERROR` counts an error), message, reasoning
and tool-argument deltas to output, and a tool call is `waiting` from
`TOOL_CALL_END` to `TOOL_CALL_RESULT` (or the end of the run, for tools your
frontend runs). A stopped run (`RUN_ERROR` with code `abort`) isn't counted
as an error. A run that finishes interrupted for input (`outcome:
{ type: 'interrupt' }`) needs you until the next run. Subagent events are
left to their own agents; give a child agent's own stream its own tap.
Pass events as the AG-UI client delivers them: it expands `*_CHUNK` events,
and raw chunk streams lose tool calls.

### Claude Agent SDK

`@dan-build/agentstat/claude-agent-sdk` reads the messages of Anthropic's
Claude Agent SDK `query()` (no dependency on it). Iterate through
`trackClaudeAgent` instead of the query; the messages pass through unchanged:

```ts
import { query } from '@anthropic-ai/claude-agent-sdk';
import { trackClaudeAgent } from '@dan-build/agentstat/claude-agent-sdk';

for await (const m of trackClaudeAgent(stream, query({ prompt, options }), { agentId: 'fixer' })) {
  // your own handling, as before
}
```

Each run starts at the `init` message and finishes at its `result` (an error
first if `is_error`), with the result's `total_cost_usd` as the agent's cost.
A tool is `waiting` from its `tool_use` block to its `tool_result`. Each
subagent the `Agent` tool starts is its own agent (`fixer/<tool_use_id>`,
named after its type), with its own tool calls. Output is counted from
partial messages when you pass `includePartialMessages: true`, which also
shows each model request as it starts; otherwise from each completed block.
`createClaudeAgentTap` gives you the per-message function instead.

### OpenAI Agents SDK

`@dan-build/agentstat/openai-agents` reads a streamed run of the OpenAI
Agents SDK for JavaScript (no dependency on `@openai/agents`):

```ts
import { run } from '@openai/agents';
import { trackOpenAiAgentsRun } from '@dan-build/agentstat/openai-agents';

const result = await run(agent, input, { stream: true });
for await (const e of trackOpenAiAgentsRun(stream, result, { agentId: 'support' })) {
  // your own handling, as before
}
```

Each model response is a request and its text deltas are output; tool calls
are `waiting` from `tool_called` to `tool_output`, and a tool awaiting
approval needs you. A handoff finishes the agent handing off; each agent
after the first is its own (`support/<name>`). The run's end finishes the
agent that was running, and a run that throws counts an error. The SDK
reports no cost.

More integrations — LangChain, WebSocket/SSE, MCP — are in the
[integration guide](https://agentstat.sdaniel.cc/docs/real-data-integration/).

---

### When an agent goes in circles

The adapters above (AI SDK, Claude Agent SDK, OpenAI Agents SDK, LangChain)
also watch each finished tool call, with its input and result, and send a
`looping` attention when an agent keeps repeating itself with nothing to show
for it: the same failure 3 times, the same call and result over and over, an
edit made and undone, or 6 searches in a row that found nothing (a tool whose
name has search, find or lookup in it, and nothing like insert, update or
replace, counts when it returns an empty list). The OpenAI Agents SDK doesn't
mark a failed tool call, so there a failure only counts when the call repeats
too. It's the same detector the Mac app runs for coding agents, and both
are tested on the same cases. `onAttention` gets it ("query failed the same
way 3 times"), and the badge and roster show **Going in circles** until that
turn ends. Pass `loops: false` to an adapter to turn it off. The detector
keeps only hashes of the calls, in memory, and ignores any older than 10
minutes; an adapter holds a call's input until its result arrives.

To stop the agent instead of only telling you, the AI SDK takes a stop
condition:

```ts
import { stopWhenLooping } from '@dan-build/agentstat/ai-sdk';

await generateText({
  model, tools, prompt,
  stopWhen: [stepCountIs(25), stopWhenLooping({ onLoop: (why) => console.warn(why) })],
});
```

The Claude Agent SDK takes hooks. By default the agent is told next to the
tool result that it's going in circles, so it can change course;
`action: 'stop'` ends the turn:

```ts
import { loopHooks } from '@dan-build/agentstat/claude-agent-sdk';

query({ prompt, options: { hooks: loopHooks({ onLoop: (why) => console.warn(why) }) } });
```

Anywhere else, feed the detector yourself. It has no dependencies and runs on
a server:

```ts
import { createLoopDetector } from '@dan-build/agentstat/loops';

const loops = createLoopDetector();           // one per agent
const why = loops.observe({ tool: 'runTests', input, result, error: true });
if (why) stream.attention('coder', { reason: 'looping', message: why });
loops.reset();                                // when a new turn starts
```

### Without the chart

`useAgentTelemetry(source)` runs the same event handling and anomaly
detection without a canvas, and returns each agent's live status, time in
status, open tool, rate, tokens, TTFT, health, anomalies, cost, whether it
needs you, and status history — for your own UI, or these components:

```tsx
import { useAgentTelemetry, AgentStatusBadge, AnomalyBanner, AgentRoster, AgentTimeline } from '@dan-build/agentstat';

const agents = useAgentTelemetry(stream);

<AnomalyBanner agents={agents} />                 {/* "Coder: stalled 12s while active" */}
<AgentRoster agents={agents} />                   {/* status, rate, tokens, health (and cost) per agent */}
<AgentStatusBadge agent={agents[0]} />            {/* "Waiting · bash · 12s", "Needs you · 40s", "Going in circles · 1m 05s" */}
<AgentTimeline agent={agents[0]} />               {/* status over the last 5 minutes */}
```

They use the chart's theme (`theme="light" | "dark" | "system"`), show status
in words and icons rather than color alone, and announce anomalies to screen
readers. An app that renders only the chart doesn't ship them.

#### shadcn/ui

The same components as shadcn/ui source — Tailwind, its `Badge`, `Alert`
and `Table`, lucide icons — to copy into your app and restyle:

```bash
npx shadcn@latest add https://raw.githubusercontent.com/dan-build/agentstat/main/public/r/agent-roster.json
# also: agent-status-badge, anomaly-banner, agent-timeline
```

They take the `agents` from `useAgentTelemetry` and keep its behavior (e.g.
announcing each anomaly once, via `useAnomalyAnnouncer`; timeline layout via
`timelineBars`). To add them by name, register the namespace in
`components.json`:

```json
{ "registries": { "@agentstat": "https://raw.githubusercontent.com/dan-build/agentstat/main/public/r/{name}.json" } }
```

then `npx shadcn@latest add @agentstat/agent-roster`.

---

## What you see

- **Lines over time** for progress (`metric="progress"`), token rate
  (`"tokens"`), or both on two axes (`"both"`). The default, `"auto"`, plots
  progress once every visible agent reports it and token rate otherwise.
  Progress an agent never reported is unknown, not 0%: under `"progress"` or
  `"both"` it has no progress line (its token line and markers still show),
  it reads "–" when inspected, and `getLiveMetrics` says `progressKnown:
  false`. Time is labelled relative to now.
- **A live tip** at the right edge for agents that are reporting. An agent that
  stops reporting keeps its line where its data ends; nothing is extrapolated.
- **A legend** to show or hide agents. It stays on one row; agents that don't
  fit move into a "+N" menu with a "Show all" shortcut. Hidden agents are
  still monitored.
- **A panel** with each agent's rate, health and status (text and icon, not
  color alone). By default it steps aside on small charts so the data stays
  readable (`panel="auto"`; or `"always"` / `"never"`).
- **Hover or keyboard inspection** of any sample, with its age, rate, progress
  and the status it had at that moment.

With no `windowSeconds`, the chart shows up to the last 10 s, anchored to the
newest sample. Set `windowSeconds` (e.g. `60`, `300`, `900`) for a longer
wall-clock window; long windows are downsampled to the canvas resolution.

## Anomaly detection

```tsx
<AgentStat
  agents={agents}
  anomalyDetection
  onAnomaly={(agentId, anomaly) => console.warn(agentId, anomaly.message)}
/>
```

| Kind | Meaning | How it's detected |
|------|---------|-------------------|
| **stall** | Claims to be working but isn't producing — a hung call, a dropped stream. | Output below 5% of the agent's normal rate for 10 s while `active` (30 s while `thinking`, since reasoning is quiet), or no data at all for that long. While `waiting`, only a wait over 5 minutes (`waitingStallMs`). |
| **spike** | A runaway: burning tokens far above normal. | Compared with the agent's own usual peak: a sustained jump (last second ≥ 1.5×), a lone burst (≥ 4×), or a climb that keeps rising over 30 s. Bursty output and resuming after a pause don't count. |
| **thrash** | Flapping between states. | 4 status changes within 4 s that involve a problem state (moving between `active`, `thinking`, `waiting` and `complete` is normal). |

Each anomaly carries the numbers that triggered it (`stalled 12s while active`,
`runaway output 100/s (4.4× the usual peak of ~23/s)`).

- **Markers:** warning = ▲ amber, critical = ◆ red. Each marker shows the agent's
  name.
- **Screen readers:** new and resolved anomalies are announced through live
  regions.
- **Callbacks:** `onAnomaly` fires once when an anomaly starts (and once more if
  it escalates to critical); `onAnomalyEnd` fires once when it ends.
- **Measured, not guessed:** `npm run eval:detectors` replays labelled
  scenarios through the real store, including an adversarial set and a holdout
  set written by independent reviewers.

**Limitations.** The detectors only see token rate and status, so keep the
status current (including `complete` when an agent is idle):

- **Report waiting.** A tool call, an orchestrator waiting on workers, or a
  user who stopped typing all look like "no output". With `push`, tool calls
  set `waiting` for you; otherwise report `waiting` (or `complete` while
  idle). Waiting reported as `active` alerts after 10 s, as `thinking` after
  30 s.
- **A wait that never ends** is only flagged after `waitingStallMs` (5 min):
  AgentStat can't tell that the workers an orchestrator waits on are gone.
- **Requests that differ a lot in speed** (one run at 80 t/s, the next at
  150) can briefly read as a runaway after a pause.
- **Report thinking.** Output while `thinking` (a reasoning trickle) isn't
  taken as the agent's normal rate, so the first real burst after it isn't
  a runaway. `push` sets `thinking` from `start` or the end of a tool
  call to the next token. A slow phase reported as `active` (above
  `spikeMinBaselineRate`, 1 t/s) becomes the norm, and the first burst after
  it can be flagged.
- **A runaway from the first seconds** has no normal rate to compare with,
  so it isn't flagged until the agent has a history.
- **Tool-call loops** that only alternate working states aren't flagged as
  thrash: that alternation is also how healthy agents work.
- **Rates computed per small chunk** (alternating 0 and high values) can hide
  runaways; use `push`, or send a rate averaged over about a second.
- **If you only send rates and never a status**, only a stream that goes
  completely silent counts as a stall. Sending a status even once turns full
  stall detection on.

```tsx
<AgentStat agents={agents} anomalyDetection anomalyConfig={{ stallDurationMs: 20_000, spikeRatio: 2 }} />
```

The detector also works without the chart:

```ts
import { detectAnomalies } from '@dan-build/agentstat';
const found = detectAnomalies(tokenSamples, statusChanges, 'active', performance.now());
```

## Health score

`onHealthChange` and `ref.getHealth(id)` return:

| Field | Meaning |
|-------|---------|
| `score` | 0–100 composite over the components below that have data, minus penalties for active anomalies. |
| `tokenEfficiency` | How close the recent average rate is to `config.expectedTokensPerSec` (100 = inside the band). |
| `stability` | Steadiness of the token rate relative to its own level. |
| `hallucinationRisk` | **Only from your signal**: `1 − confidenceScore` if you pass one, 100 while you report status `'hallucinating'`, otherwise `null`. Telemetry can't detect hallucinations. |
| `latencyTrend` | Direction of the `latencyMs` you report (`improving` / `stable` / `degrading`), `null` until there are four samples. |

---

## API

### Props

| Prop | Type | Default | |
|------|------|---------|---|
| `agents` | `Agent[]` | `[]` | The roster. |
| `height` | `number \| string` | `520` | Any CSS length. Width is always 100%. |
| `metric` | `'auto' \| 'progress' \| 'tokens' \| 'both'` | `'auto'` | Which series to plot; `'auto'` = progress once every visible agent reports it, else token rate. |
| `windowSeconds` | `number` | — | Wall-clock window. Unset: last 10 s of data. |
| `theme` | `'light' \| 'dark' \| 'system'` | inferred | Unset: dark if `styles.background` is dark. |
| `styles` | `{ background, borderColor, textColor, gridColor }` | — | Any CSS color, including `var(--token)`. |
| `tokenAxisMax` | `number` | auto | Pin the token axis. Auto rises instantly, eases down slowly. |
| `referenceLine` | `{ value, label?, color? }` | — | Against the left axis. |
| `smoothing` | `number` in `[0, 1)` | `0` | Display-only; damps spikes on screen, never in data. |
| `anomalyDetection` | `boolean` | `false` | |
| `anomalyConfig` | `Partial<AnomalyConfig>` | — | Merged over `DEFAULT_ANOMALY_CONFIG`. |
| `onAnomaly` | `(id, anomaly) => void` | — | Once per anomaly, plus escalation. |
| `onAnomalyEnd` | `(id, anomaly) => void` | — | Once when an anomaly ends. |
| `onHealthChange` | `(id, health) => void` | — | When the score or a signal changes. |
| `onPointClick` | `(id, point) => void` | — | Click or Enter on a sample. |
| `simulateData` | `boolean \| { seed?: number }` | `false` | Demo data. |
| `maxHistoryPoints` | `number` | `100000` | Memory cap per series; retention is time-based. |
| `panel` | `'auto' \| 'always' \| 'never'` | `'auto'` | The per-agent panel; `auto` hides it under 560 × 340 px. |
| `ariaLabel` | `string` | generated | Accessible name of the chart. |
| `className`, `style` | | — | Applied to the root. |

### Ref

```ts
interface AgentStatRef {
  updateAgent(id: string, sample: AgentSample): void;
  updateAgent(id: string, tokensRate: number, progress: number, status: AgentStatus): void;
  getHealth(id: string): HealthMetrics | undefined;
  getAnomalies(id: string): Anomaly[];
  getLiveMetrics(id: string): { tokensRate: number; progress: number; status: AgentStatus; progressKnown: boolean } | undefined;
  push(id: string, event: AgentEvent): void;
  getStats(id: string): AgentStreamStats | undefined;
}

type AgentEvent = { time?: number } & (
  | { type: 'start' }
  | { type: 'tokens'; count?: number; total?: number }
  | { type: 'tool-start'; name?: string }
  | { type: 'tool-end'; name?: string; error?: boolean }
  | { type: 'error' }
  | { type: 'finish' }
);

type AgentSample = {
  tokensRate?: number;
  progress?: number;        // 0–100
  status?: AgentStatus;     // 'active' | 'thinking' | 'waiting' | 'stuck' | 'complete' | 'hallucinating'
  latencyMs?: number;       // enables latencyTrend
  confidenceScore?: number; // 0–1, enables hallucinationRisk
  errorCount?: number;
};
```

### Agent

```ts
type Agent = {
  id: string;
  name: string;
  color?: string;          // any CSS color; omit to use the theme palette
  current: { tokensRate: number; progress: number; status: AgentStatus };
  config?: { expectedTokensPerSec?: [number, number] };
  visible?: boolean;       // initial visibility, default true
};
```

`createAgent(id, name, color?)` builds one with zeroed values.

---

## Theming

Light and dark themes ship built in. All text clears WCAG AA contrast, and the
default series palette is hue-distinct and at least 3:1 against both
backgrounds. Use `theme="system"` to follow the OS, or `styles` to match your
surface:

```tsx
<AgentStat agents={agents} theme="dark" styles={{ background: 'var(--surface-1)' }} />
```

Omit `color` on agents to use the palette, which switches with the theme.

## Accessibility

- **The chart:** a focusable image whose description summarizes every visible
  agent (status, rate, health).
- **Keyboard:** <kbd>←</kbd>/<kbd>→</kbd> step through samples, <kbd>↑</kbd>/<kbd>↓</kbd>
  switch agent, <kbd>Home</kbd>/<kbd>End</kbd> jump, <kbd>Enter</kbd> activates
  the sample, <kbd>Esc</kbd> clears, <kbd>Space</kbd> pauses.
- **Controls:** legend chips and Pause are toggle buttons (`aria-pressed`) with
  visible focus rings and 24 px targets.
- **Announcements:** anomalies go to a polite live region, and critical ones to
  an alert region.
- **Reduced motion:** with `prefers-reduced-motion`, the live dot stops pulsing,
  values snap instead of easing, and controls don't scale on press.
- **Not color alone:** status and severity are always paired with text, icons
  or marker shapes.
- **Any language:** the chart is laid out left to right in every locale, since
  time runs left to right. Agent names in any script, including Arabic and
  Hebrew, render correctly.

## Framework notes

- **Next.js App Router:** the build ships with `'use client'`, so you can import
  it from server components. It server-renders the legend and panel, then draws
  on the client.
- **React:** 18 and 19.
- **Modules:** ESM and CommonJS, typed for both.
- **Tree-shaking:** importing only `detectAnomalies` adds about 2 KB.

## Browser support

Evergreen browsers from 2022 on: Chrome/Edge 94+, Firefox 93+, Safari 15.4+.

## The macOS app

A native app and an `agentstat` command for watching the agents on your own
machine: Claude Code, Codex, Cursor, Gemini CLI and Grok Build sessions (and their
subagents, where the agent reports them), and anything that speaks
OpenTelemetry through `agentstat run`. Install it with the two commands
[at the top](#on-your-mac).

The installer checks every file against the release's checksums before
installing, puts `agentstat` in `~/.local/bin`, and with `--app` puts
AgentStat.app in `~/Applications`.

`agentstat connect claude` lists what it will change, and changes nothing
until you say yes:

1. Start the service at login (a launchd job, 127.0.0.1 only).
2. Install the AgentStat plugin for Claude Code: turns, tools and subagents as
   they happen.
3. Point Claude Code's telemetry at the service: tokens and cost per call.
   If its telemetry already goes somewhere else, that's left alone.

For Codex, `agentstat connect codex` does the same in Codex's own config
(`~/.codex`, or `$CODEX_HOME`):

1. Start the service at login, as above.
2. Send Codex's telemetry here, from `[otel]` in `config.toml`: tokens per model
   call and an estimated cost per turn. An exporter you already set is left
   alone.
3. Add hooks for turns, tools, subagents and permission prompts, after any
   hooks you already have. Codex runs new hooks only once you trust them: in
   Codex, type `/hooks` and press `t` (trust all).

For Cursor, `agentstat connect cursor` adds hooks to `~/.cursor/hooks.json`,
after any you already have. They only observe: AgentStat uses none of the
hooks Cursor runs before an action, where a reply decides whether it may run,
so it can never block or approve anything. Cursor reports a tool when it
finishes, and no tokens or cost to local hooks, so a Cursor session shows its
turns and tools, reads as waiting while it works, and counts as stalled only
after minutes of silence. Its CLI reports tools but no turns.

For Gemini CLI, `agentstat connect gemini` edits `~/.gemini/settings.json`:
telemetry sent here (tokens per model call, with prompt and response text
left out of it; telemetry you already send elsewhere is left alone), and
hooks for turns, tools and permission prompts, after any you already have.
Gemini CLI reports no cost, and no tool call ids: two calls of the same tool
running at once can't be told apart. A `settings.json` with comments isn't
edited; `connect gemini --dry-run` shows what to add by hand.

For Grok Build, `agentstat connect grok` writes one file of its own,
`~/.grok/hooks/agentstat.json`, with hooks for turns and tools; nothing of
yours is edited, and `disconnect grok` deletes that file. Each hook gives up
after 2 seconds, so a stopped service never holds Grok up. Grok Build reports
no tokens or cost to local hooks. Support is built from Grok Build's hook
documentation and tested against its documented inputs, not yet against a
real Grok Build session. Grok's docs don't say what its tool results,
notifications and subagent events look like, so permission prompts, subagents
and the going-in-circles checks may not work for it yet; if something looks
off, please open an issue.

In the app, Codex, Cursor, Gemini CLI and Grok Build sessions carry a small tag
next to their project.

`agentstat doctor` checks the whole chain. `agentstat disconnect claude` (or
`codex`, `cursor`, `gemini`, `grok`) and `agentstat service uninstall` undo it. `agentstat watch` is a live table in the
terminal; `agentstat --help` lists the rest.

The app tells you when an agent needs you, with a macOS notification and in
the menu bar:

- **Notifications** when a session waits for your permission or answer,
  finishes a turn that took a minute or more, ends with an error, has a
  critical stall or runaway, or is [going in circles](#going-in-circles). Click one to jump to the session: for
  Claude Code in iTerm or Terminal, its exact tab; in VS Code, Cursor or
  Windsurf, the window of its project (its git repository); anywhere else,
  the app it runs in. The first jump to a tab asks whether AgentStat may
  control that terminal (and may ask again after an update, since the app
  isn't signed with an Apple identity); without it, the terminal just comes
  forward. Inside tmux, or when the editor has a different folder open than
  the repository, the app comes forward instead. Turn
  notifications off in System Settings → Notifications → AgentStat; when
  they're off, the app and `agentstat doctor` say so.
- **The menu bar item** shows who needs you ("1 needs you"), else how many
  agents are working. Its menu lists them; choose one that needs you to jump
  to its session. An agent going in circles counts as needing you until its
  turn ends or you send it your next prompt.
- **Answer from the notification** (Claude Code, opt in): run
  `agentstat answer on`, and a permission prompt's notification shows what
  the agent wants to run, with **Allow** (and **Deny** in its menu). The
  prompt in the terminal stays up and works as always; whichever you answer
  first wins, and the other is let go. The notification comes when Claude
  Code's own does, about 6 seconds in, so a prompt you answer at the keyboard
  never pops one up. Keep the buttons on screen by setting AgentStat to
  Alerts in System Settings → Notifications. Anything on your Mac that can
  reach 127.0.0.1 could answer a waiting prompt (as it could type into your
  terminal); a web page can't. While on, the command a prompt would run is
  in the service's live stream (local only) so the app can show it.
  `agentstat answer off` turns it off. Needs the plugin 0.4.0 or later. Two
  prompts for the same tool at once: only the latest has the buttons.
- **Closing the window** hides AgentStat; it keeps watching from the menu bar.
  Quit from the menu bar item or with Cmd-Q.

### Going in circles

The service also watches each agent's finished tool calls, and tells you when
one keeps repeating itself with nothing to show for it:

- **The same failure**: a tool fails with the same error 3 times in a turn,
  whatever the agent tried in between ("npm test failed the same way 3
  times"). Varying the command doesn't hide it: `npm install`, `npm install
  --force` and `npm install --prefer-online` with the same 404 count as one.
- **The same calls, nothing new**: the same call with the same result for the
  3rd time, with only repeats in between.
- **Back and forth**: the same edit made and undone, 3 edits in all.
- **Searching in vain**: 6 searches in a row that found nothing.

Durations, timestamps and random ids in the output (`2.31s`,
`2026-12-06T10:17:37Z`, `req_3bb81e3c29b6`) are ignored, so two runs that
differ only in those count as the same. A command that waits on purpose
(`sleep`, `watch`, a polling loop) never counts as cycling. A new prompt from
you starts over. Only a short outline leaves the service, the program and its
subcommand or a file's name, never a command's arguments or a tool's output.
It works for Claude Code, Codex, Cursor, Gemini CLI and Grok Build.

How well it works, measured on scenario sets written by a separate session
that never saw the detector: on the newest set, written after all tuning and
scored once, it caught 12 of 20 loops with no false alarms in 20 healthy
sessions that look repetitive (a `git bisect`, polling a deploy, red-green
test cycles, a long refactor of one file). Replayed over 154 real Claude Code
sessions (12,064 tool calls), it spoke up twice: an agent retrying a site that
was down, and one retrying a command it wasn't allowed to run. What it misses:
output that changes in ways it doesn't ignore (process ids, generated pod
names), an agent that only reads and searches without running anything, and
a failure a command reports while exiting cleanly. Reproduce with
`cargo test --test loops_eval -- --nocapture` in `desktop/daemon`, and replay
your own history with `cargo run -q --example replay_loops` (it reads
`~/.claude/projects` locally and prints only counts and messages).

**Today** at the top of the app's sidebar, or `agentstat today` in a terminal,
shows the day by project: sessions, time working, output tokens, cost, tool
calls and anomalies. The service keeps a week of these days on your Mac, in
`~/Library/Application Support/AgentStat/history/`. It keeps names and numbers
only, never prompt or response text.

**Your week, as a card.** `agentstat week` adds up the last 7 days; with
`--card` it draws them as a square image on your Desktop, ready to post: hours
your agents worked, sessions, which agents, and the loops and stalls AgentStat
caught. It shows no project names and no cost unless you add `--projects` or
`--cost`. In the menu bar: **Share this week…**. Loops and "needed me" are
counted from this version on, so a week that began before it shows fewer.

`agentstat budget --cost 20` sets a daily budget (or `--tokens 2M`, or both).
The app notifies you at 80% and again at 100%, once each a day. `agentstat budget`
shows today against it; `agentstat budget off` removes it.

### Verify, don't trust

AgentStat isn't notarized by Apple, on purpose: there's no company or
personal identity behind it to vouch for it. So every claim here is one you
can check yourself.

**Built in the open.** GitHub Actions builds each release from a tagged
commit in this repository and signs a record of where every file came from.
Check a download against it, and against the release's checksums:

```bash
gh attestation verify AgentStat-0.5.2-macos-universal.dmg --repo dan-build/agentstat
grep macos-universal.dmg SHA256SUMS | shasum -a 256 -c
```

**Stays on your machine.** The service listens on 127.0.0.1 only, sends
nothing anywhere, and never stores prompt or response text. Check it while
it runs — every connection you'll see is between 127.0.0.1 addresses:

```bash
lsof -nP -iTCP -sTCP:LISTEN -a -c agentstat   # listens on 127.0.0.1 only
lsof -nP -iTCP -a -c agentstat                # and talks to nothing else
```

**Or build it yourself** (Rust, no Xcode needed):

```bash
git clone https://github.com/dan-build/agentstat && cd agentstat/desktop
cargo build --release -p agentstat -p agentstat-app
```

**Opening the app.** Installed with the script above, it opens like any
other app. If you download the `.dmg` in a browser instead, macOS asks once:
open System Settings → Privacy & Security and choose Open Anyway.

## Documentation

- [Overview](https://agentstat.sdaniel.cc/docs/overview/)
- [macOS app and command line](https://agentstat.sdaniel.cc/docs/macos-app/)
- [Integrations](https://agentstat.sdaniel.cc/docs/real-data-integration/)
- [API reference](https://agentstat.sdaniel.cc/docs/api-reference/)
- [Examples](https://agentstat.sdaniel.cc/docs/examples/)

## Contributing

See [CONTRIBUTING.md](./CONTRIBUTING.md). Security issues: [SECURITY.md](./SECURITY.md).

## License

MIT © [dan-build](https://github.com/dan-build)
