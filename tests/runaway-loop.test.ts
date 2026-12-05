// A coding agent that loops (tool, model call, tool, …) with its output
// suddenly four times higher is a runaway, even though it spends most of its
// time in tools and thinking between calls. Mirrors desktop/core/tests/runaway.rs.
import { describe, it, expect } from 'vitest';
import { AgentStore, type StoreEvent } from '../src/core/store';
import { DEFAULT_ANOMALY_CONFIG } from '../src/anomaly';

describe('a looping, tool-heavy agent', () => {
  it('raises a runaway when its output jumps 4x', () => {
    const store = new AgentStore(
      [{ id: 'a', name: 'Agent', current: { tokensRate: 0, progress: 0, status: 'active' } }],
      { maxHistoryPoints: 10_000 },
      0
    );
    const spikes: string[] = [];
    let collect = false;
    const tick = (now: number) =>
      store.healthTick(now, true, DEFAULT_ANOMALY_CONFIG, (e: StoreEvent) => {
        if (e.kind === 'anomaly' && e.anomaly.kind === 'spike') {
          if (!collect) throw new Error(`runaway while normal: ${e.anomaly.message}`);
          spikes.push(e.anomaly.message);
        }
      });
    // One cycle as Claude Code reports it: a model call's output arrives as a
    // block covering the call, then a tool runs and returns, and the agent
    // thinks before the next call. Ticks every 500 ms throughout.
    const cycle = (t0: number, tokens: number) => {
      store.push('a', { type: 'start', time: t0 }, t0);
      const done = t0 + 1_000;
      store.push('a', { type: 'tokens', count: tokens, since: t0, time: done }, done);
      tick(done);
      store.push('a', { type: 'tool-start', name: 'Edit', time: done + 100 }, done + 100);
      tick(done + 500);
      store.push('a', { type: 'tool-end', name: 'Edit', time: done + 600 }, done + 600);
      tick(done + 1_000);
    };
    let t = 1_000;
    // Two minutes of normal work: ~45 tokens a call, a call every 2 s.
    for (let i = 0; i < 60; i++, t += 2_000) cycle(t, 40 + (i % 5) * 3);
    // Then it loops on one file: the same rhythm, ~4x the output.
    collect = true;
    for (let i = 0; i < 15; i++, t += 2_000) cycle(t, 175 + (i % 4) * 10);
    expect(spikes.length).toBeGreaterThan(0);
  });

  // The pattern Claude Code's telemetry gives: one block per model call, about
  // a second each, with the agent active in between; a Read every 4 s. Then
  // it loops on one file, an Edit every second and ~4x the output.
  it('raises a runaway for output reported in one-second blocks', () => {
    const store = new AgentStore(
      [{ id: 'a', name: 'Agent', current: { tokensRate: 0, progress: 0, status: 'active' } }],
      { maxHistoryPoints: 10_000 },
      0
    );
    const spikes: string[] = [];
    let collect = false;
    const tick = (now: number) =>
      store.healthTick(now, true, DEFAULT_ANOMALY_CONFIG, (e: StoreEvent) => {
        if (e.kind === 'anomaly' && e.anomaly.kind === 'spike') {
          if (!collect) throw new Error(`runaway while normal: ${e.anomaly.message}`);
          spikes.push(e.anomaly.message);
        }
      });
    store.push('a', { type: 'start', time: 0 }, 0);
    for (let s = 0; s < 90; s++) {
      const t = 1_000 + s * 1_000;
      const loop = s >= 60;
      collect = loop;
      const n = loop ? 170 + (s % 5) * 10 : 38 + (s % 5) * 3;
      store.push('a', { type: 'tokens', count: n, since: t - 1_000, time: t }, t);
      if (loop) {
        store.push('a', { type: 'tool-start', name: 'Edit', time: t + 20 }, t + 20);
        store.push('a', { type: 'tool-end', name: 'Edit', time: t + 40 }, t + 40);
      } else if (s % 4 === 0) store.push('a', { type: 'tool-start', name: 'Read', time: t + 20 }, t + 20);
      else if (s % 4 === 1) store.push('a', { type: 'tool-end', name: 'Read', time: t + 20 }, t + 20);
      tick(t + 250);
      tick(t + 750);
    }
    expect(spikes.length).toBeGreaterThan(0);
  });
});
