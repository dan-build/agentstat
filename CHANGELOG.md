# Changelog

All notable changes to AgentStat are documented here. Format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), versioning follows [SemVer](https://semver.org/).

## [0.12.0] — 2026-12-27

### Added

- **Going in circles, in your own agents.** The AI SDK, Claude Agent SDK,
  OpenAI Agents SDK and LangChain adapters watch each finished tool call
  (its input and result) and send a `looping` attention when an agent repeats
  itself with nothing to show for it: the same failure 3 times, the same call
  and result over and over, an edit made and undone, 6 searches in a row that
  found nothing. It's the detector the AgentStat service runs for coding
  agents, ported to TypeScript; both run the same cases
  (`fixtures/loops/cases.json`). Your own lookup tools count as searches by
  name (search, find, lookup; not ones that write) when they return an empty
  list. On by default; `loops: false` turns it off. The detector keeps only
  hashes of the calls, and ignores any older than 10 minutes.
- **`stopWhenLooping()`** (`@dan-build/agentstat/ai-sdk`): a `stopWhen`
  condition that ends a `generateText` / `streamText` tool loop when the
  agent goes in circles.
- **`loopHooks()`** (`@dan-build/agentstat/claude-agent-sdk`): hooks that
  tell the agent it's going in circles, next to the tool result, or end the
  turn (`action: 'stop'`).
- **`@dan-build/agentstat/loops`**: `createLoopDetector()` on its own, with no
  dependencies, for any agent loop.
- **"Going in circles"** in `AgentStatusBadge` and `AgentRoster` (and the
  shadcn badge) until the turn ends; `AgentTelemetry` gains `looping`. The
  chart announces it to screen readers like "needs you".

### Changed

- The shadcn registry components require `@dan-build/agentstat@^0.12.0`:
  the badge (and the roster, which uses it) reads `looping`.

### Desktop 0.8.0

- **Jump to the session.** Clicking a notification, or an agent that needs
  you in the menu bar, brings forward that session's own tab in iTerm or
  Terminal, or its project's window in VS Code, Cursor or Windsurf; else the
  app it runs in, as before. The Claude Code plugin (0.3.0) now sends the
  session's terminal and tab when a session starts and with each prompt; the
  service keeps them and the app asks for them on a click (`GET /v1/place`,
  not readable from a web page). Other agents still bring their app forward.
- **Answer from the notification** (Claude Code, opt in with
  `agentstat answer on`). A permission prompt's notification shows what the
  agent wants to run, with Allow and Deny. The terminal's prompt stays up;
  the first answer wins. The plugin (0.4.0) adds a PermissionRequest hook that
  waits on the service (`POST /v1/hooks/claude/permission`), which replies
  at once when this is off; the app answers with `POST /v1/permission`.
  Attention messages for such prompts carry `request` and `detail`.
- **Your week, as a card.** `agentstat week` adds up the last 7 days, and
  `agentstat week --card` (or **Share this week…** in the menu bar) draws them
  as a 1080×1080 PNG to share: hours worked, sessions, which agents, loops and
  stalls caught, how often they needed you, tokens. No project names or cost
  unless asked (`--projects`, `--cost`). Drawn as SVG and rendered by Quick
  Look, so nothing extra is installed. Day records gain `loops` and `asks`.

## [0.11.0] — 2026-12-12

### Added

- **Grok Build.** The AgentStat service in desktop 0.7.0 watches Grok Build
  sessions: `agentstat connect grok` writes `~/.grok/hooks/agentstat.json`
  (a file of its own; `disconnect grok` deletes it), and its sessions arrive
  with ids starting `grok:`: turns, tools and stalls; Grok Build reports no
  tokens or cost. Built from Grok Build's hook documentation and tested
  against its documented inputs, not yet against a real session. Its docs
  don't describe tool results, notifications or subagent events, so
  permission prompts, subagents and loop alerts are handled for the likely
  shapes but unverified.

## [0.10.0] — 2026-12-06

### Added

- **`looping` attention.** `AttentionReason` gains `looping`: an agent
  repeating itself with nothing to show for it. The AgentStat service in
  desktop 0.6.0 sends it for Claude Code, Codex, Cursor and Gemini CLI when a
  tool fails the same way 3 times in a turn, the same call gets the same
  result with only repeats in between, an edit is made and undone, or 6
  searches in a row find nothing. Its message is plain text, for a
  notification: "npm test failed the same way 3 times". The macOS app
  notifies "<name> · going in circles" and lists the agent under "needs you"
  in the menu bar until that turn ends. On a scenario set written blind and
  scored once it caught 12 of 20 loops with no false alarms in 20 healthy
  sessions; see the README for how it works and what it misses.

## [0.9.2] — 2026-12-05

### Fixed

- **A looping Claude Code session is caught as a runaway.** 0.9.1 covered an
  agent that pauses for tools and thinking, but Claude Code's telemetry reports
  each model call's output as one block, leaving gaps between blocks while the
  agent is active, and those gaps still counted as pauses. A gap within the
  agent's usual time between outputs no longer does; a silence longer than
  usual still does. In a demo loop with 4× the output, a critical alert now
  comes about 8 seconds in. Desktop 0.5.2 has the same fix.

## [0.9.1] — 2026-12-04

### Fixed

- **A runaway in a tool-heavy agent is caught.** An agent that works in a loop
  (a model call, a tool, a pause to think, the next call) spends most of its
  time silent between calls, and that silence kept its usual output from ever
  counting as a norm, so a loop whose output jumped 4× raised nothing. Quiet
  time spent on a tool or thinking between calls no longer counts as a pause;
  silence while the agent says it's working still does. Desktop 0.5.1 has the
  same fix.

## [0.9.0] — 2026-11-29

### Added

- **Claude Agent SDK adapter** (`@dan-build/agentstat/claude-agent-sdk`):
  `trackClaudeAgent(stream, query(…))` passes the messages of a `query()`
  through and reports the run: requests and output (streamed with
  `includePartialMessages`), tool calls, each subagent as its own agent, and
  the result's cost.
- **OpenAI Agents SDK adapter** (`@dan-build/agentstat/openai-agents`):
  `trackOpenAiAgentsRun(stream, result)` reports a streamed run: model
  responses and their output, tool calls, handoffs (each agent its own), and
  tools awaiting approval.
- **Adapters say when an agent needs you.** A sink with `attention` (an
  `AgentStream` has it) hears it: the AI SDK adapter on `tool-approval-request`
  and on a `useChat` tool part awaiting approval, the AG-UI adapter on a run
  that finishes interrupted for input (AG-UI 1.0 `outcome`), and the OpenAI
  Agents adapter on `tool_approval_requested`.

### Changed

- The AI SDK adapter counts a `tool-input-error` (tool arguments the model got
  wrong) as an error.

## [0.8.0] — 2026-11-26

### Added

- **Attention: an agent that needs you.** A source can now say an agent
  needs attention: `stream.attention(id, { reason, message })`, with
  `reason` one of `needs-you`, `done`, `failed`, `stalled`, `runaway` or
  `budget`. `useAgentTelemetry` returns `needsYou` (why, and for how long)
  for an agent waiting on the person, until it does anything after asking.
  `AgentStatusBadge` and `AgentRoster` show "Needs you" first, and the new
  `onAttention` callback (on the hook and on `<AgentStat>`) fires for fresh
  notices, not for history replayed on connect. The chart announces "needs
  you" to screen readers. `connectSse` carries attention from
  `createSseHandler`, and from the AgentStat service on your Mac.
- **Cost.** A `{ type: 'cost', usd }` event adds to an agent's total, without
  changing its status or when it was last heard from. `getStats()` and
  `useAgentTelemetry` return `costUsd`, and `AgentRoster` shows a Cost column
  when any agent reports cost.
- The shadcn/ui `agent-status-badge` and `agent-roster` show "Needs you" and
  cost the same way, and now require `@dan-build/agentstat@^0.8.0`.

Versions before 0.8.0 don't know `cost` events: connected to a source that
sends them (the AgentStat service from the Mac app's next release), they count
one as activity from the agent. Update the library together with the app.

### Fixed

- **An attention message no longer removes the agent.** A source that sent
  one (the AgentStat service has since 0.2.0 of the Mac app) made a chart or
  `useAgentTelemetry` drop that agent, because any message that wasn't an
  event or a description was taken as a removal.

## [0.7.2] — 2026-11-20

### Fixed

- **No false runaway alarm on an agent's first burst after thinking.** An
  agent that started with a reasoning trickle (status `thinking`) had that
  trickle taken as its normal rate, so its first real output was flagged as
  a runaway, and the alert could stay open. Output while `thinking` no
  longer defines the usual peak, the climbing-output check or the slow
  reference rate of an agent that is producing. While the agent is still
  thinking, its peak is judged against all of its output, so a runaway
  then is still caught. On a fresh, independently written evaluation
  set (27 scenarios, now in `npm run eval:detectors` as `holdout3`),
  precision rose from 51.6% to 61.5% and false alarms fell from 5.1 to 3.4
  per agent-hour, with recall unchanged; every earlier set is unchanged.

- **A pinned anomaly label shows the severity shape.** When a label is pinned
  inside the plot it covers its own marker, so severity showed by color
  alone. A pinned label now starts with the shape (▲ warning, ◆ critical)
  and the covered marker is no longer drawn.

## [0.7.1] — 2026-11-20

### Fixed

- **Anomaly labels stay inside the plot on narrow charts.** A marker whose
  label fit on neither side of it used to run over the y-axis labels (seen
  on phone-width charts). The label is now pinned inside the plot, and
  shortened with "…" only when the plot is narrower than the label.

## [0.7.0] — 2026-11-09

### Changed

- **Calls reported when they end are drawn as plateaus.** A `tokens` event
  with `since` (output reported as one block, as Claude Code's telemetry
  does) now draws at its average rate across the whole call, zero between
  calls, instead of a needle at its end. Detection and health are unchanged.
- **Agents that report per call show their tokens, not a rate or a health
  score**: `AgentRoster` and the chart's panel show "–" for both (an
  instantaneous rate doesn't exist for them, and a score built on one would
  mislead). `AgentTelemetry` adds `perCall`.
  An agent that streams again leaves per-call mode, and its rate returns.
  (With `metric="both"` the dashed token line still draws per sample.)
- The shadcn registry components now require `@dan-build/agentstat@^0.7.0`
  (the roster reads `perCall`).

## [0.6.0] — 2026-10-22

### Changed

- **Progress is unknown until an agent reports it**, and the default
  `metric` is now **`'auto'`**: progress once every visible agent reports
  it, token rate otherwise. What you'll notice:
  - Agents that never send progress (token-rate or event integrations)
    plot their token rate instead of a flat 0% line — including with the
    default props and `createAgent`, whose 0 doesn't count as reported (a
    starting value above 0 in the `agents` prop does).
  - A line's progress starts at the first report; nothing is drawn as 0%
    before it.
  - With an explicit `"progress"` or `"both"`, an agent that hasn't
    reported progress has no progress line (its token line and anomaly
    markers still show), reads "–" when inspected, and is skipped by
    keyboard inspection; if none has reported it, the chart says so.
  - `getLiveMetrics` adds `progressKnown`.
  - Types: `ChartMetric` gains `'auto'` (exhaustive `switch`es over it need
    a case).

