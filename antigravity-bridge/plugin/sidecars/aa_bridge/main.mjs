/**
 * Agents Anywhere Bridge — Antigravity sidecar.
 *
 * Runs inside the official Antigravity plugin framework. The desktop injects
 * ANTIGRAVITY_LS_ADDRESS / ANTIGRAVITY_CSRF_TOKEN / ANTIGRAVITY_AGENTAPI_EXE;
 * every task is executed by the unmodified Antigravity runtime via its own
 * `agentapi` interface. This plugin never touches OAuth tokens and never
 * calls model APIs directly (Antigravity ToS, 2026-12-01 revision).
 *
 * It publishes a loopback-only discovery file so the local AA adapter can
 * find this sidecar's SDK HTTP server:
 *   ~/.agents-anywhere/antigravity-bridge.json
 *   { "url": "http://127.0.0.1:<port>", "token": "<sidecar ui token>", "pid": ... }
 *
 * Read path: the official runtime writes per-conversation transcripts to
 * <appData>/brain/<conv>/.system_generated/logs/transcript.jsonl (the same
 * file the builtin Swarm sidecar reads). We only tail those files.
 */

import { existsSync, readFileSync, readdirSync, statSync, mkdirSync, writeFileSync, renameSync, unlinkSync } from 'node:fs';
import { createHash } from 'node:crypto';
import { homedir } from 'node:os';
import { join } from 'node:path';
import { SidecarApp } from 'sidecar_sdk';
import { projectForWorkspace, summaryIndex } from './summaries.mjs';

const DISCOVERY_DIR = join(homedir(), '.agents-anywhere');
const DISCOVERY_PATH = join(DISCOVERY_DIR, 'antigravity-bridge.json');
const APP_DATA = process.env.ANTIGRAVITY_APP_DATA_DIR
  || join(homedir(), '.gemini', 'antigravity');

const app = new SidecarApp();

// -- official agentapi wrappers (SDK uses execFileSync; keep prompts short-lived)

function newConversation(message, opts = {}) {
  return app.startConversation(message, opts);
}

function sendMessage(conversationId, message) {
  return app.sendMessage(conversationId, message);
}

function metadata(conversationId) {
  return app.getConversationMetadata(conversationId);
}

// -- transcript read path (official runtime output, read-only)

function transcriptPath(conv) {
  return join(APP_DATA, 'brain', conv, '.system_generated', 'logs', 'transcript.jsonl');
}

function listConversations() {
  const brain = join(APP_DATA, 'brain');
  if (!existsSync(brain)) return [];
  const out = [];
  for (const name of readdirSync(brain)) {
    const p = transcriptPath(name);
    try {
      const st = statSync(p);
      out.push({ conversationId: name, mtimeMs: st.mtimeMs, size: st.size });
    } catch { /* no transcript yet */ }
  }
  out.sort((a, b) => b.mtimeMs - a.mtimeMs);
  return out;
}

/**
 * A transcript step can be appended once while RUNNING and rewritten when it
 * finishes. Revision lets the adapter re-read the tail and emit only changes.
 */
function stepRevision(step) {
  return createHash('sha1').update(JSON.stringify([
    step.step_index, step.status, step.content, step.thinking,
    step.tool_calls, step.truncated_fields,
  ])).digest('hex');
}

/** Read the latest state of transcript steps with step_index > after. */
function readSteps(conv, after = -1, limit = 500) {
  const p = transcriptPath(conv);
  if (!existsSync(p)) return { steps: [], last: after };
  const text = readFileSync(p, 'utf-8');
  // A later line for the same step_index replaces an earlier RUNNING snapshot.
  const byIndex = new Map();
  for (const line of text.split('\n')) {
    if (!line.trim()) continue;
    let s;
    try { s = JSON.parse(line); } catch { continue; }
    const idx = Number(s.step_index);
    if (!Number.isFinite(idx)) continue;
    byIndex.set(idx, { ...s, _aa_revision: stepRevision(s) });
  }
  const steps = [...byIndex.values()].filter(s => s.step_index > after)
    .sort((a, b) => a.step_index - b.step_index).slice(0, limit);
  const last = steps.length ? Math.max(after, steps[steps.length - 1].step_index) : after;
  return { steps, last };
}

// -- HTTP API consumed by the local AA adapter (loopback + SDK token)

app.api('/aa/new-conversation', (data) => {
  if (!data || typeof data.message !== 'string' || !data.message.trim()) {
    throw new Error('message is required');
  }
  const workspace = typeof data.workspace === 'string' ? data.workspace : null;
  return newConversation(data.message, {
    model: data.model || undefined,
    // Prefer the desktop project that owns this workspace; the conversation then
    // shows up where the user expects it on the desktop too.
    projectId: data.projectId || projectForWorkspace(APP_DATA, workspace) || undefined,
  });
});

