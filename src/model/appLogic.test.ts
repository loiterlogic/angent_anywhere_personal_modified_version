import test from 'node:test';
import assert from 'node:assert/strict';
import {
  appendMetricsHistory,
  computeBulkArchivePlan,
  formatAgeSeconds,
  formatCelsius,
  formatMemoryUsage,
  formatPercent,
  formatRpm,
  getDeviceAlerts,
  getMetricSeverity,
  getPendingApprovals,
  getSessionPreview,
  onlineAgentCount,
  recordDeviceDisplayOff,
  resolveApprovalInSession,
  resolveEffectiveDark,
  sessionMatchesFilter,
  sortProjects,
  sortSessions,
  toggleDeviceInhibit,
  updateDevicePowerProfile,
} from './appLogic.ts';
import { INITIAL_DEVICES, INITIAL_PROJECTS, INITIAL_SESSIONS } from './seedData.ts';

test('telemetry formatters return em-dash instead of zero for missing sensors', () => {
  assert.equal(formatPercent(null), '—');
  assert.equal(formatPercent(undefined), '—');
  assert.equal(formatPercent(8.8), '8.8%');
  assert.equal(formatPercent(67.0), '67%');
  assert.equal(formatCelsius(null), '—');
  assert.equal(formatCelsius(73.4), '73°C');
  assert.equal(formatRpm(null), '—');
  assert.equal(formatRpm(2700), '2,700 rpm');
  assert.equal(formatMemoryUsage(null, 32), null);
  assert.equal(
    formatMemoryUsage(21.4 * 1024 ** 3, 32 * 1024 ** 3),
    '21.4 / 32 GB',
  );
});

test('age formatter formats seconds, minutes, and hours in zh-CN', () => {
  const now = 1_700_000_000_000;
  assert.equal(formatAgeSeconds(now - 5_000, now), '5 秒前');
  assert.equal(formatAgeSeconds(now - 180_000, now), '3 分钟前');
  assert.equal(formatAgeSeconds(now - 7_200_000, now), '2 小时前');
  assert.equal(formatAgeSeconds(null, now), null);
});

test('session filtering respects archive status, device, and runtime filters', () => {
  const activeOnly = INITIAL_SESSIONS.filter((s) => sessionMatchesFilter(s, 'active', null, null));
  assert.equal(activeOnly.every((s) => !s.archived), true);
  assert.equal(activeOnly.length, 4);

  const archivedOnly = INITIAL_SESSIONS.filter((s) =>
    sessionMatchesFilter(s, 'archived', null, null),
  );
  assert.equal(archivedOnly.length, 1);
  assert.equal(archivedOnly[0].id, 'sess-archived-gateway');

  const codexActive = INITIAL_SESSIONS.filter((s) =>
    sessionMatchesFilter(s, 'active', null, 'codex'),
  );
  assert.equal(codexActive.length, 1);
  assert.equal(codexActive[0].id, 'sess-tokyo-tls');
});

test('sorting places pinned projects and waiting-approval sessions first', () => {
  const sortedSessions = sortSessions(INITIAL_SESSIONS);
  assert.equal(sortedSessions[0].id, 'sess-ui-redesign');

  const sortedProjects = sortProjects(INITIAL_PROJECTS, INITIAL_SESSIONS);
  assert.equal(sortedProjects[0].id, 'proj-aa');
});

test('resolving pending approval updates approval state, appends execution closure, and transitions session to idle', () => {
  const waiting = INITIAL_SESSIONS.find((s) => s.id === 'sess-ui-redesign')!;
  assert.equal(waiting.status, 'waiting_approval');
  const prevLen = waiting.timeline.length;

  const resolved = resolveApprovalInSession(waiting, 'appr-1', 'approved_session');
  assert.equal(resolved.status, 'idle');
  assert.equal(resolved.sessionApproved, true);
  assert.equal(resolved.timeline.length, prevLen + 1);
  assert.equal(resolved.timeline[resolved.timeline.length - 1].toolCalls?.length, 1);
  const approval = resolved.timeline.find((m) => m.approval?.id === 'appr-1')?.approval;
  assert.equal(approval?.resolution, 'approved_session');

  const denied = resolveApprovalInSession(waiting, 'appr-1', 'denied');
  assert.equal(denied.status, 'idle');
  assert.equal(denied.timeline.length, prevLen + 1);
  assert.match(denied.timeline[denied.timeline.length - 1].content, /已取消执行/);
});

test('device power mutations update profile, keep-awake, and display-off timestamp cleanly', () => {
  const targetId = INITIAL_DEVICES[0].id;
  const perf = updateDevicePowerProfile(INITIAL_DEVICES, targetId, 'performance');
  assert.equal(perf[0].power.profile, 'performance');

  const uninhibited = toggleDeviceInhibit(perf, targetId, false);
  assert.equal(uninhibited[0].power.inhibited, false);
  assert.equal(onlineAgentCount(INITIAL_DEVICES[0]), 3);

  const now = 1_700_000_050_000;
  const displayOff = recordDeviceDisplayOff(uninhibited, targetId, now);
  assert.equal(displayOff[0].power.displayOffLastAt, now);
});

test('bulk archive plan excludes already-archived sessions when archiving from all tab', () => {
  const mixedIds = ['sess-ui-redesign', 'sess-archived-gateway'];
  const archivePlan = computeBulkArchivePlan(INITIAL_SESSIONS, mixedIds, true);
  assert.deepEqual(archivePlan.affectedIds, ['sess-ui-redesign']);
  assert.equal(archivePlan.skippedCount, 1);

  const restorePlan = computeBulkArchivePlan(INITIAL_SESSIONS, mixedIds, false);
  assert.deepEqual(restorePlan.affectedIds, ['sess-archived-gateway']);
  assert.equal(restorePlan.skippedCount, 1);
});

test('system appearance resolution, metric severities, pending approvals, and previews work accurately', () => {
  assert.equal(resolveEffectiveDark('dark', false), true);
  assert.equal(resolveEffectiveDark('light', true), false);
  assert.equal(resolveEffectiveDark('system', true), true);
  assert.equal(resolveEffectiveDark('system', false), false);

  assert.equal(getMetricSeverity('temp', 73), 'warm');
  assert.equal(getMetricSeverity('temp', 86), 'danger');
  assert.equal(getMetricSeverity('memory', 67), 'normal');
  assert.equal(getMetricSeverity('memory', 82), 'warm');
  assert.equal(getMetricSeverity('battery', 14, false), 'danger');
  assert.equal(getMetricSeverity('battery', 14, true), 'normal');

  const pending = getPendingApprovals(INITIAL_SESSIONS);
  assert.equal(pending.length, 1);
  assert.equal(pending[0].approval.id, 'appr-1');

  const preview = getSessionPreview(INITIAL_SESSIONS[0]);
  assert.ok(preview && preview.includes('待批准'));

  const history = appendMetricsHistory(INITIAL_DEVICES[0].metricsHistory, INITIAL_DEVICES[0].metrics!, 8);
  assert.equal(history.length, 8);

  const highTempDevices = INITIAL_DEVICES.map((d, i) =>
    i === 0 && d.metrics
      ? { ...d, metrics: { ...d.metrics, temperature: { cpuCelsius: 81, gpuCelsius: 50 } } }
      : d,
  );
  const alerts = getDeviceAlerts(highTempDevices);
  assert.equal(alerts.length, 1);
  assert.equal(alerts[0].severity, 'warm');
});
