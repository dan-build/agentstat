// src/loops.ts — `@dan-build/agentstat/loops`
//
// Going in circles: an agent repeating itself with nothing to show for it.
// The same detector the AgentStat service runs for coding agents (desktop
// `loops.rs`), checked against it on shared cases (`fixtures/loops`).
// Framework-free and server-safe.
//
// Built from finished tool calls (their input and result), not from rates.
// Four patterns, each within `WINDOW_MS` and until `reset()` (a new turn):
//
// - The same failure: a tool fails with the same error 3 times, however the
//   agent varied the call in between (`npm install`, `npm install --force`,
//   … all with the same 404).
// - The same call, nothing new: the same call gets the same result for the
//   3rd time, and every call since the last one repeated an earlier call and
//   its result too: the agent is cycling.
// - Back and forth: the same edit made and undone, 3 edits in all.
// - Searching in vain: 6 searches in a row that found nothing, with no edit
//   between them.
//
// Waiting isn't looping: a shell command that sleeps or watches never counts
// as cycling, and its failure only after one more repeat. Results are
// compared with timestamps, random ids and durations blanked. Only hashes
// are kept, never the calls' text.

/** Repeats within this long count together. */
export const LOOP_WINDOW_MS = 600_000;
const REPEATS = 3;
const EMPTY_SEARCHES = 6;
/** A failure's output must be at least this long (UTF-8 bytes) to identify it alone. */
const MIN_FAILURE_LEN = 24;
/** Calls remembered (a busy turn can't grow it without bound). */
const MAX_CALLS = 400;
/** The told-key for searching in vain (hashes are never negative). */
const EMPTY_KEY = -1;

/** A finished tool call. */
export type ToolCall = {
  /** The tool's name (`Bash`, `searchDocs`, …). Calls without one are ignored. */
  tool: string;
  /** Its arguments, as the model sent them. */
  input?: unknown;
  /** What it returned (or its error text). */
  result?: unknown;
  /** It failed. */
  error?: boolean;
  /** When it finished, in ms (default `Date.now()`); use one clock throughout. */
  time?: number;
};

export interface LoopDetector {
  /**
   * Report a finished tool call. Returns a short plain-text message when it
   * closes a loop ("npm test failed the same way 3 times"), once per loop;
   * otherwise null.
   */
  observe(call: ToolCall): string | null;
  /** A new turn: the person stepped in, so what came before doesn't count. */
  reset(): void;
}

type Call = { time: number; key: number; failure: number | null; novel: boolean; change: number | null };

/**
 * Watch one agent's tool calls for loops. Feed it every finished call; call
 * `reset()` when a new turn starts.
 *
 * ```ts
 * const loops = createLoopDetector();
 * const message = loops.observe({ tool: 'runTests', input, result, error: true });
 * if (message) stream.attention('coder', { reason: 'looping', message });
 * ```
 */
export function createLoopDetector(): LoopDetector {
  let calls: Call[] = [];
  let told: [number, number][] = [];
  let empty = 0;
  return {
    reset() {
      calls = [];
      told = [];
      empty = 0;
    },
    observe(call) {
      const tool = call && typeof call.tool === 'string' ? call.tool : '';
      if (!tool) return null;
      const input = call.input;
      const result = call.result;
      const error = call.error === true;
      const now = typeof call.time === 'number' && Number.isFinite(call.time) ? call.time : Date.now();
      const waiting = waits(tool, input);
      calls = calls.filter((c) => now - c.time <= LOOP_WINDOW_MS);
      while (calls.length >= MAX_CALLS) calls.shift();
      told = told.filter(([, t]) => now - t <= LOOP_WINDOW_MS);

      const h = new Hasher().add(tool);
      hashValue(input, h, true);
      hashValue(result, h, false);
      const key = h.add(error ? 'E' : 'o').done();
      const change = changeOf(tool, input);
      const failure = error ? failureOf(tool, input, result) ?? key : null;

      // Searching in vain: an edit or a search that found something starts over.
      const found = searchFound(tool, input, result);
      if (found === false) empty++;
      else if (found === true || change !== null || EDIT_TOOLS.has(tool)) empty = 0;

      const before: number[] = [];
      calls.forEach((c, i) => c.key === key && before.push(i));
      const novel = before.length === 0;
      const repeats = before.length + 1;
      const failures = failure === null ? 0 : calls.filter((c) => c.failure === failure).length + 1;
      const last = before[before.length - 1];
      const cycling = last !== undefined && calls.slice(last + 1).every((c) => !c.novel);
      const flips = change === null ? 0 : calls.filter((c) => c.change === change).length + 1;
      calls.push({ time: now, key, failure, novel, change });

      const what = target(tool, input);
      let loopKey: number;
      let message: string;
      if (change !== null && flips >= REPEATS) {
        const file = str(get(input, 'file_path')) ?? str(get(input, 'path')) ?? '';
        loopKey = change;
        message = `made and undid the same edit in ${fileName(file)} ${flips} times`;
      } else if (failure !== null && failures >= REPEATS + (waiting ? 1 : 0)) {
        loopKey = failure;
        message = `${what} failed the same way ${failures} times`;
      } else if (repeats >= REPEATS && cycling && !waiting) {
        loopKey = key;
        message = `repeated ${what} ${repeats} times, same result each time`;
      } else if (empty >= EMPTY_SEARCHES) {
        loopKey = EMPTY_KEY;
        message = `searched ${empty} times in a row and found nothing`;
      } else {
        return null;
      }
      if (told.some(([k]) => k === loopKey)) return null;
      told.push([loopKey, now]);
      return message;
    },
  };
}

