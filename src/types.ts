export type TaskState = "active" | "done";

export type Target =
  | { kind: "aerospace.workspace"; workspace: string }
  | { kind: "aerospace.scene"; workspaces: string[] }
  | { kind: "aerospace.window"; window_id: string }
  | { kind: "url"; url: string }
  | { kind: "custom"; provider: string; data?: unknown };

export interface TargetBadge {
  glyph: string | null;
  label: string;
  tooltip: string | null;
}

export interface Task {
  id: string;
  title: string;
  state: TaskState;
  project: string | null;
  target: Target | null;
  badge: TargetBadge | null;
  notes: string | null;
  sort: number;
  created_at: number;
  updated_at: number;
  completed_at: number | null;
}

export type Corner = "top-left" | "top-right" | "bottom-left" | "bottom-right";
export type Direction = "left" | "right" | "up" | "down";
export type JumpMode = "workspace" | "summon";
export type HotkeyAction = "summon" | "capture_scene" | "capture_workspace";
export type HotkeyErrors = Partial<Record<HotkeyAction, string>>;

export interface Settings {
  corner: Corner;
  hotkeys: Record<HotkeyAction, string>;
  jump_mode: JumpMode;
  auto_collapse: boolean;
}

export interface SettingsPatch {
  corner?: Corner;
  hotkeys?: Partial<Record<HotkeyAction, string>>;
  jump_mode?: JumpMode;
  auto_collapse?: boolean;
}

export interface UpdateSettingsResponse {
  settings: Settings;
  hotkey_errors: HotkeyErrors;
}

export type ProviderHealth = "ready" | "needs_setup" | "unavailable";

export interface ProviderStatus {
  health: ProviderHealth;
  summary: string;
  message: string | null;
  setup_label: string | null;
}

export type CaptureScope = "scene" | "focused";

export interface CaptureScopeInfo {
  scope: CaptureScope;
  label: string;
  hint: string;
}

export interface ProviderInfo {
  id: string;
  name: string;
  status: ProviderStatus;
  capture_scopes: CaptureScopeInfo[];
}

export interface CaptureResult {
  target: Target;
  suggested_title: string;
  badge: TargetBadge;
}

export interface AppInfo {
  app_version: string;
  os_version: string;
}

export interface Bootstrap {
  tasks: Task[];
  settings: Settings;
  providers: ProviderInfo[];
  hotkey_errors: HotkeyErrors;
  app_info?: AppInfo;
}
