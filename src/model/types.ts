export type AppearanceMode = 'light' | 'dark' | 'system';

export type VisualStyleMode = 'linear' | 'raycast' | 'claude' | 'classic';

export type RuntimeType = 'antigravity-desktop' | 'codex' | 'claude' | 'dsh';

export type SessionStatus = 'idle' | 'running' | 'waiting_approval' | 'unread' | 'error';

export type ProjectSessionStatusFilter = 'active' | 'archived' | 'all';

export type PowerProfile = 'performance' | 'balanced' | 'power-saver';

export type DeviceOs = 'linux' | 'macos' | 'windows';

export type AppScreen =
  | { type: 'home' }
  | { type: 'session'; sessionId: string; returnTo?: 'home' | 'devices' | 'archived' | { type: 'deviceDetail'; deviceId: string } }
  | { type: 'devices' }
  | { type: 'deviceDetail'; deviceId: string; returnTo?: 'home' | 'devices' }
  | { type: 'newSession'; initialProjectId?: string | null; projectOnly?: boolean }
  | { type: 'archived' };

export interface MetricSamplePoint {
  cpu: number;
  mem: number;
  temp: number;
}

export interface DeviceMetrics {
  capturedAt: number;
  cpu: { percent: number | null; cores: number | null } | null;
  memory: { percent: number | null; usedBytes: number | null; totalBytes: number | null } | null;
  battery: { percent: number | null; plugged: boolean | null } | null;
  temperature: { cpuCelsius: number | null; gpuCelsius: number | null } | null;
  fans: { rpm: number | null; perFanRpm: number[] } | null;
}

export interface DevicePowerState {
  inhibited: boolean;
  supportsInhibit: boolean;
  supportsDisplayOff: boolean;
  displayOffLastAt: number | null;
  profile: PowerProfile;
  supportsProfile: boolean;
}

export interface DeviceRuntime {
  id: string;
  type: RuntimeType;
  name: string;
  maturity?: string;
  status: 'running' | 'available' | 'stopped' | 'error';
  activeSessions: number;
  supportsModelCatalog: boolean;
  supportsPermissionCatalog: boolean;
  supportsInterrupt: boolean;
}

export interface AgentDevice {
  id: string;
  name: string;
  deviceOs: DeviceOs;
  osLabel: string;
  online: boolean;
  ipLabel: string;
  connectorVersion: string;
  confirmQuitOnShutdown: boolean;
  metrics: DeviceMetrics | null;
  metricsHistory?: MetricSamplePoint[];
  power: DevicePowerState;
  runtimes: DeviceRuntime[];
}

export interface AgentProject {
  id: string;
  name: string;
  connectorId: string;
  workspacePath: string;
  pinned: boolean;
  updatedAt: number;
}

export interface TimelineToolCall {
  id: string;
  kind: 'command' | 'edit' | 'search';
  title: string;
  command?: string;
  output?: string;
  filePath?: string;
  diffLines?: Array<{ type: 'add' | 'del' | 'ctx'; text: string }>;
  durationLabel: string;
  status: 'done' | 'running' | 'error';
}

export interface TimelineApproval {
  id: string;
  title: string;
  command: string;
  riskSummary: string;
  resolution: 'pending' | 'approved' | 'approved_session' | 'denied';
}

export interface TimelineAttachment {
  id: string;
  name: string;
  sizeBytes: number;
  isImage: boolean;
  previewText?: string;
}

export interface TimelineItem {
  id: string;
  role: 'user' | 'assistant';
  timestampLabel: string;
  content: string;
  thinkingSummary?: string;
  thinkingDuration?: string;
  toolCalls?: TimelineToolCall[];
  approval?: TimelineApproval;
  attachments?: TimelineAttachment[];
  interrupted?: boolean;
}

export interface AgentSession {
  id: string;
  projectId: string;
  connectorId: string;
  runtime: RuntimeType;
  runtimeLabel: string;
  title: string;
  status: SessionStatus;
  pinned: boolean;
  archived: boolean;
  sessionApproved?: boolean;
  updatedAt: number;
  updatedAtLabel: string;
  modelId: string;
  effortId: string;
  permissionId: string;
  timeline: TimelineItem[];
}

export interface ModelCatalogItem {
  id: string;
  group: 'Gemini' | 'Claude';
  label: string;
  shortLabel: string;
  efforts: Array<{ id: string; label: string; description: string }>;
}

export interface PermissionCatalogItem {
  id: string;
  label: string;
  description: string;
}

export interface RemoteFileEntry {
  path: string;
  name: string;
  isDir: boolean;
  sizeLabel?: string;
  language?: string;
  preview?: string;
}

export interface UserProfile {
  displayName: string;
  email: string;
  serverUrl: string;
  role: string;
  notificationsEnabled: boolean;
}

export interface AppState {
  appearance: AppearanceMode;
  visualStyle: VisualStyleMode;
  profile: UserProfile;
  devices: AgentDevice[];
  projects: AgentProject[];
  sessions: AgentSession[];
  expandedProjectIds: string[];
  sessionStatusFilter: ProjectSessionStatusFilter;
  selectedDeviceFilterId: string | null;
  selectedRuntimeFilter: RuntimeType | null;
}
