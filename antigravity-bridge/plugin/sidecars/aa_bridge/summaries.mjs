/**
 * Read-only views of the desktop's own stores, kept free of sidecar state so
 * they can be exercised without the plugin runtime.
 *
 * Two facts live here and nowhere else on the desktop:
 *   - a conversation's workspace (`conversation_summaries.workspace_uris`)
 *   - which project owns a folder (`<appData>/../config/projects/*.json`)
 *
 * A conversation created through AA without them lands in the bridge's own
 * project and is invisible in the user's project list, so neither may be
 * guessed from the process cwd.
 */

import { existsSync, readFileSync, readdirSync } from 'node:fs';
import { join } from 'node:path';
import { createRequire } from 'node:module';

const require = createRequire(import.meta.url);

/** The first `file://` entry of a workspace URI list, as a local path. */
export function firstWorkspacePath(raw) {
  let uris = raw;
  if (typeof uris === 'string') {
    try { uris = JSON.parse(uris); } catch { return null; }
  }
  if (!Array.isArray(uris)) return null;
  for (const uri of uris) {
    if (typeof uri !== 'string' || !uri.startsWith('file://')) continue;
    try { return decodeURIComponent(uri.slice('file://'.length)); } catch { return null; }
  }
  return null;
}

function openReadOnly(db) {
  const { DatabaseSync } = require('node:sqlite');
  return new DatabaseSync(db, { readOnly: true });
}

/** Titles, workspaces and project ids by conversation id. */
export function summaryIndex(appData) {
  const db = join(appData, 'conversation_summaries.db');
  const index = new Map();
  if (!existsSync(db)) return index;
  let handle;
  try {
    handle = openReadOnly(db);
    const columns = new Set(
      handle.prepare('PRAGMA table_info(conversation_summaries)').all().map((row) => row.name)
    );
    const column = (name) => (columns.has(name) ? name : 'NULL');
    const rows = handle.prepare(
      `SELECT conversation_id, title, workspace_uris, project_id,
              ${column('parent_conversation_id')} AS parent_conversation_id,
              ${column('nesting_depth')} AS nesting_depth,
              ${column('agent_name')} AS agent_name
       FROM conversation_summaries`
    ).all();
    for (const row of rows) {
      index.set(row.conversation_id, {
        title: row.title ? String(row.title) : null,
        workspace: firstWorkspacePath(row.workspace_uris),
        projectId: row.project_id ? String(row.project_id) : null,
        parentConversationId: row.parent_conversation_id ? String(row.parent_conversation_id) : null,
        nestingDepth: Number.isSafeInteger(row.nesting_depth) ? row.nesting_depth : 0,
        agentName: row.agent_name ? String(row.agent_name) : null,
      });
    }
  } catch {
    // Summaries unavailable (older desktop, locked db): callers see no data.
  } finally {
    try { handle?.close(); } catch { /* already closed */ }
  }
  return index;
}

/** The desktop's projects, keyed by the local folder each one owns. */
export function projectIndex(appData) {
  const dir = join(appData, '..', 'config', 'projects');
  const byFolder = new Map();
  if (!existsSync(dir)) return byFolder;
  for (const name of readdirSync(dir)) {
    if (!name.endsWith('.json')) continue;
    let project;
    try { project = JSON.parse(readFileSync(join(dir, name), 'utf-8')); } catch { continue; }
    if (!project?.id) continue;
    for (const resource of project.projectResources?.resources || []) {
      const folder = firstWorkspacePath([
        resource?.gitFolder?.folderUri,
        resource?.folderUri,
      ]);
      if (folder) byFolder.set(folder.replace(/\/+$/, ''), String(project.id));
    }
  }
  return byFolder;
}

/**
 * The desktop project that already owns `workspace`, or null to keep the
 * desktop's default project. Falls back to conversations already recorded in
 * that folder, which also covers projects the store no longer lists.
 */
export function projectForWorkspace(appData, workspace) {
  if (typeof workspace !== 'string' || !workspace.trim()) return null;
  const wanted = workspace.replace(/\/+$/, '');
  const known = projectIndex(appData).get(wanted);
  if (known) return known;
  for (const summary of summaryIndex(appData).values()) {
    if (summary.workspace?.replace(/\/+$/, '') === wanted && summary.projectId) {
      return summary.projectId;
    }
  }
  return null;
}
