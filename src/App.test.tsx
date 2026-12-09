import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { emit } from "@tauri-apps/api/event";
import App from "./App";
import type {
  CaptureScope,
  HotkeyErrors,
  ProviderInfo,
  Settings,
  SettingsPatch,
  Target,
  Task,
  TaskState,
} from "./types";

function makeTask(partial: Partial<Task> & { id: string; title: string }): Task {
  return {
    state: "active",
    project: null,
    target: null,
    badge: null,
    notes: null,
    sort: 0,
    created_at: 1000,
    updated_at: 1000,
    completed_at: null,
    ...partial,
  };
}

function defaultSettings(): Settings {
  return {
    corner: "top-right",
    hotkeys: {
      summon: "CmdOrCtrl+Shift+Space",
      capture_scene: "CmdOrCtrl+Alt+Shift+Space",
      capture_workspace: "Alt+Shift+Space",
    },
    jump_mode: "workspace",
    auto_collapse: false,
  };
}

function readyProviders(): ProviderInfo[] {
  return [
    {
      id: "aerospace",
      name: "AeroSpace",
      status: { health: "ready", summary: "connected", message: null, setup_label: null },
      capture_scopes: [
        { scope: "scene", label: "All monitors", hint: "Every monitor" },
        { scope: "focused", label: "Focused workspace", hint: "Focused only" },
      ],
    },
    {
      id: "url",
      name: "Web URL",
      status: { health: "ready", summary: "ready", message: null, setup_label: null },
      capture_scopes: [],
    },
  ];
}

interface BackendState {
  tasks: Task[];
  settings: Settings;
  providers: ProviderInfo[];
  hotkeyErrors: HotkeyErrors;
  autostart: boolean;
  calls: { cmd: string; payload: unknown }[];
  failNext: Record<string, string>;
  bootstrapGate?: Promise<void>;
}

