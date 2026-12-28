// The loop detector (src/loops.ts) and the adapters that feed it. The shared
// cases in fixtures/loops/cases.json also run against the desktop service's
// detector (desktop/daemon/src/loops.rs), so both say the same thing.
import { describe, it, expect } from 'vitest';
import shared from '../fixtures/loops/cases.json';
import { createLoopDetector, commandHead, withoutDurations, type ToolCall } from '../src/loops';
import { createAiSdkTap, createChatTracker, stopWhenLooping, type ChatMessage } from '../src/ai-sdk';
import { createClaudeAgentTap, loopHooks } from '../src/claude-agent-sdk';
import { createOpenAiAgentsTap } from '../src/openai-agents';
import { createLangChainCallbacks } from '../src/langchain';
import type { AgentAttention } from '../src/stream-core';

type Case = { name: string; calls: (ToolCall & { said: string | null; reset?: boolean })[] };
const { cases } = shared as unknown as { cases: Case[] };

describe('shared cases (same as the desktop service)', () => {
  for (const c of cases) {
    it(c.name, () => {
      const loops = createLoopDetector();
      for (const call of c.calls) {
        if (call.reset) {
          loops.reset();
          continue;
        }
        expect(loops.observe(call)).toBe(call.said);
      }
    });
  }
});

describe('createLoopDetector', () => {
  it('command heads leave arguments out', () => {
    expect(commandHead('cd /x && FOO=1 npm test -- --run')).toBe('npm test');
    expect(commandHead("/usr/bin/curl -H 'Authorization: x' https://a")).toBe('curl');
    expect(commandHead('rm -rf node_modules && npm install --force')).toBe('npm install');
    expect(commandHead('npm test 2>&1 | tail -20')).toBe('npm test');
    expect(commandHead('for r in a b; do gh api repos/$r; done')).toBe('gh api');
    expect(commandHead("cat > x.ts <<'EOF'\nexport const a = 1;\nEOF")).toBe('cat');
    expect(commandHead('git commit -m "fix; sk_live_abc123"')).toBe('git commit');
    expect(commandHead('TOKEN="abc def" npm test')).toBe('npm test');
    expect(commandHead('mysql s3cr3t')).toBe('mysql');
    expect(commandHead('`whoami` x')).toBe('a command');
    expect(commandHead('--tok=abc cmd')).toBe('a command');
    expect(commandHead('bash -lc "cd /x && cargo test --all"')).toBe('cargo test');
  });

  it('blanks durations, times and ids, keeps counts', () => {
    expect(withoutDurations('3 failed in 2.31s (120 ms)')).toBe('3 failed in # (#)');
    expect(withoutDurations('v1.2s3 and 10 items, 5min')).toBe('v1.2s3 and 10 items, #');
    expect(withoutDurations('log: _logs/2026-12-06T10_17_37_564Z-debug-0.log at 10:17:37')).toBe('log: _logs/#-debug-0.log at #');
    expect(withoutDurations('[request-id req_3bb81e3c29b6] op 1721a278f64f7fd6')).toBe('[request-id req_#] op #');
    expect(withoutDurations('id 3f2a9c1e-5b7d-4e8f-9a0b-1c2d3e4f5a6b, 12345678 rows, deadbeefcafe')).toBe(
      'id #, 12345678 rows, deadbeefcafe'
    );
  });

  it('stays linear on long runs', () => {
    const start = performance.now();
    for (const s of ['a-'.repeat(30_000), '0a'.repeat(30_000), 'a-1-'.repeat(15_000), '1-'.repeat(30_000)]) withoutDurations(s);
    expect(performance.now() - start).toBeLessThan(2_000);
  });

  it('your own lookup tools: an empty result is nothing found', () => {
    const loops = createLoopDetector();
    const said = [];
    for (let i = 0; i < 6; i++) said.push(loops.observe({ tool: 'searchDocs', input: { q: `q${i}` }, result: { results: [] }, time: i }));
    expect(said.slice(0, 5)).toEqual([null, null, null, null, null]);
    expect(said[5]).toBe('searched 6 times in a row and found nothing');
    // A hit starts over.
    const l2 = createLoopDetector();
    for (let i = 0; i < 8; i++) {
      const result = i === 4 ? [{ id: 1 }] : [];
      expect(l2.observe({ tool: 'web_search', input: { q: `q${i}` }, result, time: i })).toBeNull();
    }
  });

  it('your own tools: the same failing call, and a cycle', () => {
    const loops = createLoopDetector();
    const err = 'PaymentError: card_declined (insufficient funds)';
    const said = [0, 1, 2].map((i) => loops.observe({ tool: 'chargeCard', input: { amount: 10 + i }, result: err, error: true, time: i }));
    expect(said).toEqual([null, null, 'chargeCard failed the same way 3 times']);
    const l2 = createLoopDetector();
    const out = [0, 1, 2].map((i) => l2.observe({ tool: 'getWeather', input: { city: 'Oslo' }, result: { temp: 3 }, time: i }));
    expect(out).toEqual([null, null, 'repeated getWeather 3 times, same result each time']);
  });

  it('survives cyclic, huge and odd values', () => {
    const loops = createLoopDetector();
    const a: Record<string, unknown> = { x: 1 };
    a.self = a;
    const big = { rows: Array.from({ length: 50_000 }, (_, i) => ({ i })) };
    expect(() => {
      loops.observe({ tool: 't', input: a, result: big, time: 0 });
      loops.observe({ tool: 't', input: () => 1, result: Symbol('s'), time: 1 });
      loops.observe({ tool: 't', input: 10n, result: new Error('x'), error: true, time: 2 });
      loops.observe(null as unknown as ToolCall);
      loops.observe({ tool: '' });
    }).not.toThrow();
  });

  it('errors differ by their message', () => {
    const loops = createLoopDetector();
    expect(loops.observe({ tool: 'x', result: new Error('one'), time: 0 })).toBeNull();
    expect(loops.observe({ tool: 'x', result: new Error('two'), time: 1 })).toBeNull();
    expect(loops.observe({ tool: 'x', result: new Error('three'), time: 2 })).toBeNull();
  });
});