### Added

- **`createAgentStream()` / `useAgentStream()` and `<AgentStat source>`.**
  Push agent events into a stream from anywhere, before or after a chart
  mounts; the chart subscribes, replays the stream's last 5 minutes at their
  original times, and adds agents as their first events arrive (after the
  `agents` prop's, which keep their names and colors). `describe(id, …)` sets
  a name, color or band; `remove(id)` takes an agent off. One stream can feed
  several charts. `agents` is now optional.
- **`useAgentTelemetry(source)`** and small components built on it —
  **`AgentStatusBadge`** ("Waiting · bash · 12s"), **`AnomalyBanner`**,
  **`AgentRoster`** and **`AgentTimeline`**: the chart's event handling and
  anomaly detection without a canvas, themed like the chart, with
  `onAnomaly` / `onAnomalyEnd` / `onHealthChange` and static `agents` like
  the chart's. Anomalies are announced to screen readers once each.
  Tree-shaken away from apps that only render the chart.
- **shadcn/ui registry**: the four components as shadcn/ui source (Tailwind,
  `Badge` / `Alert` / `Table`, lucide icons), installable with `npx shadcn
  add` from `public/r/` in this repository. The library exports the
  behavior they share: `useAnomalyAnnouncer` and `timelineBars`.
- **`tokens` events take `since`** (same clock as `time`): output that
  arrives as one block after the fact is plotted at its average rate over
  `[since, time]`, and its time from `start` is the TTFT (the whole call if
  `since` is the start itself).
- **`AgentSource`**, for your own sources: `subscribe(listener, after)`
  delivers kept messages with `seq` above `after`, in `seq` order, then live
  ones. A chart that re-subscribes to the same source (StrictMode) passes the
  last `seq` it applied, so nothing is applied twice; a different source starts
  its stream data over.
- **Adapters**, as separate entry points with no dependencies (0.5–2.5 KB each,
  server-safe):
  - **`@dan-build/agentstat/ai-sdk`** (Vercel AI SDK v5–v7):
    `createChatTracker` for `useChat` messages and status (with
    `clientTools` for tools your frontend runs), `createAiSdkTap` /
    `tapAiSdkStream` for `streamText().fullStream` and UI message stream
    chunks.
  - **`@dan-build/agentstat/ag-ui`**: `createAgUiTap` for AG-UI protocol
    events.
  - **`@dan-build/agentstat/otel`**: `createOtelProcessor`, a span
    processor for anything instrumented with the OpenTelemetry GenAI
    conventions — model calls (`chat`, `text_completion`,
    `generate_content`), tool calls (`execute_tool`) and agents
    (`invoke_agent`, and remote CLIENT agents as live runs), with span
    times, output tokens (or output text), time to first chunk, finish
    reasons — waiting on tools the app runs without spans, for up to 2
    minutes — and error status. The README maps `gen_ai.*` to AgentStat events.
  - **`@dan-build/agentstat/sse`**: `createSseHandler` streams an agent
    stream as Server-Sent Events from any Fetch-API server (Next.js route
    handlers, Hono, Bun, Deno, Workers), optionally picking a stream per
    request; `connectSse` is the browser-side source for `<AgentStat
    source>`, one connection however many charts use it. History is
    replayed on connect; drops and error responses reconnect with backoff
    and resume; a restarted server's replay isn't shown twice; event times
    travel as ages, so they don't depend on either machine's clock; a client
    that stops reading is disconnected instead of buffered. The entry also
    exports `createAgentStream` for server code (the main entry is
    client-only).
  - **`@dan-build/agentstat/langchain`** (LangChain.js / LangGraph.js):
    `createLangChainCallbacks` (a callback handler), and
    `tapLangChainStream` / `createLangChainTap` for `streamEvents` v2. An
    agent is busy while it has a model or tool run open; the end of an
    invocation closes what it left open. Per-run agent routing:
    `bySubgraph()` gives each agent of a LangGraph supervisor or swarm its
    own line.

## [0.5.0] — 2026-10-22

### Added

- **Stream events: `ref.push(id, event)`.** Forward what your stream emits —
  `start`, `tokens` (a chunk `count` or a running `total`), `tool-start` /
  `tool-end` (nested and parallel calls, `error: true`), `error`, `finish`,
  each with an optional `time` — and AgentStat derives the token rate, time to
  first token, inter-token latency and status. No hand-computed rates: the
  rate window adapts to how often tokens arrive, so per-chunk and batched
  delivery read as a steady rate, and the rate drops to zero as soon as the
  model hands off to a tool or finishes. TTFT feeds the health score's
  latency trend. `updateAgent` is unchanged.
- **`ref.getStats(id)`**: total tokens, TTFT, inter-token latency, the open
  tool call and time in the current status.
- **`waiting` status** for an agent blocked on something outside the model (a
  tool call, subagents, a person), with its own icon. Quiet output is expected
  while waiting: only a wait longer than **`waitingStallMs`** (5 min) is a
  stall, reported as `waiting on run_tests for 300s`. Moving between
  `waiting` and the other working states isn't thrash. `push` sets it for
  tool calls; with `updateAgent`, report it yourself. Health doesn't count
  zero output against an agent while it's waiting.
- **Type changes.** `AgentStatus` has a new member, so exhaustive `switch`es
  over it need a `waiting` case. `AgentStatRef` has two new methods, so mocks
  typed as `AgentStatRef` need `push` and `getStats`. `AnomalyConfig` has a
  new field, `waitingStallMs`, so complete objects of that type need it (a
  `Partial<AnomalyConfig>` for `anomalyConfig` doesn't). If you copied the
  `thrashBenignStatuses` default, add `waiting` to it.
- **Measured.** The detector evaluation gains two sets of event-driven agents:
  one written with this change, and a fresh holdout of 20 scenarios written
  by a reviewer who saw neither the detectors nor the other sets (chat
  streams, tool-heavy coding agents, orchestrators, reasoning models, hung
  tools, dropped streams, repetition loops). On that holdout: 100% recall
  (10/10); precision 28.8% → 54.8% and false alarms 6.6 → 2.2 per agent-hour
  after fixes to how the rate is derived (the first figures are from before
  any change made after seeing it). The earlier three sets are unchanged.

### Changed

- **Internal architecture.** The 2,100-line component is split into a
  framework-free store (`src/core/store.ts`), a canvas renderer
  (`src/core/draw.ts`), shared view geometry, and small UI components
  (`src/ui/`). Canvas output is unchanged, verified call-for-call by renderer
  snapshot tests. The public API and types are unchanged.
- **Overlay rows (legend, panel) re-render synchronously** via
  `useSyncExternalStore` when the store publishes, so the panel can be one
  health tick fresher than before.
- **`onAnomaly` / `onHealthChange` fire after each agent's state is updated.**
  A callback that throws no longer stops other agents' state from updating
  during that tick.

- **Faster, leaner sample buffers.** Samples are stored in typed-array ring
  buffers (16 B per sample, shrinking when the window shrinks). Long windows
  are downsampled with M4, which keeps every column's minimum and maximum,
  so isolated spikes and dips can't disappear (the previous LTTB downsampler
  could drop them). At 50 agents, 15-minute windows and 20 Hz, the slowest
  frame went from ~200 ms to under 15 ms and memory from 170 MB to 50 MB.

- **Lines can no longer overshoot the data.** Curves are drawn as monotone
  cubics: between two samples the line stays within their range. Previously a
  peak could be drawn past its true value (progress above 100%), and a fall to
  zero could dip below the axis.

- **Anomaly detection rebuilt to stop crying wolf**, and measured. A labelled
  evaluation (`npm run eval:detectors`) replays 48 scenarios through the real
  store in three sets: written with the change, an adversarial set written by
  a reviewer to find blind spots, and a holdout set written by another
  reviewer who hadn't seen the tuning. Against 0.4:

  | Set | Precision | Recall | False alarms / agent-hour |
  |---|---|---|---|
  | Original | 38.7% → 100% | 85.7% → 100% | 36.6 → 0 |
  | Adversarial | 23.1% → 100% | 66.7% → 100% | 47.0 → 0 |
  | Holdout | 7.3% → 56.4% | 73.3% → 86.7% | 63.4 → 4.0 |

  The remaining holdout errors are long tool calls and orchestrator waits
  reported as `active`/`thinking` (see the README's limitations), which need a
  richer status than the detectors receive today.
  - **Stall:** "no output" is judged relative to the agent (an average below
    5% of its recent high), so a trickle or heartbeat can't hide a stall. The
    limit while `active` is now 10 s (tool calls often pause output for
    several seconds); while `thinking`, 30 s (`thinkingStallMs`).
  - **Spike:** compared with the agent's usual peak (95th percentile of its
    active output over 30 s), so bursty but healthy output, resuming after any
    pause and start-up ramps don't alert. Catches sustained runaways (the last
    second's average), isolated bursts (one sample ≥ 4×) and slow climbs (rate
    still rising over 30 s). An open spike keeps the baseline it opened
    against, so a long runaway can't become its own normal; after 10 minutes
    (`spikeMaxEpisodeMs`) the new level is accepted. Works with sparse or
    batched telemetry. **Breaking:** `spikeZScore` is replaced by `spikeRatio`
    (1.5) and `spikeMinIncrease` (3 t/s).
  - **Thrash:** moving between normal working states (`active`, `thinking`,
    `complete`, set by `thrashBenignStatuses`) doesn't count; messages name the
    statuses involved.
  - **Episodes:** an alert ends after 5 s without its condition (so a retry
    loop stays one episode), can't flicker between warning and critical, and
    reports its end through the new **`onAnomalyEnd`** callback and a
    screen-reader announcement — also when detection is switched off or the
    agent is removed. Spike anomalies carry the `baseline` they were compared
    with.
  - **Context:** a slow per-agent reference rate keeps a gradual decay from
    hiding a stall; naturally slow agents (under 0.5 t/s) aren't "stalled";
    output returning after a stall isn't a spike; when the caller never sends
    a status, only total silence counts as a stall.
  - **Stall clock:** quiet time while `waiting` or `complete`, or while
    `thinking` before output starts, is no longer counted toward a stall in
    the next status — each is judged by its own limit.
  - **Reference rate** is a plain average of the agent's first 10 s of
    output before the slow average takes over, so a start-up ramp can't make
    normal output look like a runaway later.
  - **Detector history** no longer depends on the visible window: the store
    keeps what the slowest rule needs (75 s by default), so stall durations
    are reported in full and thinking stalls can escalate.