/**
 * Where loop alerts go: an `AgentStream`, or anything with its `attention`.
 * @internal Shared by the adapters.
 */
export function loopWatch(
  sink: { attention?(agentId: string, a: { reason: 'looping'; message: string }): void },
  on = true
) {
  const by = new Map<string, LoopDetector>();
  return {
    call(agentId: string, call: ToolCall) {
      if (!on || !sink.attention) return;
      let d = by.get(agentId);
      if (!d) by.set(agentId, (d = createLoopDetector()));
      const message = d.observe(call);
      if (message) sink.attention(agentId, { reason: 'looping', message });
    },
    reset(agentId?: string) {
      if (agentId === undefined) by.clear();
      else by.get(agentId)?.reset();
    },
  };
}

// ── What a call is ────────────────────────────────────────────────────────

const EDIT_TOOLS = new Set(['Write', 'Edit', 'MultiEdit', 'NotebookEdit']);
const SHELL_TOOLS = new Set(['Bash', 'bash', 'shell', 'exec_command', 'local_shell', 'run_shell_command']);
const shell = (tool: string) => SHELL_TOOLS.has(tool);

const isObj = (v: unknown): v is Record<string, unknown> => typeof v === 'object' && v !== null && !Array.isArray(v);
const get = (v: unknown, k: string): unknown => (isObj(v) ? v[k] : undefined);
const str = (v: unknown): string | undefined => (typeof v === 'string' ? v : undefined);

/** The command of a shell call (Codex sends it as a list of words). */
function command(input: unknown): string {
  const c = get(input, 'command') ?? get(input, 'cmd');
  if (typeof c === 'string') return c;
  if (Array.isArray(c)) return c.filter((w): w is string => typeof w === 'string').join(' ');
  return '';
}

/** A shell command that waits on purpose (sleep, watch, a polling loop). */
function waits(tool: string, input: unknown): boolean {
  if (!shell(tool)) return false;
  const c = command(input);
  return ['sleep ', 'watch ', 'until ', 'while ', '--watch', ' wait'].some((w) => c.includes(w));
}

const utf8Length = (s: string) => {
  let n = 0;
  for (let i = 0; i < s.length; i++) {
    const c = s.charCodeAt(i);
    if (c < 0x80) n += 1;
    else if (c < 0x800) n += 2;
    else if (c >= 0xd800 && c <= 0xdbff) {
      n += 4;
      i++;
    } else n += 3;
  }
  return n;
};

/** A failure by its error alone, when the error says enough to tell it apart. */
function failureOf(tool: string, input: unknown, result: unknown): number | null {
  let text: string;
  if (typeof result === 'string') text = result;
  else if (isObj(result)) {
    text = ['stdout', 'stderr', 'error', 'content', 'output', 'llmContent', 'errorText', 'message']
      .map((k) => result[k])
      .filter((v): v is string => typeof v === 'string')
      .join('\n');
  } else return null;
  text = withoutDurations(clip(text.trim()));
  if (utf8Length(text) < MIN_FAILURE_LEN) return null;
  // A shell command's arguments are what a looping agent varies; a file
  // tool's failure is about its file.
  const h = new Hasher();
  if (shell(tool)) h.add('shell');
  else {
    h.add(tool);
    const file = get(input, 'file_path') ?? get(input, 'path');
    hashValue(file, h, true);
  }
  return h.add(text).done();
}