function setupBackend(overrides: Partial<BackendState> = {}): BackendState {
  const state: BackendState = {
    tasks: [],
    settings: defaultSettings(),
    providers: readyProviders(),
    hotkeyErrors: {},
    autostart: false,
    calls: [],
    failNext: {},
    ...overrides,
  };

  let nextId = 1;
  mockWindows("main");
  mockIPC(
    (cmd, rawPayload) => {
      const payload = (rawPayload ?? {}) as Record<string, unknown>;
      state.calls.push({ cmd, payload });

      if (state.failNext[cmd]) {
        const msg = state.failNext[cmd];
        delete state.failNext[cmd];
        return Promise.reject(msg);
      }

      switch (cmd) {
        case "bootstrap": {
          const snapshot = {
            tasks: structuredClone(state.tasks),
            settings: structuredClone(state.settings),
            providers: structuredClone(state.providers),
            hotkey_errors: structuredClone(state.hotkeyErrors),
            app_info: { app_version: "0.1.0", os_version: "macOS 15.3" },
          };
          return state.bootstrapGate?.then(() => snapshot) ?? snapshot;
        }
        case "list_tasks":
          return structuredClone(state.tasks);
        case "create_task": {
          const target = (payload.target as Target | null) ?? null;
          const badge =
            target?.kind === "aerospace.scene"
              ? {
                  glyph: `⧉ ${target.workspaces.length}`,
                  label: target.workspaces.join(" · "),
                  tooltip: "Scene",
                }
              : target?.kind === "aerospace.workspace"
                ? { glyph: "▭", label: target.workspace, tooltip: "Single workspace" }
                : target?.kind === "url"
                  ? { glyph: "↗", label: target.url, tooltip: target.url }
                  : null;
          const created = makeTask({
            id: `created-${nextId++}`,
            title: payload.title as string,
            project: (payload.project as string | null) ?? null,
            target,
            badge,
            sort: -Date.now(),
          });
          state.tasks.unshift(created);
          return structuredClone(created);
        }
        case "set_state": {
          const t = state.tasks.find((x) => x.id === payload.id);
          if (!t) return Promise.reject("not found");
          t.state = payload.state as TaskState;
          t.completed_at = t.state === "done" ? Date.now() : null;
          return structuredClone(t);
        }
        case "update_title": {
          const t = state.tasks.find((x) => x.id === payload.id);
          if (!t) return Promise.reject("not found");
          t.title = payload.title as string;
          t.project = (payload.project as string | null) ?? null;
          return structuredClone(t);
        }
        case "set_target": {
          const t = state.tasks.find((x) => x.id === payload.id);
          if (!t) return Promise.reject("not found");
          const target = (payload.target as Target | null) ?? null;
          t.target = target;
          t.badge =
            target?.kind === "aerospace.scene"
              ? {
                  glyph: `⧉ ${target.workspaces.length}`,
                  label: target.workspaces.join(" · "),
                  tooltip: "Scene",
                }
              : target?.kind === "aerospace.workspace"
                ? { glyph: "▭", label: target.workspace, tooltip: "Single workspace" }
                : null;
          return structuredClone(t);
        }
        case "delete_task": {
          state.tasks = state.tasks.filter((x) => x.id !== payload.id);
          return null;
        }
        case "reorder": {
          const ids = payload.ids as string[];
          ids.forEach((id, idx) => {
            const t = state.tasks.find((x) => x.id === id);
            if (t) t.sort = idx;
          });
          return null;
        }
        case "get_settings":
          return structuredClone(state.settings);
        case "update_settings": {
          const patch = payload.patch as SettingsPatch;
          if (patch.corner) state.settings.corner = patch.corner;
          if (patch.jump_mode) state.settings.jump_mode = patch.jump_mode;
          if (patch.auto_collapse !== undefined) state.settings.auto_collapse = patch.auto_collapse;
          if (patch.hotkeys) {
            state.settings.hotkeys = { ...state.settings.hotkeys, ...patch.hotkeys };
          }
          return {
            settings: structuredClone(state.settings),
            hotkey_errors: structuredClone(state.hotkeyErrors),
          };
        }
        case "get_autostart":
          return state.autostart;
        case "set_autostart":
          state.autostart = payload.enabled as boolean;
          return null;
        case "list_providers":
          return structuredClone(state.providers);
        case "provider_setup": {
          const p = state.providers.find((x) => x.id === payload.providerId);
          if (p) {
            p.status = { health: "ready", summary: "connected", message: null, setup_label: null };
          }
          return structuredClone(state.providers);
        }
        case "capture_target": {
          const scope = payload.scope as CaptureScope;
          if (scope === "focused") {
            return {
              target: { kind: "aerospace.workspace", workspace: "dev" },
              suggested_title: "dev",
              badge: { glyph: "▭", label: "dev", tooltip: "Single workspace" },
            };
          }
          return {
            target: { kind: "aerospace.scene", workspaces: ["1", "2"] },
            suggested_title: "1 · 2",
            badge: { glyph: "⧉ 2", label: "1 · 2", tooltip: "Scene" },
          };
        }
        case "jump_task":
        case "open_url":
        case "step_corner":
        case "set_size":
        case "hide_window":
          return null;
        default:
          return null;
      }
    },
    { shouldMockEvents: true },
  );

  return state;
}