### Fixed

- **A paused view no longer changes** as new data arrives in its window.
- **The screen-reader summary** is present in the first render and in
  server-rendered markup.
- **First-render rows are validated** like later updates: duplicate ids are
  dropped, and invalid values are normalized.
- **Removing the inspected agent** clears the tooltip; Enter no longer fires
  `onPointClick` for an agent that's gone.

## [0.4.1] — 2026-10-21

An interface review under worst-case conditions: many agents, very long names,
phone-width and short charts, right-to-left pages and empty states.

### Added

- **Legend overflow menu.** The legend stays on one row. Agents that don't fit
  move into a "+N" menu with a "Show all agents" shortcut. It closes on Escape
  (returning focus) or on a click outside.
- **`panel: 'auto' | 'always' | 'never'`.** By default the per-agent panel hides
  on charts under 560 × 340 px, where it used to cover half the data.

### Fixed

- **24 agents:** the legend wrapped into several rows over the plot.
- **Long names:** they wrapped onto multiple lines in the panel. They're now
  truncated on one line, with the full name on hover.
- **Rates of 100 t/s and up** drop the decimal (`4,814 t/s`, not `4,814.0 t/s`).
- **Right-to-left pages:** units flipped (`t/s 14.0`) and time ticks reversed
  (`4s−`). The chart is now always laid out left to right, and names are
  isolated so any script renders correctly.