const SEARCH_TOOLS = new Set(['Grep', 'Glob', 'search_file_content', 'glob']);
const SHELL_SEARCHES = new Set(['grep', 'rg', 'ag', 'find', 'fd', 'ack']);
/** Your own tools that look things up, by name (`searchDocs`, `web_search`, `lookupOrder`). */
const LOOKUP = /search|grep|glob|find|lookup|retriev/i;
/** …unless the name says it changes something (`find_and_replace`, `upsert_search_index`). */
const WRITES = /replace|insert|update|upsert|delete|remove|create|write|set|add|save|index/i;

/** For a search: whether it found anything (null: not a search, or can't tell). */
function searchFound(tool: string, input: unknown, r: unknown): boolean | null {
  const text = (v: unknown) => (typeof v === 'string' ? v.trim() : null);
  if (SEARCH_TOOLS.has(tool)) {
    // Found if any count says so (Grep's content mode reports `numFiles: 0`
    // with matching lines in `content`).
    const n = (v: unknown) => (typeof v === 'number' && Number.isInteger(v) && v >= 0 ? v : null);
    const files = get(r, 'filenames');
    const content = text(get(r, 'content'));
    const counts = [
      n(get(r, 'numFiles')),
      n(get(r, 'numLines')),
      n(get(r, 'numMatches')),
      Array.isArray(files) ? files.length : null,
      content === null ? null : content.length,
    ];
    if (counts.some((c) => c !== null)) return counts.some((c) => c !== null && c > 0);
    // Gemini CLI says it in words.
    const said = text(get(r, 'llmContent')) ?? text(r);
    if (said === null) return null;
    return said !== '' && !said.startsWith('No ') && !said.startsWith('Found 0');
  }
  if (shell(tool)) {
    const c = command(input);
    const head = commandHead(c);
    const program = head.split(' ')[0];
    const searching =
      SHELL_SEARCHES.has(program) || head === 'git grep' || (head.startsWith('git log') && c.includes(' -S'));
    if (!searching) return null;
    return (text(get(r, 'stdout')) ?? text(r) ?? '') !== '';
  }
  // Your own lookup tools: an empty list or empty text is nothing found.
  if (!LOOKUP.test(tool) || WRITES.test(tool) || EDIT_TOOLS.has(tool)) return null;
  if (Array.isArray(r)) return r.length > 0;
  if (typeof r === 'string') return r.trim() !== '';
  for (const k of ['results', 'items', 'matches', 'hits', 'documents', 'rows', 'data']) {
    const v = get(r, k);
    if (Array.isArray(v)) return v.length > 0;
  }
  for (const k of ['count', 'total', 'totalCount', 'numResults']) {
    const v = get(r, k);
    if (typeof v === 'number') return v > 0;
  }
  return null;
}

/** An edit's change, the same whichever way round it was made. */
function changeOf(tool: string, input: unknown): number | null {
  if (!['Edit', 'MultiEdit', 'str_replace', 'replace'].includes(tool)) return null;
  const file = str(get(input, 'file_path')) ?? str(get(input, 'path'));
  const old = str(get(input, 'old_string'));
  const neu = str(get(input, 'new_string'));
  if (file === undefined || old === undefined || neu === undefined || old === neu) return null;
  const [a, b] = old < neu ? [old, neu] : [neu, old];
  return new Hasher().add(file).add(a).add(b).done();
}

/** What the call was about, for the message: "npm test", "app.ts", "Grep". */
function target(tool: string, input: unknown): string {
  const file = str(get(input, 'file_path')) ?? str(get(input, 'path'));
  const c = command(input);
  if (c) return commandHead(c);
  if (file !== undefined) {
    const name = fileName(file);
    return tool === 'Read' || tool === 'read_file' ? name : `${tool} on ${name}`;
  }
  return take(tool, 48);
}

const take = (s: string, n: number) => Array.from(s).slice(0, n).join('');

/** A path's last part, short enough for a notification. */
function fileName(f: string): string {
  const parts = f.split('/').filter((p) => p !== '' && p !== '.');
  const last = parts[parts.length - 1];
  return take(last === undefined || last === '..' ? f : last, 48);
}

