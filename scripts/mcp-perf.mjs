#!/usr/bin/env node
// Same-harness perf probe for the MCP stdio entry point. Never imports server code.
// Usage: node scripts/mcp-perf.mjs --bin target/debug/gladius.exe --iterations 30 --out <file.json>
import { spawn } from 'node:child_process';
import { writeFileSync } from 'node:fs';
import { performance } from 'node:perf_hooks';

function parseArgs(argv) {
  const o = { iterations: 30, out: null, timeout: 10000 };
  for (let i = 0; i < argv.length; i++) {
    if (argv[i] === '--bin') o.bin = argv[++i];
    else if (argv[i] === '--iterations') o.iterations = Number(argv[++i]);
    else if (argv[i] === '--out') o.out = argv[++i];
    else if (argv[i] === '--timeout') o.timeout = Number(argv[++i]);
    else throw new Error('unknown arg ' + argv[i]);
  }
  if (!o.bin || !o.out) throw new Error('--bin and --out required');
  return o;
}

const META = {
  'io.modelcontextprotocol/protocolVersion': '2026-07-28',
  'io.modelcontextprotocol/clientCapabilities': {},
};

function one(bin, timeout) {
  return new Promise((resolve, reject) => {
    const t0 = performance.now();
    const child = spawn(bin, ['mcp'], { stdio: ['pipe', 'pipe', 'pipe'], windowsHide: true });
    const pending = new Map();
    let nextId = 1;
    let buf = '';
    let stderr = '';
    const timer = setTimeout(() => fail('timeout'), timeout);
    function fail(msg) {
      clearTimeout(timer);
      try { child.kill(); } catch {}
      reject(new Error(msg + '; stderr=' + stderr.slice(0, 300)));
    }
    function request(method, params) {
      const id = nextId++;
      const started = performance.now();
      return new Promise((res, rej) => {
        pending.set(id, { res, rej, started });
        child.stdin.write(JSON.stringify({ jsonrpc: '2.0', id, method, params }) + '\n');
      });
    }
    child.stdout.on('data', (d) => {
      buf += d.toString();
      let nl;
      while ((nl = buf.indexOf('\n')) >= 0) {
        const line = buf.slice(0, nl);
        buf = buf.slice(nl + 1);
        if (!line.trim()) continue;
        let msg;
        try { msg = JSON.parse(line); } catch { continue; }
        const p = pending.get(msg.id);
        if (p) {
          pending.delete(msg.id);
          if (msg.error) p.rej(new Error(methodError(msg)));
          else p.res({ wallMs: performance.now() - p.started, msg });
        }
      }
    });
    function methodError(msg) { return 'protocol error ' + JSON.stringify(msg.error); }
    child.stderr.on('data', (d) => { stderr += d.toString(); });
    child.on('error', (e) => fail('spawn error ' + e.message));

    (async () => {
      try {
        const cold = await request('tools/list', { _meta: META });
        const coldMs = performance.now() - t0;
        const cached = await request('tools/list', { _meta: META });
        const call = await request('tools/call', {
          name: 'close', arguments: {}, _meta: META,
        });
        if (!Array.isArray(cold.msg.result?.tools)) throw new Error('tools/list shape');
        if (cached.msg.result?.tools?.length !== cold.msg.result.tools.length) throw new Error('cached list differs');
        clearTimeout(timer);
        child.stdin.end();
        await new Promise((res) => {
          const k = setTimeout(() => { try { child.kill(); } catch {} res(); }, 3000);
          child.on('exit', () => { clearTimeout(k); res(); });
        });
        resolve({ coldMs, cachedMs: cached.wallMs, callMs: call.wallMs });
      } catch (e) {
        fail(e.message);
      }
    })();
  });
}

function pctl(a, p) {
  const s = [...a].sort((x, y) => x - y);
  const rank = (s.length - 1) * p;
  const lo = Math.floor(rank), hi = Math.ceil(rank);
  return s[lo] + (s[hi] - s[lo]) * (rank - lo);
}
function stats(a) {
  return {
    n: a.length,
    p50: Number(pctl(a, 0.5).toFixed(3)),
    p95: Number(pctl(a, 0.95).toFixed(3)),
    min: Number(Math.min(...a).toFixed(3)),
    max: Number(Math.max(...a).toFixed(3)),
    mean: Number((a.reduce((s, x) => s + x, 0) / a.length).toFixed(3)),
  };
}

const o = parseArgs(process.argv.slice(2));
const rows = [];
for (let i = 0; i < o.iterations; i++) rows.push(await one(o.bin, o.timeout));
const out = {
  bin: o.bin,
  iterations: o.iterations,
  clock: 'performance.now (monotonic)',
  percentile: 'linear interpolation on sorted samples',
  workloads: {
    cold_spawn_to_first_tools_list: stats(rows.map((r) => r.coldMs)),
    cached_tools_list: stats(rows.map((r) => r.cachedMs)),
    cheap_side_effect_free_tool_call_close: stats(rows.map((r) => r.callMs)),
  },
  raw: rows,
};
writeFileSync(o.out, JSON.stringify(out, null, 2) + '\n');
console.log(JSON.stringify(out.workloads, null, 2));
