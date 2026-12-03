#!/usr/bin/env node
// Real stdio MCP fixture for the root-combinator gate test: one tool whose
// inputSchema root is type object plus a legal oneOf composition keyword.
import readline from 'node:readline';

const result = (id, value) => process.stdout.write(JSON.stringify({ jsonrpc: '2.0', id, result: value }) + '\n');
const error = (id, code, message) => process.stdout.write(JSON.stringify({ jsonrpc: '2.0', id, error: { code, message } }) + '\n');
const complete = (value) => ({ ...value, resultType: 'complete', ttlMs: 0, cacheScope: 'private' });
const meta = { 'io.modelcontextprotocol/serverInfo': { name: 'fixture', version: '1.0.0' } };

const tools = [{
  name: 'fixture',
  title: 'Fixture',
  inputSchema: { type: 'object', oneOf: [{ properties: { a: { type: 'string' } } }, { properties: { b: { type: 'number' } } }] },
  outputSchema: { type: 'object', properties: { ok: { type: 'boolean' } }, required: ['ok'], additionalProperties: false },
}];

for await (const line of readline.createInterface({ input: process.stdin })) {
  let msg;
  try { msg = JSON.parse(line); } catch { continue; }
  if (msg.id === undefined) continue;
  const p = msg.params || {};
  const m = p._meta;
  // A declared but incomplete _meta is malformed; an absent _meta models an
  // earlier-protocol caller so the old gate can reach tools/list and be
  // falsified on its root-combinator rule.
  if (m !== undefined && (typeof m['io.modelcontextprotocol/protocolVersion'] !== 'string' ||
      typeof m['io.modelcontextprotocol/clientCapabilities'] !== 'object')) {
    error(msg.id, -32602, 'missing required _meta fields');
    continue;
  }
  const version = m?.['io.modelcontextprotocol/protocolVersion'];
  if (version !== undefined && version !== '2026-07-28') {
    error(msg.id, -32022, 'unsupported protocol version');
    continue;
  }
  switch (msg.method) {
    case 'server/discover':
      result(msg.id, complete({ supportedVersions: ['2026-07-28'], capabilities: { tools: {}, resources: {} }, instructions: 'fixture', _meta: meta }));
      break;
    case 'tools/list':
      result(msg.id, complete({ tools, _meta: meta }));
      break;
    case 'resources/list':
      result(msg.id, complete({ resources: [], _meta: meta }));
      break;
    case 'resources/read':
      error(msg.id, -32602, 'no such resource');
      break;
    default:
      error(msg.id, -32601, 'method not found');
  }
}