/** A sink recording attention only. */
function alerts() {
  const said: string[] = [];
  return {
    said,
    push() {},
    attention(id: string, a: AgentAttention) {
      said.push(`${id}:${a.reason}:${a.message}`);
    },
  };
}

const failing = 'Error: connect ECONNREFUSED 127.0.0.1:5432 (database unavailable)';

describe('adapters', () => {
  it('AI SDK fullStream: tool results feed the detector; a new call starts over', () => {
    const s = alerts();
    const tap = createAiSdkTap(s, 'w');
    tap({ type: 'start' });
    for (let i = 0; i < 3; i++) {
      tap({ type: 'tool-call', toolCallId: `c${i}`, toolName: 'query', input: { sql: `select ${i}` } });
      tap({ type: 'tool-error', toolCallId: `c${i}`, toolName: 'query', input: { sql: `select ${i}` }, error: new Error(failing) });
    }
    expect(s.said).toEqual(['w:looping:query failed the same way 3 times']);
    tap({ type: 'finish' });
    tap({ type: 'start' });
    tap({ type: 'tool-error', toolCallId: 'd', toolName: 'query', input: {}, error: new Error(failing) });
    expect(s.said).toHaveLength(1);
  });

  it('AI SDK UI message stream: input and output arrive apart', () => {
    const s = alerts();
    const tap = createAiSdkTap(s, 'w');
    tap({ type: 'start' });
    for (let i = 0; i < 3; i++) {
      tap({ type: 'tool-input-available', toolCallId: `c${i}`, toolName: 'getStatus', input: { id: 7 } });
      tap({ type: 'tool-output-available', toolCallId: `c${i}`, output: { state: 'pending' } });
    }
    expect(s.said).toEqual(['w:looping:repeated getStatus 3 times, same result each time']);
  });

  it('AI SDK: loops: false turns it off', () => {
    const s = alerts();
    const tap = createAiSdkTap(s, 'w', { loops: false });
    for (let i = 0; i < 3; i++) tap({ type: 'tool-result', toolCallId: `c${i}`, toolName: 'getStatus', input: {}, output: 1 });
    expect(s.said).toEqual([]);
  });

  it('useChat: finished tool parts feed the detector', () => {
    const s = alerts();
    const track = createChatTracker(s, 'chat');
    track([], 'ready');
    track([{ id: 'u', role: 'user', parts: [] }], 'submitted');
    const parts: ChatMessage['parts'] = [];
    for (let i = 0; i < 3; i++) {
      parts.push({ type: 'tool-deploy', toolCallId: `c${i}`, state: 'output-error', input: { env: 'prod' }, errorText: failing });
      track([{ id: 'u', role: 'user', parts: [] }, { id: 'a', role: 'assistant', parts: [...parts] }], 'streaming');
    }
    expect(s.said).toEqual(['chat:looping:deploy failed the same way 3 times']);
  });

  it('stopWhenLooping stops the tool loop, and starts over for the next call', () => {
    const said: string[] = [];
    const stop = stopWhenLooping({ onLoop: (m) => said.push(m) });
    const step = (i: number) => ({
      content: [{ type: 'tool-result', toolName: 'readFile', input: { path: 'a.ts' }, output: 'same' }, { type: 'text' }],
      n: i,
    });
    const steps = [step(0)];
    expect(stop({ steps })).toBe(false);
    steps.push(step(1));
    expect(stop({ steps })).toBe(false);
    steps.push(step(2));
    expect(stop({ steps })).toBe(true);
    expect(said).toEqual(['repeated readFile on a.ts 3 times, same result each time']);
    // A new call: its own steps.
    expect(stop({ steps: [step(0)] })).toBe(false);
    // Steps with only toolResults (no content).
    const s2 = stopWhenLooping();
    const old = Array.from({ length: 3 }, () => ({ toolResults: [{ toolName: 'ping', input: {}, output: 'pong' }] }));
    expect(s2({ steps: old.slice(0, 2) })).toBe(false);
    expect(s2({ steps: old })).toBe(true);
  });

  it('Claude Agent SDK: tool results feed the detector, per agent', () => {
    const s = alerts();
    const tap = createClaudeAgentTap(s, { agentId: 'fixer' });
    tap({ type: 'system', subtype: 'init' });
    for (let i = 0; i < 3; i++) {
      tap({ type: 'assistant', message: { content: [{ type: 'tool_use', id: `t${i}`, name: 'Bash', input: { command: 'npm test' } }] } });
      tap({
        type: 'user',
        message: { content: [{ type: 'tool_result', tool_use_id: `t${i}`, is_error: true, content: [{ type: 'text', text: 'FAIL sum.test.ts: expected 3, got 4' }] }] },
      });
    }
    expect(s.said).toEqual(['fixer:looping:npm test failed the same way 3 times']);
  });

  it('Claude Agent SDK hooks: nudge by default, stop on request, afresh per prompt', async () => {
    const said: string[] = [];
    const hooks = loopHooks({ onLoop: (m) => said.push(m) });
    const post = hooks.PostToolUseFailure[0].hooks[0];
    const fail = { hook_event_name: 'PostToolUseFailure', session_id: 's', tool_name: 'Bash', tool_input: { command: 'make' }, error: 'make: *** [all] Error 2 (missing header foo.h)' };
    expect(await post(fail)).toEqual({});
    expect(await post(fail)).toEqual({});
    const out = await post(fail);
    expect(out.hookSpecificOutput?.hookEventName).toBe('PostToolUseFailure');
    expect(out.hookSpecificOutput?.additionalContext).toContain('make failed the same way 3 times');
    expect(said).toEqual(['make failed the same way 3 times']);
    // A new prompt in that session starts over.
    await hooks.UserPromptSubmit[0].hooks[0]({ hook_event_name: 'UserPromptSubmit', session_id: 's' });
    expect(await post(fail)).toEqual({});

    const stopper = loopHooks({ action: 'stop' }).PostToolUse[0].hooks[0];
    const same = { hook_event_name: 'PostToolUse', session_id: 's', tool_name: 'Read', tool_input: { file_path: '/a/b.ts' }, tool_response: 'x' };
    await stopper(same);
    await stopper(same);
    expect(await stopper(same)).toEqual({ continue: false, stopReason: 'Stopped: repeated b.ts 3 times, same result each time.' });
    // Another session (or a subagent) is watched on its own.
    expect(await stopper({ ...same, agent_id: 'sub' })).toEqual({});
  });

  it('OpenAI Agents: function calls feed the detector', () => {
    const s = alerts();
    const tap = createOpenAiAgentsTap(s, { agentId: 'triage' });
    for (let i = 0; i < 3; i++) {
      tap({ type: 'run_item_stream_event', name: 'tool_called', item: { rawItem: { callId: `c${i}`, name: 'lookup_order', arguments: '{"id":"A1"}' } } });
      tap({ type: 'run_item_stream_event', name: 'tool_output', item: { rawItem: { callId: `c${i}` }, output: 'not found' } });
    }
    expect(s.said).toEqual(['triage:looping:repeated lookup_order 3 times, same result each time']);
  });

  it('LangChain: tool runs feed the detector; ToolMessage ids are ignored', () => {
    const s = alerts();
    const cb = createLangChainCallbacks(s, { agentId: 'agent' });
    cb.handleChainStart({}, {}, 'root');
    for (let i = 0; i < 3; i++) {
      cb.handleToolStart({ name: 'get_ticket' }, '{"id":42}', `t${i}`, 'root');
      cb.handleToolEnd({ lc: 1, type: 'constructor', kwargs: { content: 'ticket 42: open', tool_call_id: `call_${i}`, status: 'success' } }, `t${i}`);
    }
    expect(s.said).toEqual(['agent:looping:repeated get_ticket 3 times, same result each time']);
  });
});