/**
 * Programs whose next word is a subcommand worth naming ("npm test",
 * "git push"). For any other program only its name is shown: its next word
 * could be a password, a token or a path.
 */
const SUBCOMMANDS = new Set([
  'npm', 'npx', 'pnpm', 'yarn', 'bun', 'bunx', 'deno', 'cargo', 'go', 'git', 'gh', 'docker', 'docker-compose',
  'podman', 'kubectl', 'helm', 'terraform', 'tofu', 'make', 'pip', 'pip3', 'poetry', 'uv', 'pipenv', 'conda',
  'mvn', 'gradle', 'gradlew', 'dotnet', 'swift', 'bundle', 'rails', 'rake', 'mix', 'flutter', 'dart', 'composer',
  'brew', 'alembic', 'flyway',
]);

/** Splits outside quotes at any of `seps`. */
function splitUnquoted(s: string, seps: string[]): string[] {
  const parts: string[] = [];
  let start = 0;
  let quote: string | null = null;
  let i = 0;
  while (i < s.length) {
    const ch = s[i];
    if (quote !== null) {
      if (ch === quote) quote = null;
    } else if (ch === "'" || ch === '"' || ch === '`') quote = ch;
    else {
      const sep = seps.find((x) => s.startsWith(x, i));
      if (sep !== undefined) {
        parts.push(s.slice(start, i));
        i += sep.length;
        start = i;
        continue;
      }
    }
    i++;
  }
  parts.push(s.slice(start));
  return parts;
}

const plain = (w: string, n: number) => /^[A-Za-z0-9][A-Za-z0-9._+\-:]*$/.test(w) && w.length <= n;

/**
 * A command's program, and for well-known tools its subcommand ("npm test",
 * "cargo build"), never its arguments: they can hold paths, tokens or secrets.
 */