- **Empty-state text** was crossed by a grid line.
- **Theme switches** no longer animate every color at once.

### Changed

- **Buttons have 40 px tall hit areas** (24 px visible), without overlapping
  their neighbors.
- **The pause/resume icon swap** takes 300 ms, matching the other icon
  transitions.
- **The panel's rate** shows the latest sample rather than the eased line tip.
- **Development tooling upgraded:** React 19 (React 18 still tested), Vite 8,
  Vitest 5, TypeScript 6, tsup 9. CI runs on Node 22 and 24. Node 20 is end-of-life,
  and Vitest 5 requires Node 22.12 or newer.

## [0.4.0] — 2026-10-21

A reliability, honesty and polish release. The chart can no longer be stopped
by bad input, every health number now comes from a signal you actually
supplied, and the component got a full visual and accessibility pass. CI and
publishing are gated end to end.

### Breaking

- **`HealthMetrics.hallucinationRisk` is `number | null`.** It used to default
  to 10% for every agent, a number nothing measured. It's now `null` unless you
  pass `confidenceScore` or report status `'hallucinating'`.
- **`HealthMetrics.latencyTrend` is a real trend, or `null`.** It used to
  classify one latency sample against fixed thresholds (and was always
  `'stable'`, because `latencyMs` couldn't be reported). It now compares recent
  `latencyMs` reports and is `null` until there are four.
- **`tokenEfficiency` scales with the band.** The fall-off outside
  `expectedTokensPerSec` is relative to the band's upper edge instead of a fixed
  4 points per token/s, so it means the same thing for 10 t/s and 1000 t/s
  agents.
- **No backfilled history.** Each agent starts with one real sample (its
  declared `current` state) instead of 80 fabricated ones. This also removes a
  false *critical* spike on the first real update and a fake average that hid
  real values from health scoring.
- **`createAgent` and `demoAgents` no longer set a color.** They use the theme
  palette, which reads on light and dark backgrounds. (The old `#111111` default
  was invisible on dark.)

### Added

- **Partial updates:** `updateAgent(id, { tokensRate?, progress?, status?,
  latencyMs?, confidenceScore?, errorCount? })`. Omitted fields keep their
  value. The positional form still works.
- **`theme: 'light' | 'dark' | 'system'`**, with contrast-checked tokens and a
  hue-distinct default palette. `styles` accepts any CSS color, including
  `var(--token)`.
- **`onPointClick`** (replaces the misnamed `onSpikeClick`, which still works).
- **`simulateData={{ seed }}`** for reproducible demos and tests.
- **`ariaLabel`**; `height` accepts any CSS length.
- **Relative time axis** (`−5s … now`) and a `t/s` unit caption on token axes.
- **Keyboard inspection:** ←/→ samples, ↑/↓ agents, Home/End, Enter, Esc.
- **Accessibility:** screen-reader summary of every visible agent; anomalies
  announced through live regions; legend chips and Pause are `aria-pressed`
  toggles with focus rings and 24 px targets; status shown with text and icon;
  severity shown with marker shape (▲ warning, ◆ critical) as well as color;
  `prefers-reduced-motion` respected.
- **Stall detection for silent agents:** no data at all for `stallDurationMs`
  while active now counts as a stall.

### Fixed

- **Any non-hex color stopped the chart permanently.** `'red'`, `#f00`, `rgb()`
  or `var()` made the gradient code throw inside the animation loop. Colors are
  now parsed safely, and a failing frame can no longer stop the loop.
- **`NaN` / `Infinity` poisoned the chart.** `NaN` made health `NaN` for good;
  `Infinity` pinned the token axis at infinity. Non-finite values are rejected.
- **Stale window:** with `windowSeconds` set, an agent that stopped reporting
  left a smear of expired points at the left edge.
- **Thrash off-by-one:** the status in effect at the window start was counted as
  a change, flagging normal thinking↔active loops.
- **Repeated `onAnomaly` calls** every 500 ms for one ongoing incident. It now
  fires once per episode (and on escalation).
- **Hiding an agent stopped monitoring it** (no anomalies, no health updates).
- **Hidden agents forced 60 fps redraws forever.**
- **Pause only paused the simulator.** It now freezes the view while data keeps
  buffering.
- **Container resizes and display changes were missed.** Sizing now uses
  `ResizeObserver` and tracks `devicePixelRatio` changes.
- **1-hour windows silently showed ~17 minutes.**
- **`maxHistoryPoints` had no effect.** It's now an exact memory cap, default
  100 000; retention stays time-based.
- **Changes to `name`, `color`, `config` or `visible`** on existing agents in
  the `agents` prop were silently ignored.
- **The downsample cache was invalidated on every sample** at long windows
  (several ms per frame at 15 min). It now recomputes at most once per bucket.
- **Dead buffer space wasn't reclaimed** until 20 000 stale samples had
  accumulated.
- **Theme switches kept stale gradients**; non-hex backgrounds picked the wrong
  overlay theme.
- **Next.js App Router:** `'use client'` was stripped from the build.
- **TypeScript CommonJS consumers** (`node16` / `nodenext`) resolved ESM types.
- **Tree-shaking:** importing only `detectAnomalies` pulled in the whole
  component (15.5 KB → ~1 KB).
- **React 19 typings.**
- **The flaky user-lock test** is now deterministic.

### Changed

- **The library build is unminified**, so bundlers can tree-shake it. Shipped
  size is ~16 KB min+gzip, guarded by a size budget in CI.
- **The panel shows the latest sample**, not the eased line tip, so it can't lag
  behind the data when animation frames are throttled (background tabs).
- **The README uses light and dark screenshots** instead of a 6.7 MB GIF. They
  are generated reproducibly with `npm run screenshots`.
- **Status is no longer shown in all caps**, and labels moved to a system UI
  font with tabular figures for live numbers.

### Infrastructure

- **CI now runs** (the workflow lived outside `.github/workflows/`). It covers
  Node 20/22/24 and React 18/19 and runs typecheck, lint, tests, build, a size
  budget, publint and attw.
- **Publishing is tag-triggered** and runs every check first. It verifies that
  the tag matches `package.json`, then publishes with provenance (via the
  `NPM_TOKEN` secret, or npm Trusted Publishing once configured).
- **Dev harness and examples are type-checked.** The Vercel AI SDK example was
  rewritten for v5+ (`useChat`).
- **Dependabot added.**

## [0.3.0] — 2026-06-25

Two themes in this release. First, **anomaly detection** — the first feature that
does something a generic charting library fundamentally can't: it understands
*agent behavior*, not just plots numbers. Second, a thorough **rendering
correctness and quality pass** on the chart itself: the time axis, the live tip,
the curve, and the health readout were all reworked so what you see is an
accurate, stable reflection of the data. **No breaking changes** — every new
prop is additive and defaults to prior behavior.

### Added — anomaly detection

- **`anomalyDetection?: boolean`** (default `false`) — enable automatic detection
  of three real agent failure modes, derived purely from data the agent already
  emits (no consumer-supplied confidence magic):
  - **Stall** — token rate sits at/near zero for a sustained period *while the
    status still claims `active`/`thinking`*. The agent says it's working but
    isn't producing output (hung tool call, deadlock, infinite wait).
  - **Spike / runaway** — token rate jumps to a statistical outlier (z-score)
    against the agent's *own* rolling baseline. Self-calibrating, so it adapts to
    each agent's normal range instead of using brittle absolute thresholds.
  - **Thrash** — status oscillates rapidly (e.g. active→stuck→active→stuck)
    within a short window.
  When on, anomalies are drawn on the chart as markers (a dashed guide line, a
  severity-colored dot — amber for warning, red for critical — and a plain-
  language label like `stalled 8s while active` or
  `token spike 80/s (3.2σ above ~10/s)`), and reported via `onAnomaly`.
- **`anomalyConfig?: Partial<AnomalyConfig>`** — override detection thresholds
  (stall duration, spike z-score, thrash count/window, etc.). Merged over
  `DEFAULT_ANOMALY_CONFIG`; only the fields you set change.
- **`onAnomaly?: (agentId, anomaly) => void`** — fires once per distinct anomaly
  occurrence (not every frame, not every detection tick). Use it to log, alert,
  or page.
- **`ref.getAnomalies(id)`** — returns the anomalies currently active for an
  agent (empty array when none, or when detection is off).
- New exports: `detectAnomalies`, `DEFAULT_ANOMALY_CONFIG`, and the types
  `Anomaly`, `AnomalyKind`, `AnomalySeverity`, `AnomalyConfig` — so you can run
  detection standalone or type your own handlers.

### Fixed — chart rendering correctness

These fixes address cases where the rendered line did not faithfully or stably
represent the underlying data. They affect every consumer, not just the demo.

- **Time-axis warping (the line appeared to "rewrite history").** In the
  no-window view the x-domain was anchored to wall-clock time and to the oldest
  *downsampled* point, both of which shifted every frame — so the same data was
  re-projected onto a moving coordinate system and the line crawled and warped
  even though its values were fixed. The x-domain is now anchored to real sample
  timestamps over a fixed span: history holds its x-position and the line scrolls
  cleanly left. Applied identically to the draw loop and the hover hit-test so
  the two never disagree.
- **Progressive cramming / slowdown over a session.** With no window set, the
  view stretched to the buffer's entire (growing) extent, squeezing ever more
  time into the same pixels — the line condensed, downsampling worked harder, and
  point positions drifted as old samples evicted. The no-window view is now a
  bounded rolling window (see `DEFAULT_VIEW_MS`), so density stays constant and
  the draw cost stays flat regardless of session length.
- **Buffers never evicted in no-window mode.** Memory grew to the hard cap and
  the per-frame window slice walked thousands of stale points. Time-based
  eviction now always runs, bounded to the active view, so memory and slice cost
  stay bounded in every mode.
- **Live tip lagged the dot.** The newest sample and the lerped live dot were
  both pinned to the right edge at *different* y-values, leaving a tiny vertical
  segment that shrank as the lerp caught up — the dot appeared to lead while the
  line trailed behind it. The tip is now a single leading point the curve flows
  into, so the dot and the line end are the same point.
- **Token-axis instability.** The token-rate axis ceiling snapped to every change
  in the observed max, moving all historical points vertically on each rescale.
  It is now a *sticky* ceiling: it rises immediately so a spike never clips, holds
  steady through normal fluctuation (dead-band), and only eases downward slowly
  when the true max has dropped and stayed down.
- **Health numbers oscillated and didn't track the line.** `tokenEfficiency` was
  computed from a single instantaneous sample, so it jittered every tick. It now
  derives from a representative recent average (the same window stability uses),
  so the number reflects what the chart shows. Behavior verified unchanged
  against the existing health tests.

### Changed — chart rendering quality

- **Area fill follows the line's curve.** The filled area beneath each line was
  built from straight polyline segments while the line itself was a smooth
  spline, leaving a visibly jagged fill edge under a smooth curve. Both now trace
  the identical Catmull-Rom path.
- **Cleaner spline.** Round line joins replace the default miter (no sharp spikes
  at vertices), and spline control points are clamped to each segment's own span
  so steep changes can't overshoot into loops — a tidier, more faithful curve on
  spiky data.
- **`calculateHealth(agent, recentRates, anomalies?)`** now takes an optional
  third argument. When detected anomalies are passed, the composite health
  **score** is penalized by real, data-derived signals (a stall hurts more than
  a transient spike; critical more than warning). **Fully backward compatible:**
  called with the original two arguments (or an empty anomaly list), the score is
  byte-identical to 0.2.x — verified by the existing health tests, which pass
  unchanged.

### Added — view bounding

- **`DEFAULT_VIEW_MS`** — internal constant (currently 10 s) defining the visible
  span when no `windowSeconds` is set. Chosen so the visible sample count stays
  below the downsample threshold at typical update rates, keeping the line
  downsample-free and rock-stable. *Note for a future minor release: this is a
  strong candidate to surface as a `defaultViewSeconds` prop so consumers can
  tune it without a code change.*

### Demo / dev harness

- The `dev/` demo app was rebuilt as a locked single-screen "instrument" layout
  with a dark default and a light/dark toggle, a progress/tokens/both metric
  switch, folded-in trigger and health panels, and a recover control that clears
  a stuck/anomaly agent's user-lock. The demo is not part of the published
  package, but it now exercises the real component faithfully.

### Performance

- Detection runs on the existing 500 ms sync interval, **not** the render hot
  path — the animation loop only *renders* cached results. So this does not
  regress the input-latency / INP work from 0.2.0; an idle chart with detection
  on stays idle.
- The bounded default view keeps the no-window draw downsample-free in the common
  case, so per-frame chart cost stays flat as a session runs long.

### Tests

- 128 tests total (up from 94). New: the `anomaly` detector module (24 cases,
  including the false-positive edges — flat-baseline spikes, brief idle dips,
  healthy steady agents, division-by-zero guards) and component integration
  (off-by-default returns empty, `onAnomaly` fires once per occurrence, a
  healthy agent triggers nothing), plus health-score penalty tests. The
  rendering fixes above live in the draw/scale layer, which the existing
  stubbed-canvas suite intentionally does not pin; the health-metric change was
  verified against the existing health assertions.

### Known limitations / honest notes

- Default detection thresholds (3σ spike, 5 s stall, 4 status changes / 4 s
  thrash) are reasoned defaults, not field-tuned against a corpus of real agents.
  They are fully overridable via `anomalyConfig`, and the on-chart markers make
  miscalibration visible so you can tune to your workload.
- Detection is **opt-in**. With `anomalyDetection={false}` (the default) there is
  zero behavioral or performance change from 0.2.0's detection-free path.
- "Anomaly detection" here is explainable rolling statistics (z-score, flatline,
  transition frequency) — deliberately not a model and not branded "AI". Every
  flag carries the numbers that triggered it.
- `maxHistoryPoints` is now largely superseded by time-based eviction and the
  bounded default view; it is retained for compatibility but no longer the
  primary memory control. Expect it to be formally deprecated in a future minor.
- The live tip advances toward each new sample by interpolation; at update rates
  well below the frame rate the leading edge is smoothed but still chasing
  discrete samples (it does not predict future values — by design for a
  telemetry tool).

### Tests

- 128 tests total (up from 94). New: the `anomaly` detector module (24 cases,
  including the false-positive edges — flat-baseline spikes, brief idle dips,
  healthy steady agents, division-by-zero guards) and component integration
  (off-by-default returns empty, `onAnomaly` fires once per occurrence, a
  healthy agent triggers nothing), plus health-score penalty tests.

### Known limitations / honest notes

- Default thresholds (3σ spike, 5 s stall, 4 status changes / 4 s thrash) are
  reasoned defaults, not field-tuned against a corpus of real agents. They are
  fully overridable via `anomalyConfig`, and the on-chart markers make
  miscalibration visible so you can tune to your workload.
- Detection is **opt-in**. With `anomalyDetection={false}` (the default) there is
  zero behavioral or performance change from 0.2.0.
- "Anomaly detection" here is explainable rolling statistics (z-score, flatline,
  transition frequency) — deliberately not a model and not branded "AI". Every
  flag carries the numbers that triggered it.


## [0.2.0] — 2026-06-19

A feature-and-correctness release. Three things that matter: the chart can now
plot **token rate** (not just progress), it supports a **time-based sliding
window** with downsampling for long-running sessions, and several rendering
correctness/perf issues from the 0.1.x line are fixed. **No breaking changes** —
every new prop is additive and defaults to prior behavior.

### Added

- **`metric?: 'progress' | 'tokens' | 'both'`** (default `'progress'`). The chart
  was previously hardcoded to plot the progress curve even though token rate is
  the headline metric — so the rendered line did not match what the library
  advertised. Now:
  - `'progress'` — unchanged 0.1.x behavior (0–100% on a fixed left axis).
  - `'tokens'` — plots token rate on a **data-driven auto-scaled axis**, so a
    slow agent and a fast one are both legible instead of one flatlining.
  - `'both'` — **dual-axis**: progress on the left (solid), token rate on the
    right (dashed overlay), each on its own scale.
- **`tokenAxisMax?: number`** — pins the token-rate axis ceiling. Defaults to
  auto-scaling to the highest visible token rate (with headroom), rounded to a
  clean 1/2/5 × 10ⁿ value (e.g. 35 → 50, 99 → 100).
- **`windowSeconds?: number`** — show only the last N seconds of history as a
  time-based sliding window, independent of sample count, with a time-linear
  x-axis. Omit it for the legacy count-based view bounded by `maxHistoryPoints`.
- **`smoothing?: number`** (default `0` = off, range `[0, 1)`) — optional visual
  smoothing of the **rendered line only**, via an exponential moving average.
  Damps frame-to-frame jitter from noisy metrics. **Display-only and off by
  default by design:** it softens real spikes, so health scoring and hover
  tooltip values always read the raw data and are never affected — only the
  drawn curve is. Leave at 0 when faithfully seeing every spike matters more
  than a calm line.
- **`ChartMetric`** type exported from the package entry so consumers can type
  their own `metric` values.
- Internal `TimeSeriesBuffer` module (not part of the public API): O(1)
  amortized append, count cap, time-based eviction, window slicing, and
  **LTTB (Largest-Triangle-Three-Buckets) downsampling** that preserves visual
  peaks/troughs naive sampling would drop. Used for the windowed render path.
- Internal `StatusLog` module (not public API): a sparse per-agent log of status
  *transitions* (one entry per change, not per sample) with O(log n) `statusAt`
  lookup. Enables true per-point status history without per-sample overhead.

### Changed

- Buffers are now time-indexed (`{t, value}`) rather than raw `number[]`. Both
  write paths (`updateAgent` and the built-in simulator) timestamp samples and
  evict by time when a window is active.
- All value→pixel conversions — the drawn spline, live dot, axis labels, and the
  hover hit-test — now route through one shared scale derivation. This is a
  correctness invariant: the hover target sits exactly on the rendered line in
  every metric/window combination, where previously the hit-test could drift.
- The hover tooltip now reports the **real per-point timestamp and status** for
  the hovered sample. Time comes from the time-indexed buffer; status comes from
  the sparse status-transition log (`statusAt`), so hovering a historical point
  shows the status that was active *then*, not the agent's current status. It
  also reports both the progress and token-rate value at that point so the
  tooltip is fully self-consistent.
- The reference line is interpreted against the left axis (progress % when
  progress is shown, otherwise the token-rate scale) instead of always 0–100.

### Fixed

- **Hover hit-test correctness.** The tooltip could mis-associate or mislabel the
  hovered point; it now uses the same windowed/downsampled point set and scale
  as the draw loop, so what you hover is what's drawn.
- **Per-frame canvas allocations.** The 2D context was re-fetched every frame and
  the area-fill and line gradients were rebuilt every frame for every agent.
  Context is now cached; gradients are cached per (geometry, color) and reused
  until a resize or color change. At the demo roster this cut ~1,200 gradient
  allocations/sec to a handful, scaling linearly with agent count.
- **Downsample cache correctness in live mode.** The window/downsample cache
  initially invalidated on every sample append, defeating itself during live
  streaming. The cache key is now authoritative with a window-proportional
  recompute interval, so steady-state windowed rendering does near-zero
  redundant work.

### Performance

This release was validated with a real Chrome DevTools trace at the 10-agent /
20 Hz target scale (via the new dev-only `dev/Stress.tsx` harness), which
surfaced and fixed several bottlenecks that data-layer measurement alone had
missed:

- **Dirty-frame rendering.** The canvas previously redrew every animation frame
  unconditionally — even when nothing changed — saturating the main thread and
  starving user input (measured INP ~544 ms, dominated by input *delay*). The
  RAF loop now skips the redraw when nothing has changed (no new data, lines
  converged, no scrolling window, no resize/toggle), while still redrawing
  during animation and throttled redraws for a scrolling time window. Result:
  INP dropped from ~544 ms to ~16 ms (idle) and hover INP from ~216 ms to
  ~136 ms — both in the "good" band.
- **Downsample cache thrash (tokens/both mode).** The token-axis auto-scale scan
  and the draw loop requested different downsample resolutions from the same
  single-slot buffer cache, evicting each other every frame and forcing two full
  LTTB passes per buffer per frame. Both now share one target, so the scan reuses
  the draw's cached result (measured ~178× less buffer work in that path).
- **Spline density.** Rendered point density was ~2 points per horizontal pixel;
  reduced to ~1 per 2 px, which is visually identical after Catmull-Rom
  smoothing but ~4× fewer `bezierCurveTo` calls per frame.
- **Token-axis scan.** Reduced from an every-frame full-resolution buffer walk to
  a bucketed (~4×/sec) scan over a downsampled set, with hysteresis so the axis
  no longer visibly rescales each frame.
- **Hover lookup.** The companion-series lookup is now a copy-free O(log n)
  binary search on the buffer (`nearestValueAt`) instead of allocating and
  linearly scanning a full array copy per candidate point on every mouse move.

For reference, the underlying data-layer cost (windowed slice + LTTB) is
~0.4 ms/frame at 10 agents / 20 Hz / 15 min.

### Tests

- Test suite expanded from 41 to **94 tests**: the `TimeSeriesBuffer` (append,
  eviction, slicing, LTTB endpoint/spike/monotonicity, cache bucketing, and the
  copy-free `nearestValueAt` binary search verified against a brute-force scan),
  the `StatusLog` (transition dedup, binary-search `statusAt` boundaries,
  eviction, range queries), metric selection across all three modes, `niceMax`
  axis rounding, `windowSeconds` integration, per-point status history, and
  display-only `smoothing` (including proof that health/tooltip values stay raw).
  Typecheck and lint clean.

### Known limitations

- Performance was validated in Chrome at 10 agents / 20 Hz via `dev/Stress.tsx`,
  with INP in the "good" band after the dirty-frame fix. Behavior at much larger
  scale (e.g. 20+ agents with very long windows) is improved but not formally
  benchmarked; the harness is included so you can measure your own workload.
- Status-colored line *segments* (visually shading the timeline where an agent
  was `stuck`/`hallucinating`) are not yet drawn — the per-point status data now
  exists to support this, but the rendering is deferred to a later release.
- One component test (`user-lock` sim re-roll) is intermittently flaky (~1 in 10
  runs) due to RNG timing in the simulator; it is a test-harness timing issue,
  not a product defect, and is tracked for a follow-up fix.

## [0.1.2] — 2026-06-17

### Added
- `maxHistoryPoints?: number` prop (default: 420) — makes the internal rolling buffer size configurable. Addresses the v0.1 "most recent ~420 samples" limitation and gives consumers control over memory footprint vs. visible history depth for long-running production monitors.
- `className?: string` and `style?: React.CSSProperties` on the root container — first-class support for design-system integration, Tailwind classes, emotion, etc.
- Hardened input sanitization in `updateAgent(...)` and the built-in simulator: `tokensRate` is clamped to `≥ 0`; `progress` is clamped to `[0, 100]`. Prevents malformed telemetry from breaking the chart or health math.

### Changed
- Buffer eviction logic now respects `maxHistoryPoints` everywhere (update path + simulation path).
- Pause UX is now visually obvious: a subtle "PAUSED" label is drawn directly on the canvas when the chart is paused.
- Documentation refreshed: README now highlights the new props and updated "History window" guidance; CHANGELOG Known Limitations section revised to reflect configurability.

### Fixed / Robustness
- Minor hardening around short/empty buffers in health scoring and drawing (no behavior change for normal usage).
- All existing tests continue to pass; new props are covered by expanded type surface and manual verification paths.

This is a focused **professionalization and robustness release**. No breaking changes. The component is now even easier to drop into real production dashboards while giving power users the dials they asked for.

## [0.1.0] — 2026-04-19

Initial public release.

### Added

- `AgentStat` React component rendering live LLM/agent telemetry to a canvas — token rates, progress, status, and a composite health score per agent.
- `createAgent(id, name, color?)` — one-line factory for the common `Agent` shape, filling in `data`, `current`, and `visible` defaults.
- `demoAgents` — ready-made 3-agent roster (Researcher / Critic / Executor) for demos, docs, and first-run exploration. Pair with `simulateData` for a zero-wiring chart.
- Imperative ref API: `updateAgent(id, tokensRate, progress, status)`, `getHealth(id)`, `getLiveMetrics(id)`.
- Automatic health scoring via `calculateHealth` — weights token efficiency, stability, hallucination risk, and latency trend; self-renormalizes when `latencyMs` is not provided so healthy agents reach 100.
- Built-in simulation mode (`simulateData: true`) for demos; disabled by default in production.
- Per-agent visibility toggles, hover tooltips with `onSpikeClick` callback, keyboard pause (spacebar), auto-theming from `styles.background`.
- DPR-aware canvas rendering with pixel-accurate hover hit-testing.
- Ref-driven animation loop (empty deps, refs-only reads) — the RAF loop is created once and never restarts.
- Canvas a11y: `role="img"`, dynamic `aria-label`, `:focus-visible` keyboard outline.
- Full TypeScript type exports: `Agent`, `AgentDataPoint`, `AgentStatus`, `AgentStatProps`, `AgentStatRef`, `HealthMetrics`.

### Tooling

- ESM + CJS builds via tsup; `.d.ts` declarations for both module systems.
- Vitest test suite covering `calculateHealth`, the `initialAgents` merge logic, robustness to missing props, and the public API surface.
- ESLint flat config (ESLint 9) scoped to `src/`.
- GitHub Actions CI running typecheck, lint, test, and build on push to `main` and all PRs.

### Known limitations

- The chart shows the most recent ~420 samples per agent. On-screen time span depends on the consumer's `updateAgent` call rate. A configurable time window is planned for v0.2 — see `ROADMAP.md`.
- Performance has been verified at the demo configuration (3 agents, sim tick). Validated load testing at higher scale (10 agents × 20 Hz, 30-minute session) is planned for v0.2.