app.api('/aa/send-message', (data) => {
  if (!data || typeof data.conversationId !== 'string' || typeof data.message !== 'string') {
    throw new Error('conversationId and message are required');
  }
  return sendMessage(data.conversationId, data.message);
});

app.api('/aa/metadata', (data) => metadata(String(data.conversationId)));

app.api('/aa/conversations', () => {
  const summaries = summaryIndex(APP_DATA);
  const roots = [];
  const children = [];
  for (const conversation of listConversations()) {
    const summary = summaries.get(conversation.conversationId);
    const row = {
      ...conversation,
      title: summary?.title || null,
      // The desktop never records a workspace for some conversations; report
      // null rather than a made-up path so callers do not invent a project.
      workspace: summary?.workspace || null,
      projectId: summary?.projectId || null,
      parentConversationId: summary?.parentConversationId || null,
      nestingDepth: summary?.nestingDepth ?? 0,
      agentName: summary?.agentName || null,
    };
    ((row.nestingDepth > 0) ? children : roots).push(row);
  }
  // Parents keep the top-level list even when many sub-agents exist. Children
  // are still reported — with their parent — so the Connector can archive the
  // rows an older bridge already imported as independent conversations.
  return {
    conversations: [
      ...roots.slice(0, 50),
      ...children.slice(0, 200),
    ],
  };
});

app.api('/aa/steps', (data) => {
  const conv = String(data.conversationId || '');
  const after = Number.isFinite(+data.after) ? +data.after : -1;
  return readSteps(conv, after);
});

app.api('/aa/models', () => ({
  // Keys accepted by `agentapi new-conversation --model`; labels match the desktop picker.
  models: [
    { id: 'gemini-4-neon-high', name: 'Gemini 4 Neon · 高', description: 'Gemini 4 Neon, high thinking' },
    { id: 'gemini-4-neon-xhigh', name: 'Gemini 4 Neon · 超高', description: 'Gemini 4 Neon, extra-high thinking' },
    { id: 'gemini-4-carbon-medium', name: 'Gemini 4 Carbon · 中', description: 'Gemini 4 Carbon, medium thinking' },
    { id: 'gemini-4-carbon-high', name: 'Gemini 4 Carbon · 高', description: 'Gemini 4 Carbon, high thinking' },
    { id: 'gemini-4-hydrogen-medium', name: 'Gemini 4 Hydrogen · 中', description: 'Gemini 4 Hydrogen, medium thinking' },
    { id: 'gemini-4-hydrogen-high', name: 'Gemini 4 Hydrogen · 高', description: 'Gemini 4 Hydrogen, high thinking' },
    { id: 'claude-opus-5-5-medium', name: 'Claude Opus 5.5 · 中', description: 'Claude Opus 5.5, medium thinking' },
    { id: 'claude-opus-5-5-high', name: 'Claude Opus 5.5 · 高', description: 'Claude Opus 5.5, high thinking' },
    { id: 'claude-sonnet-5-5-medium', name: 'Claude Sonnet 5.5 · 中', description: 'Claude Sonnet 5.5, medium thinking' },
    { id: 'claude-sonnet-5-5-high', name: 'Claude Sonnet 5.5 · 高', description: 'Claude Sonnet 5.5, high thinking' },
  ],
  default: 'gemini-4-neon-high',
}));

app.api('/aa/ping', () => ({
  ok: true,
  pid: process.pid,
  appData: APP_DATA,
  lsVersion: process.env.ANTIGRAVITY_LS_VERSION || null,
}));

// -- lifecycle

function publishDiscovery() {
  const port = process.env.ANTIGRAVITY_SIDECAR_WEB_PORT;
  const token = process.env.ANTIGRAVITY_SIDECAR_UI_TOKEN || '';
  if (!port) throw new Error('ANTIGRAVITY_SIDECAR_WEB_PORT missing');
  mkdirSync(DISCOVERY_DIR, { recursive: true });
  const payload = {
    url: `http://127.0.0.1:${port}`,
    token,
    pid: process.pid,
    appData: APP_DATA,
    updatedAt: new Date().toISOString(),
  };
  const tmp = `${DISCOVERY_PATH}.tmp-${process.pid}`;
  writeFileSync(tmp, JSON.stringify(payload, null, 2), { mode: 0o600 });
  renameSync(tmp, DISCOVERY_PATH);
}

function removeDiscovery() {
  try {
    const cur = JSON.parse(readFileSync(DISCOVERY_PATH, 'utf-8'));
    if (cur.pid === process.pid) unlinkSync(DISCOVERY_PATH);
  } catch { /* not ours or already gone */ }
}

process.on('SIGTERM', () => { removeDiscovery(); process.exit(0); });
process.on('SIGINT', () => { removeDiscovery(); process.exit(0); });
process.on('exit', removeDiscovery);

await app.run();
publishDiscovery();
console.log('[aa-bridge] discovery published at', DISCOVERY_PATH);