describe("App component integration", () => {
  let consoleErrorSpy: ReturnType<typeof vi.spyOn>;

  beforeEach(() => {
    consoleErrorSpy = vi.spyOn(console, "error").mockImplementation(() => {});
  });

  afterEach(async () => {
    await act(async () => {
      cleanup();
      await Promise.resolve();
    });
    consoleErrorSpy.mockRestore();
    clearMocks();
  });

  it("supports add (with #tag), complete, reopen, rename, bind, jump, and delete", async () => {
    const user = userEvent.setup();
    const backend = setupBackend();
    render(<App />);

    await screen.findByText(/Nothing yet/i);

    // Add task with #project tag and bind-next ◎ enabled
    const bindNextBtn = screen.getByTitle(/Bind new task to current spaces/i);
    await user.click(bindNextBtn);
    const input = screen.getByPlaceholderText(/Add a task/i);
    await user.type(input, "Write tests #infra{Enter}");

    expect(await screen.findByText("Write tests")).toBeInTheDocument();
    expect(screen.getByText("#infra")).toBeInTheDocument();
    expect(screen.getByText("⧉ 2")).toBeInTheDocument();
    expect(screen.getByText(/→ 1 · 2/)).toBeInTheDocument();

    // Alt-click ◎ rebinds to focused workspace
    await user.keyboard("{Alt>}");
    await user.click(screen.getByTitle(/Bind current spaces/i));
    await user.keyboard("{/Alt}");
    expect(await screen.findByText("▭")).toBeInTheDocument();

    // Click row to jump
    await user.click(screen.getByText("Write tests"));
    expect(backend.calls.some((c) => c.cmd === "jump_task")).toBe(true);

    // Inline rename (double-click -> Escape cancels -> double-click -> Enter saves)
    await user.dblClick(screen.getByText("Write tests"));
    const editBox = screen.getByDisplayValue("Write tests");
    await user.clear(editBox);
    await user.type(editBox, "Abandoned{Escape}");
    expect(screen.getByText("Write tests")).toBeInTheDocument();

    await user.dblClick(screen.getByText("Write tests"));
    const editBox2 = screen.getByDisplayValue("Write tests");
    await user.clear(editBox2);
    await user.type(editBox2, "Ship tests{Enter}");
    expect(await screen.findByText("Ship tests")).toBeInTheDocument();

    // Complete -> moves into collapsed Done section -> expand -> reopen -> delete
    await user.click(screen.getByTitle("Complete"));
    expect(await screen.findByRole("button", { name: /Done · 1/ })).toBeInTheDocument();
    expect(screen.queryByText("Ship tests")).not.toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: /Done · 1/ }));
    expect(await screen.findByText("Ship tests")).toBeInTheDocument();

    await user.click(screen.getByTitle("Reopen"));
    expect(await screen.findByText("1 active")).toBeInTheDocument();

    await user.click(screen.getByTitle("Delete"));
    expect(await screen.findByText(/Nothing yet/i)).toBeInTheDocument();
  });

  it("handles capture-context and tasks-changed backend events live", async () => {
    const user = userEvent.setup();
    const backend = setupBackend();
    render(<App />);
    await screen.findByText(/Nothing yet/i);

    // Backend capture-context hotkey event creates task straight in rename mode
    await act(async () => {
      await emit("capture-context", "scene");
    });

    const renameInput = await screen.findByDisplayValue("1 · 2");
    await user.clear(renameInput);
    await user.type(renameInput, "Captured thread{Enter}");
    expect(await screen.findByText("Captured thread")).toBeInTheDocument();

    // External CLI write triggers `tasks-changed` event -> reloads tasks from DB
    backend.tasks.unshift(
      makeTask({ id: "cli-1", title: "Added via CLI", project: "cli", sort: -9999 }),
    );
    await act(async () => {
      await emit("tasks-changed", null);
    });
    expect(await screen.findByText("Added via CLI")).toBeInTheDocument();
  });

  it("keeps a task added by the CLI while bootstrap is waiting for provider health", async () => {
    let finishBootstrap!: () => void;
    const bootstrapGate = new Promise<void>((resolve) => {
      finishBootstrap = resolve;
    });
    const backend = setupBackend({ bootstrapGate });
    render(<App />);
    await waitFor(() => expect(backend.calls.some((call) => call.cmd === "bootstrap")).toBe(true));

    backend.tasks.push(makeTask({ id: "cli-1", title: "Added during startup" }));
    await act(async () => {
      await emit("tasks-changed", null);
    });
    expect(await screen.findByText("Added during startup")).toBeInTheDocument();

    await act(async () => {
      finishBootstrap();
    });
    expect(screen.queryByText("Added during startup")).toBeInTheDocument();
  });

  it("manages settings, hotkey rejection rollback, and provider setup states", async () => {
    const user = userEvent.setup();
    const backend = setupBackend({
      providers: [
        {
          id: "aerospace",
          name: "AeroSpace",
          status: {
            health: "needs_setup",
            summary: "server disabled",
            message: "Run `aerospace enable on`.",
            setup_label: "Enable server",
          },
          capture_scopes: [{ scope: "scene", label: "All monitors", hint: "All" }],
        },
        {
          id: "custom-missing",
          name: "MissingWM",
          status: {
            health: "unavailable",
            summary: "not installed",
            message: "Install MissingWM.",
            setup_label: null,
          },
          capture_scopes: [],
        },
      ],
    });

    render(<App />);
    await screen.findByText(/Nothing yet/i);

    // Open Settings via header gear button
    await user.click(screen.getByTitle("Settings"));
    expect(await screen.findByText("AeroSpace server disabled")).toBeInTheDocument();
    expect(screen.getByText("MissingWM not installed")).toBeInTheDocument();

    // Click Enable server -> provider status updates to connected
    await user.click(screen.getByRole("button", { name: "Enable server" }));
    expect(await screen.findByText("AeroSpace connected")).toBeInTheDocument();

    // Click corner button, toggle jump mode, auto-collapse, and autostart switches
    await user.click(screen.getByRole("button", { name: "↙" }));
    await waitFor(() => expect(backend.settings.corner).toBe("bottom-left"));

    await user.click(screen.getByRole("button", { name: "pull here" }));
    expect(backend.settings.jump_mode).toBe("summon");

    const switches = Array.from(document.querySelectorAll("button.rounded-full"));
    await user.click(switches[0]); // auto-collapse
    await waitFor(() => expect(backend.settings.auto_collapse).toBe(true));
    await user.click(switches[1]); // autostart
    await waitFor(() => expect(backend.autostart).toBe(true));

    // Hotkey edit rejection: reverts input and shows inline error message
    backend.failNext["update_settings"] = "Shortcut already registered by Spotlight";
    const summonInput = screen.getByDisplayValue("CmdOrCtrl+Shift+Space");
    await user.clear(summonInput);
    await user.type(summonInput, "CmdOrCtrl+Space");
    fireEvent.blur(summonInput);

    expect(
      await screen.findByText("Shortcut already registered by Spotlight"),
    ).toBeInTheDocument();
    expect(screen.getByDisplayValue("CmdOrCtrl+Shift+Space")).toBeInTheDocument();

    // Valid hotkey edit succeeds and clears error
    await user.clear(summonInput);
    await user.type(summonInput, "CmdOrCtrl+Shift+K");
    fireEvent.blur(summonInput);
    await waitFor(() => {
      expect(backend.settings.hotkeys.summon).toBe("CmdOrCtrl+Shift+K");
    });
    expect(
      screen.queryByText("Shortcut already registered by Spotlight"),
    ).not.toBeInTheDocument();

    // Send feedback and Report a bug open GitHub issues through the safe open_url command
    await user.click(screen.getByRole("button", { name: "Send feedback" }));
    expect(
      backend.calls.some(
        (c) =>
          c.cmd === "open_url" &&
          (c.payload as { url: string }).url ===
            "https://github.com/EternalRecursion121/task-stack/issues/new/choose",
      ),
    ).toBe(true);

    await user.click(screen.getByRole("button", { name: "Report a bug" }));
    const bugCall = backend.calls.find(
      (c) =>
        c.cmd === "open_url" &&
        (c.payload as { url: string }).url.includes("template=bug_report.yml"),
    );
    expect(bugCall).toBeDefined();
    const bugUrl = new URL((bugCall!.payload as { url: string }).url);
    expect(bugUrl.searchParams.get("app_version")).toBe("0.1.0");
    expect(bugUrl.searchParams.get("macos_version")).toBe("macOS 15.3");

    // Close settings
    await user.click(screen.getByRole("button", { name: "done" }));
    expect(await screen.findByPlaceholderText(/Add a task/i)).toBeInTheDocument();
  });

  it("keeps UI consistent when IPC calls reject (error paths)", async () => {
    const user = userEvent.setup();
    const backend = setupBackend({
      tasks: [
        makeTask({ id: "a1", title: "Alpha", state: "active", sort: 0 }),
        makeTask({ id: "d1", title: "Done mid", state: "done", sort: 1 }),
        makeTask({ id: "a2", title: "Beta", state: "active", sort: 2 }),
      ],
    });
    render(<App />);
    await screen.findByText("Alpha");

    // 1. Defer fails in DB -> UI rolls back optimistic order
    backend.failNext["reorder"] = "database locked";
    const alphaRow = screen.getByText("Alpha").closest("div.group") as HTMLElement;
    await user.click(within(alphaRow).getByTitle("Defer — send to the bottom"));

    await waitFor(() => {
      const titles = Array.from(document.querySelectorAll("div.group span.truncate")).map(
        (el) => el.textContent,
      );
      expect(titles).toEqual(["Alpha", "Beta"]);
    });

    // 2. Complete fails in DB -> task remains active
    backend.failNext["set_state"] = "write error";
    await user.click(within(alphaRow).getByTitle("Complete"));
    await waitFor(() => {
      expect(screen.getByText("Alpha")).toBeInTheDocument();
      expect(screen.getByText("2 active")).toBeInTheDocument();
    });

    // 3. Delete fails in DB -> task stays in list
    backend.failNext["delete_task"] = "disk full";
    await user.click(within(alphaRow).getByTitle("Delete"));
    await waitFor(() => {
      expect(screen.getByText("Alpha")).toBeInTheDocument();
    });

    // 4. Create fails in DB -> draft preserved, no phantom task added
    backend.failNext["create_task"] = "readonly database";
    const input = screen.getByPlaceholderText(/Add a task/i);
    await user.type(input, "Will fail{Enter}");
    await waitFor(() => {
      expect(screen.queryByText("Will fail")).not.toBeInTheDocument();
      expect(input).toHaveValue("Will fail");
    });
  });

  it("handles Cmd+Arrow corner stepping, corner-changed event, and auto-collapse on blur", async () => {
    const backend = setupBackend({
      settings: { ...defaultSettings(), auto_collapse: true },
      tasks: [makeTask({ id: "t1", title: "Active item" })],
    });
    render(<App />);
    await screen.findByText("Active item");

    // Cmd+Left and Cmd+Right invoke step_corner
    fireEvent.keyDown(window, { key: "ArrowLeft", metaKey: true });
    fireEvent.keyDown(window, { key: "ArrowRight", metaKey: true });
    expect(
      backend.calls.some(
        (c) => c.cmd === "step_corner" && (c.payload as { direction: string }).direction === "left",
      ),
    ).toBe(true);
    expect(
      backend.calls.some(
        (c) => c.cmd === "step_corner" && (c.payload as { direction: string }).direction === "right",
      ),
    ).toBe(true);

    // Backend corner-changed updates corner state cleanly
    await act(async () => {
      await emit("corner-changed", "bottom-left");
    });

    // Blur collapses panel when auto_collapse is true
    fireEvent.blur(window);
    await waitFor(() => {
      expect(screen.queryByText("Active item")).not.toBeInTheDocument();
    });

    // open-settings event expands panel and shows Settings view
    await act(async () => {
      await emit("open-settings", null);
    });
    expect(await screen.findByText("Settings")).toBeInTheDocument();
  });
});