export function commandHead(c: string): string {
  const skip = (p: string) =>
    p === '' ||
    ['cd', 'true', 'done', 'fi', 'esac', '}', '{'].includes(p) ||
    ['cd ', 'sleep ', 'for ', 'while ', 'if ', 'export ', 'set '].some((k) => p.startsWith(k));
  // The step that decides the result: the last in a chain (`rm -rf x && npm
  // install`), the first in a pipe (`npm test | tail`). Only the first line:
  // the rest is a heredoc's text or a script.
  const line = c.split('\n')[0].replace(/\r$/, '');
  const steps = splitUnquoted(line, ['&&', '||', ';'])
    .map((p) => splitUnquoted(p, ['|'])[0].trim())
    .map((p) => {
      for (const k of ['do ', 'then ', 'else ']) if (p.startsWith(k)) p = p.slice(k.length);
      return p.trim();
    });
  const part = [...steps].reverse().find((p) => !skip(p)) ?? '';
  const words = splitUnquoted(part, [' ', '\t']).filter((w) => w !== '');
  // Leading VAR=value assignments aren't the program.
  const assignment = (w: string) => /^[A-Za-z0-9_]+=/.test(w);
  let at = 0;
  while (at < words.length && assignment(words[at])) at++;
  const first = words[at++];
  if (first === undefined) return 'a command';
  const program = first.slice(first.lastIndexOf('/') + 1);
  if (!plain(program, 32)) return 'a command';
  // `bash -lc "npm test"` (how Codex runs commands): name what it runs.
  const next = words[at++];
  if (['bash', 'sh', 'zsh'].includes(program) && ['-c', '-lc', '-ic', '-lic'].includes(next ?? '')) {
    const script = words[at];
    if (script !== undefined) return commandHead(script.replace(/^["']+|["']+$/g, ''));
  }
  return next !== undefined && SUBCOMMANDS.has(program) && plain(next, 24) ? `${program} ${next}` : program;
}

// ── Hashing ───────────────────────────────────────────────────────────────

/** A 53-bit string hash, fed piece by piece. */
class Hasher {
  private a = 0xdeadbeef;
  private b = 0x41c6ce57;
  add(s: string): this {
    let { a, b } = this;
    for (let i = 0; i < s.length; i++) {
      const c = s.charCodeAt(i);
      a = Math.imul(a ^ c, 2654435761);
      b = Math.imul(b ^ c, 1597334677);
    }
    // A separator, so "ab" + "c" differs from "a" + "bc".
    this.a = Math.imul(a ^ 0x1f, 2654435761);
    this.b = Math.imul(b ^ 0x1e, 1597334677);
    return this;
  }
  done(): number {
    let { a, b } = this;
    a = Math.imul(a ^ (a >>> 16), 2246822507);
    a ^= Math.imul(b ^ (b >>> 13), 3266489909);
    b = Math.imul(b ^ (b >>> 16), 2246822507);
    b ^= Math.imul(a ^ (a >>> 13), 3266489909);
    return 4294967296 * (2097151 & b) + (a >>> 0);
  }
}

const INPUT_SKIP = new Set(['description', 'timeout', 'run_in_background']);
const RESULT_SKIP = new Set(['durationMs', 'duration_ms', 'durationSeconds', 'timestamp', 'totalDurationMs', 'interrupted']);
/** Past this much, the rest of a value isn't looked at (it can't grow the work without bound). */
const MAX_NODES = 20_000;
const MAX_TEXT = 200_000;

/** Long text by its start and end (where output differs: a log's tail, an error's head), and its length. */
const clip = (s: string) =>
  s.length > MAX_TEXT ? `${s.slice(0, MAX_TEXT / 2)}…${s.length}…${s.slice(-MAX_TEXT / 2)}` : s;

/**
 * Hashes JSON-like values with object keys in order, leaving out what
 * differs between identical calls: a shell call's description and timeout, a
 * result's timings, and durations written into text. Cycles and anything
 * past a size limit are cut off.
 */
function hashValue(v: unknown, h: Hasher, input: boolean): void {
  let nodes = 0;
  const seen = new Set<object>();
  const walk = (x: unknown, depth: number) => {
    if (++nodes > MAX_NODES || depth > 32) return void h.add('…');
    if (x === null || x === undefined) return void h.add('n');
    if (typeof x === 'string') {
      const s = clip(x);
      return void h.add('s').add(input ? s : withoutDurations(s));
    }
    if (typeof x !== 'object') return void h.add(typeof x).add(String(x));
    if (seen.has(x)) return void h.add('cycle');
    seen.add(x);
    if (x instanceof Error) h.add('err').add(x.message);
    else if (x instanceof Date) h.add('date').add(String(x.getTime()));
    else if (ArrayBuffer.isView(x) || x instanceof ArrayBuffer) {
      // Binary data (an image, a file): its size and a sample, not every byte.
      const b = x instanceof ArrayBuffer ? new Uint8Array(x) : new Uint8Array(x.buffer, x.byteOffset, x.byteLength);
      const step = Math.max(1, Math.floor(b.length / 4096));
      let sample = '';
      for (let i = 0; i < b.length; i += step) sample += String.fromCharCode(b[i]);
      h.add('bin').add(String(b.length)).add(sample);
    } else if (x instanceof Map) {
      for (const [k, y] of x) {
        walk(k, depth + 1);
        walk(y, depth + 1);
      }
      h.add('map');
    } else if (x instanceof Set) {
      for (const y of x) walk(y, depth + 1);
      h.add('set');
    } else if (typeof (x as { toJSON?: unknown }).toJSON === 'function') {
      let j: unknown;
      try {
        j = (x as { toJSON(): unknown }).toJSON();
      } catch {
        j = undefined;
      }
      if (j !== x) walk(j, depth + 1);
    } else if (Array.isArray(x)) {
      // The length counts even past the limit, so a longer list is a different one.
      h.add(`[${x.length}`);
      for (const y of x) {
        if (nodes > MAX_NODES) break;
        walk(y, depth + 1);
      }
      h.add(']');
    } else {
      const skip = input ? INPUT_SKIP : RESULT_SKIP;
      let keys = Object.keys(x);
      h.add(`{${keys.length}`);
      // Sorted, so key order doesn't matter; a huge object only by its first keys.
      keys = keys.length > MAX_NODES ? keys.slice(0, MAX_NODES) : keys.sort();
      for (const k of keys) {
        if (nodes > MAX_NODES) break;
        if (skip.has(k)) continue;
        h.add(k);
        walk((x as Record<string, unknown>)[k], depth + 1);
      }
      h.add('}');
    }
    seen.delete(x);
  };
  walk(v, 0);
}

// ── Blanking what changes between identical results ───────────────────────

const isDigit = (c: number) => c >= 48 && c <= 57;
const isAlnum = (c: number) => isDigit(c) || (c >= 65 && c <= 90) || (c >= 97 && c <= 122);
const isHex = (c: number) => isDigit(c) || (c >= 65 && c <= 70) || (c >= 97 && c <= 102);

/**
 * Text with timestamps ("2026-12-06T10_17_37_564Z", "10:17:37"), random ids
 * ("req_3bb81e3c29b6") and durations ("2.31s", "120 ms", "1.5 min") blanked
 * to `#`.
 */
export function withoutDurations(s: string): string {
  return withoutUnits(withoutTimes(s));
}

/** Blanks dates with an optional time, clock times and random ids. Linear. */
function withoutTimes(s: string): string {
  const n = s.length;
  const code = (i: number) => (i < n ? s.charCodeAt(i) : -1);
  const digits = (i: number, k: number) => {
    if (i + k > n) return false;
    for (let j = i; j < i + k; j++) if (!isDigit(s.charCodeAt(j))) return false;
    return true;
  };
  const sep = (i: number, set: string) => i < n && set.includes(s[i]);
  // A clock time at i ("10:17:37", "10_17_37", with fractions): its length.
  const clock = (i: number) => {
    if (!(digits(i, 2) && sep(i + 2, ':_') && digits(i + 3, 2) && sep(i + 5, ':_') && digits(i + 6, 2))) return 0;
    let j = i + 8;
    if (sep(j, '._') && digits(j + 1, 1)) {
      j++;
      while (digits(j, 1)) j++;
    }
    return j - i;
  };
  let out = '';
  let i = 0;
  while (i < n) {
    const boundary = i === 0 || !isAlnum(s.charCodeAt(i - 1));
    if (boundary && digits(i, 4) && sep(i + 4, '-') && digits(i + 5, 2) && sep(i + 7, '-') && digits(i + 8, 2)) {
      let j = i + 10;
      if (sep(j, 'T ')) {
        const c = clock(j + 1);
        if (c) {
          j += 1 + c;
          if (sep(j, 'Z')) j++;
        }
      }
      out += '#';
      i = j;
      continue;
    }
    if (boundary) {
      const c = clock(i);
      if (c) {
        out += '#';
        i += c;
        continue;
      }
    }
    // A random id (a request id, an operation id, a uuid): hex of 8 or more
    // with both digits and letters. A run that isn't one is copied whole, so
    // this stays linear; ids are short, so at most 80 characters are looked at.
    if (boundary && isHex(s.charCodeAt(i))) {
      let k = 0;
      while (k < 80 && (isHex(code(i + k)) || code(i + k) === 45)) k++;
      let hex = 0;
      let digit = false;
      let alpha = false;
      for (let j = i; j < i + k; j++) {
        const c = s.charCodeAt(j);
        if (isHex(c)) hex++;
        if (isDigit(c)) digit = true;
        else if (c !== 45) alpha = true;
      }
      const ends = i + k >= n || !isAlnum(s.charCodeAt(i + k));
      if (ends && k < 80 && hex >= 8 && digit && alpha) {
        out += '#';
        i += k;
        continue;
      }
      // Not an id: copy the run up to its last digit-free stretch, so a date
      // or clock time starting inside it is still seen.
      let stop = k;
      for (let m = 1; m < k; m++) {
        if (s.charCodeAt(i + m - 1) === 45 && isDigit(s.charCodeAt(i + m))) {
          stop = m;
          break;
        }
      }
      out += s.slice(i, i + stop);
      i += stop;
      continue;
    }
    out += s[i];
    i++;
  }
  return out;
}

const UNITS = ['seconds', 'secs', 'sec', 'min', 'ms', 's', 'm'];

/** Blanks durations. */
function withoutUnits(s: string): string {
  const n = s.length;
  let out = '';
  let i = 0;
  while (i < n) {
    const c = s.charCodeAt(i);
    if (isDigit(c) && (i === 0 || (!isAlnum(s.charCodeAt(i - 1)) && s.charCodeAt(i - 1) !== 46))) {
      let j = i;
      while (j < n && (isDigit(s.charCodeAt(j)) || s.charCodeAt(j) === 46)) j++;
      const k = j < n && s[j] === ' ' ? j + 1 : j;
      const unit = UNITS.find((u) => s.startsWith(u, k) && (k + u.length >= n || !isAlnum(s.charCodeAt(k + u.length))));
      if (unit !== undefined) {
        out += '#';
        i = k + unit.length;
        continue;
      }
      out += s.slice(i, j);
      i = j;
      continue;
    }
    out += s[i];
    i++;
  }
  return out;
}
