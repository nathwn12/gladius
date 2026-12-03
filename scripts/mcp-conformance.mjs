#!/usr/bin/env node
// MCP 2026-07-28 stdio gate: zero dependencies, newline-delimited JSON-RPC.
// Usage: node mcp-conformance.mjs --bin <exe>|--node <script>|--cmd-file <json>
//        [--protocol 2026-07-28] [--timeout <ms>] [--json]
// Spec: https://modelcontextprotocol.io/specification/2026-07-28/basic
//       https://modelcontextprotocol.io/specification/2026-07-28/schema
import { spawn } from 'node:child_process';
import { readFileSync } from 'node:fs';
import process from 'node:process';

function parseArgs(argv) {
  const opts = { json: false, timeout: 20000, protocol: '2026-07-28' };
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    if (a === '--json') opts.json = true;
    else if (a === '--protocol') opts.protocol = argv[++i];
    else if (a === '--node') opts.argv = [process.execPath, argv[++i]];
    else if (a === '--bin') opts.argv = [argv[++i]];
    else if (a === '--cmd-file') {
      const raw = JSON.parse(readFileSync(argv[++i], 'utf8'));
      if (!Array.isArray(raw) || !raw.every((x) => typeof x === 'string')) {
        throw new Error('--cmd-file must contain a JSON array of strings');
      }
      opts.argv = raw;
    } else if (a === '--timeout') opts.timeout = Number(argv[++i]);
    else throw new Error('unknown argument: ' + a);
  }
  if (!opts.argv || opts.argv.length === 0) throw new Error('one of --node/--bin/--cmd-file is required');
  return opts;
}

const findings = [];
const note = (code, detail) => findings.push({ code, detail });
const isObject = (v) => v !== null && typeof v === 'object' && !Array.isArray(v);

function rpc(child, state, method, params) {
  const id = ++state.nextId;
  const payload = { jsonrpc: '2.0', id, method };
  if (params !== undefined) payload.params = params;
  return new Promise((resolve) => {
    const timer = setTimeout(() => {
      state.pending.delete(id);
      resolve({ error: { code: 'timeout', message: 'no reply to ' + method } });
    }, state.timeout);
    state.pending.set(id, (msg) => { clearTimeout(timer); resolve(msg); });
    child.stdin.write(JSON.stringify(payload) + '\n');
  });
}

function meta(opts) {
  return {
    'io.modelcontextprotocol/protocolVersion': opts.protocol,
    'io.modelcontextprotocol/clientCapabilities': {},
  };
}

function assertComplete(result, label, hinted) {
  if (result.resultType !== 'complete') note('resulttype', label + ' resultType is ' + JSON.stringify(result.resultType) + ', expected "complete"');
  if (hinted) {
    if (typeof result.ttlMs !== 'number' || result.ttlMs < 0) note('ttl', label + ' ttlMs must be a non-negative number');
    if (result.cacheScope !== 'public' && result.cacheScope !== 'private') note('cache-scope', label + ' cacheScope is ' + JSON.stringify(result.cacheScope));
  }
}

