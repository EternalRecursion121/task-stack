import { invoke } from "@tauri-apps/api/core";
import type {
  Bootstrap,
  CaptureResult,
  CaptureScope,
  Direction,
  ProviderInfo,
  Settings,
  SettingsPatch,
  Target,
  Task,
  TaskState,
  UpdateSettingsResponse,
} from "./types";

export const api = {
  bootstrap: () => invoke<Bootstrap>("bootstrap"),
  listTasks: () => invoke<Task[]>("list_tasks"),

  createTask: (title: string, project: string | null, target: Target | null) =>
    invoke<Task>("create_task", { title, project, target }),

  setState: (id: string, state: TaskState) =>
    invoke<Task>("set_state", { id, state }),

  updateTitle: (id: string, title: string, project: string | null) =>
    invoke<Task>("update_title", { id, title, project }),

  setNotes: (id: string, notes: string | null) =>
    invoke<Task>("set_notes", { id, notes }),

  setTarget: (id: string, target: Target | null) =>
    invoke<Task>("set_target", { id, target }),

  deleteTask: (id: string) => invoke<void>("delete_task", { id }),
  reorder: (ids: string[]) => invoke<void>("reorder", { ids }),

  getSettings: () => invoke<Settings>("get_settings"),
  updateSettings: (patch: SettingsPatch) =>
    invoke<UpdateSettingsResponse>("update_settings", { patch }),
  stepCorner: (direction: Direction) => invoke<void>("step_corner", { direction }),

  getAutostart: () => invoke<boolean>("get_autostart"),
  setAutostart: (enabled: boolean) => invoke<void>("set_autostart", { enabled }),

  listProviders: () => invoke<ProviderInfo[]>("list_providers"),
  providerSetup: (providerId: string) =>
    invoke<ProviderInfo[]>("provider_setup", { providerId }),
  captureTarget: (scope: CaptureScope, providerId: string | null = null) =>
    invoke<CaptureResult>("capture_target", { providerId, scope }),
  jumpTask: (id: string) => invoke<void>("jump_task", { id }),
  openUrl: (url: string) => invoke<void>("open_url", { url }),

  hideWindow: () => invoke<void>("hide_window"),
  quitApp: () => invoke<void>("quit_app"),
  setSize: (width: number, height: number) => invoke<void>("set_size", { width, height }),
};