describe('review fixes', () => {
  it('writes and replaces are not searches', () => {
    const loops = createLoopDetector();
    for (let i = 0; i < 8; i++) {
      expect(loops.observe({ tool: 'find_and_replace', input: { i }, result: '', time: i })).toBeNull();
      expect(loops.observe({ tool: 'upsert_search_index', input: { i }, result: [], time: i })).toBeNull();
    }
  });

  it('dates, maps, sets and binary data are told apart', () => {
    const values = [
      [new Date(1), new Date(2), new Date(3)],
      [new Map([[1, 'a']]), new Map([[1, 'b']]), new Map([[1, 'c']])],
      [new Set([1]), new Set([2]), new Set([3])],
      [new Uint8Array([1, 2]), new Uint8Array([1, 3]), new Uint8Array([1, 2, 3])],
    ];
    for (const [a, b, c] of values) {
      const loops = createLoopDetector();
      expect([a, b, c].map((result, time) => loops.observe({ tool: 'get', input: {}, result, time }))).toEqual([null, null, null]);
    }
  });

  it('long output that differs only at the end, or past the node limit, is different', () => {
    const loops = createLoopDetector();
    const head = 'x'.repeat(300_000);
    expect([1, 2, 3].map((n, time) => loops.observe({ tool: 'logs', input: {}, result: `${head}${n}`, time }))).toEqual([null, null, null]);
    const l2 = createLoopDetector();
    const rows = (n: number) => Array.from({ length: 30_000 + n }, (_, i) => i);
    expect([1, 2, 3].map((n, time) => l2.observe({ tool: 'rows', input: {}, result: rows(n), time }))).toEqual([null, null, null]);
  });

  it('huge failures and binary results stay fast', () => {
    const loops = createLoopDetector();
    const start = performance.now();
    loops.observe({ tool: 'Bash', input: { command: 'make' }, result: 'error: '.repeat(2_000_000), error: true, time: 0 });
    loops.observe({ tool: 'shot', input: {}, result: new Uint8Array(3_000_000), time: 1 });
    expect(performance.now() - start).toBeLessThan(1_500);
  });

  it('Claude Agent SDK: image results count; the run’s end starts over', () => {
    const s = alerts();
    const tap = createClaudeAgentTap(s, { agentId: 'c' });
    tap({ type: 'system', subtype: 'init' });
    const shot = (i: number) => {
      tap({ type: 'assistant', message: { content: [{ type: 'tool_use', id: `s${i}`, name: 'screenshot', input: {} }] } });
      tap({ type: 'user', message: { content: [{ type: 'tool_result', tool_use_id: `s${i}`, content: [{ type: 'image', source: { data: `img${i}` } }] }] } });
    };
    [0, 1, 2].forEach(shot);
    expect(s.said).toEqual([]);
    const fail = (i: number) => {
      tap({ type: 'assistant', message: { content: [{ type: 'tool_use', id: `f${i}`, name: 'Bash', input: { command: 'npm test' } }] } });
      tap({ type: 'user', message: { content: [{ type: 'tool_result', tool_use_id: `f${i}`, is_error: true, content: 'FAIL sum.test.ts: expected 3, got 4' }] } });
    };
    fail(0);
    fail(1);
    tap({ type: 'result' });
    fail(2);
    expect(s.said).toEqual([]);
  });

  it('LangChain: a ToolMessage with status error is a failure', () => {
    const s = alerts();
    const cb = createLangChainCallbacks(s, { agentId: 'agent' });
    cb.handleChainStart({}, {}, 'root');
    for (let i = 0; i < 3; i++) {
      cb.handleToolStart({ name: 'deploy' }, `{"try":${i}}`, `t${i}`, 'root');
      cb.handleToolEnd({ content: 'Error: deploy target prod is locked by another run', tool_call_id: `x${i}`, status: 'error' }, `t${i}`);
    }
    expect(s.said).toEqual(['agent:looping:deploy failed the same way 3 times']);
  });

  it('useChat: resubmitting after a frontend tool is the same turn', () => {
    const s = alerts();
    const track = createChatTracker(s, 'chat', { clientTools: ['locate'] });
    const user = { id: 'u1', role: 'user', parts: [] };
    track([], 'ready');
    for (let i = 0; i < 3; i++) {
      const parts = [{ type: 'tool-locate', toolCallId: `c${i}`, state: 'output-error', input: {}, errorText: 'GeolocationError: permission denied by the browser' }];
      track([user], 'submitted');
      track([user, { id: `a${i}`, role: 'assistant', parts }], 'streaming');
      track([user, { id: `a${i}`, role: 'assistant', parts }], 'ready');
    }
    expect(s.said).toEqual(['chat:looping:locate failed the same way 3 times']);
  });
});