async function main() {
  const opts = parseArgs(process.argv.slice(2));
  const [cmd, ...args] = opts.argv;
  const child = spawn(cmd, args, { stdio: ['pipe', 'pipe', 'pipe'], windowsHide: true });
  const state = { nextId: 0, timeout: opts.timeout, pending: new Map() };
  let buf = '';
  let stderr = '';

  child.stdout.on('data', (d) => {
    buf += d.toString();
    let nl;
    while ((nl = buf.indexOf('\n')) >= 0) {
      const line = buf.slice(0, nl);
      buf = buf.slice(nl + 1);
      if (!line.trim()) continue;
      let msg;
      try { msg = JSON.parse(line); } catch { continue; }
      const resolve = state.pending.get(msg.id);
      if (resolve) { state.pending.delete(msg.id); resolve(msg); }
    }
  });
  child.stderr.on('data', (d) => { stderr += d.toString(); });
  const exited = new Promise((resolve) => child.on('exit', (code) => resolve(code)));

  try {
    const discover = await rpc(child, state, 'server/discover', { _meta: meta(opts) });
    if (discover.error) {
      note('discover-failed', JSON.stringify(discover.error));
      return finish(child, opts, null);
    }
    const result = discover.result || {};
    assertComplete(result, 'server/discover', true);
    if (!Array.isArray(result.supportedVersions) || !result.supportedVersions.includes(opts.protocol)) {
      note('supported-versions', 'supportedVersions must include ' + opts.protocol + ': ' + JSON.stringify(result.supportedVersions));
    }
    const capabilities = result.capabilities || {};
    const advertised = Object.keys(capabilities);

    for (const method of ['initialize', 'ping', 'logging/setLevel']) {
      const removed = await rpc(child, state, method, { _meta: meta(opts) });
      if (removed.error?.code !== -32601) note('removed-method', method + ' must be -32601, got ' + JSON.stringify(removed));
    }

    for (const params of [{ _meta: { 'io.modelcontextprotocol/protocolVersion': opts.protocol } }, { _meta: {} }]) {
      const malformed = await rpc(child, state, 'tools/list', params);
      if (malformed.error?.code !== -32602) note('missing-meta', 'incomplete _meta must be -32602, got ' + JSON.stringify(malformed));
    }

    const tools = await rpc(child, state, 'tools/list', { _meta: meta(opts) });
    assertComplete(tools.result || {}, 'tools/list', true);
    const toolList = (tools.result && tools.result.tools) || [];
    for (const tool of toolList) {
      const schema = tool.inputSchema || {};
      if (schema.type !== 'object') note('tool-schema-root', tool.name + ': root type is ' + JSON.stringify(schema.type) + ', expected "object"');
    }
    const again = await rpc(child, state, 'tools/list', { _meta: meta(opts) });
    const names = (v) => (v.result?.tools || []).map((t) => t.name).join(',');
    if (names(tools) !== names(again)) note('tools-order', 'tools/list order is not deterministic');

    const hasResources = Object.prototype.hasOwnProperty.call(capabilities, 'resources');
    if (hasResources) {
      const list = await rpc(child, state, 'resources/list', { _meta: meta(opts) });
      if (list.error) {
        note('resources-list-missing', 'resources capability advertised but resources/list failed: ' + JSON.stringify(list.error));
      } else {
        assertComplete(list.result || {}, 'resources/list', true);
        if (!Array.isArray(list.result?.resources)) note('resources-list-shape', 'resources/list result has no resources array');
      }
    }

    const extensions = capabilities.extensions || {};
    const hasSkills = Object.prototype.hasOwnProperty.call(extensions, 'io.modelcontextprotocol/skills');
    if (hasSkills) {
      if (!hasResources) note('skills-without-resources', 'skills extension advertised without the resources capability');
      const skills = await rpc(child, state, 'skills/list', { _meta: meta(opts) });
      if (skills.error) {
        note('skills-list-error', JSON.stringify(skills.error));
      } else {
        assertComplete(skills.result || {}, 'skills/list', true);
        const entries = Array.isArray(skills.result?.skills) ? skills.result.skills : null;
        if (!entries) {
          note('skills-list-shape', 'skills/list has no skills array');
        } else {
          for (const s of entries) {
            if (!s.uri || !s.name) note('skills-entry-shape', 'skill entry missing uri or name: ' + JSON.stringify(s).slice(0, 120));
          }
          const first = entries.find((s) => typeof s.uri === 'string');
          if (first) {
            const got = await rpc(child, state, 'skills/get', { uri: first.uri, _meta: meta(opts) });
            if (got.error) note('skills-get-error', first.uri + ': ' + JSON.stringify(got.error));
            else assertComplete(got.result || {}, 'skills/get', true);
            const read = await rpc(child, state, 'resources/read', { uri: first.uri, _meta: meta(opts) });
            if (read.error) note('resources-read-error', first.uri + ': ' + JSON.stringify(read.error));
            else assertComplete(read.result || {}, 'resources/read', true);
          }
        }
      }
    }

    return finish(child, opts, {
      advertised,
      tools: toolList.length,
      skills: hasSkills,
      resources: hasResources,
      supportedVersions: result.supportedVersions,
    });
  } finally {
    child.stdin.end();
    const code = await Promise.race([exited, new Promise((r) => setTimeout(() => r('timeout'), 3000))]);
    try { child.kill(); } catch {}
    if (code === 'timeout') note('did-not-exit', 'server did not exit within 3s of stdin close');
    if (stderr.trim() && findings.length) note('stderr', stderr.trim().split('\n').slice(0, 3).join(' | '));
  }
}

function finish(child, opts, info) {
  if (opts.json) {
    console.log(JSON.stringify({ ok: findings.length === 0, info, findings }, null, 2));
  } else if (findings.length === 0) {
    console.log('mcp-conformance: OK (' + (info ? info.tools + ' tools, versions ' + JSON.stringify(info.supportedVersions) : 'no info') + ')');
  } else {
    console.log('mcp-conformance: ' + findings.length + ' finding(s)');
    for (const f of findings) console.log('  [' + f.code + '] ' + f.detail);
  }
  process.exitCode = findings.length === 0 ? 0 : 1;
}

main().catch((e) => {
  console.log('mcp-conformance: usage error: ' + (e && e.message ? e.message : e));
  process.exitCode = 2;
});
