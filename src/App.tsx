import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import {
  DndContext,
  PointerSensor,
  closestCenter,
  useSensor,
  useSensors,
  type DragEndEvent,
} from "@dnd-kit/core";
import { SortableContext, arrayMove, verticalListSortingStrategy } from "@dnd-kit/sortable";
import { listen } from "@tauri-apps/api/event";
import { api } from "./api";
import type {
  AppInfo,
  CaptureScope,
  Corner,
  HotkeyErrors,
  ProviderInfo,
  Settings as SettingsT,
  SettingsPatch,
  Target,
  Task,
} from "./types";
import TaskRow from "./components/TaskRow";
import Settings from "./components/Settings";
import { deferTaskInGroup, parseQuickAdd, reorderGroup } from "./logic/tasks";

const WIDTH = 340;
const MAX_HEIGHT = 680;

const INITIAL_SETTINGS: SettingsT = {
  corner: "top-right",
  hotkeys: {
    summon: "CmdOrCtrl+Shift+Space",
    capture_scene: "CmdOrCtrl+Alt+Shift+Space",
    capture_workspace: "Alt+Shift+Space",
  },
  jump_mode: "workspace",
  auto_collapse: false,
};

export default function App() {
  const [tasks, setTasks] = useState<Task[]>([]);
  const [settings, setSettings] = useState<SettingsT>(INITIAL_SETTINGS);
  const [hotkeyErrors, setHotkeyErrors] = useState<HotkeyErrors>({});
  const [providers, setProviders] = useState<ProviderInfo[]>([]);
  const [appInfo, setAppInfo] = useState<AppInfo | null>(null);
  const [collapsed, setCollapsed] = useState(false);
  const [doneOpen, setDoneOpen] = useState(false);
  const [view, setView] = useState<"list" | "settings">("list");
  const [draft, setDraft] = useState("");
  const [bindNext, setBindNext] = useState(false);
  // Task just created by a capture hotkey — opens straight into rename mode.
  const [captureId, setCaptureId] = useState<string | null>(null);

  const measureRef = useRef<HTMLDivElement>(null);
  // Monotonic counters prevent an in-flight bootstrap snapshot from overwriting
  // newer `tasks-changed` events or local mutations that arrived first.
  const tasksEpochRef = useRef(0);
  const settingsEpochRef = useRef(0);

  // ---- initial load + backend events ----
  useEffect(() => {
    const bootTasksEpoch = tasksEpochRef.current;
    const bootSettingsEpoch = settingsEpochRef.current;
    api.bootstrap().then((b) => {
      if (tasksEpochRef.current === bootTasksEpoch) {
        setTasks(b.tasks);
      }
      if (settingsEpochRef.current === bootSettingsEpoch) {
        setSettings(b.settings);
      }
      setProviders(b.providers);
      setHotkeyErrors(b.hotkey_errors);
      if (b.app_info) setAppInfo(b.app_info);
    });
    const unSettings = listen("open-settings", () => {
      setCollapsed(false);
      setView("settings");
    });
    // Native ⌘↑/⌘↓ and ⌘←/⌘→ corner snapping report the new corner back to keep us in sync.
    const unCorner = listen<Corner>("corner-changed", (e) => {
      settingsEpochRef.current += 1;
      setSettings((s) => ({ ...s, corner: e.payload }));
    });
    // External DB writes (CLI / future hooks) trigger a live refresh.
    const unChanged = listen("tasks-changed", () => {
      const tEpoch = ++tasksEpochRef.current;
      const sEpoch = ++settingsEpochRef.current;
      api
        .listTasks()
        .then((next) => {
          if (tasksEpochRef.current === tEpoch) setTasks(next);
        })
        .catch(() => {});
      api
        .getSettings()
        .then((next) => {
          if (settingsEpochRef.current === sEpoch) setSettings(next);
        })
        .catch(() => {});
    });
    // Capture hotkeys: capture current context from the primary provider and
    // open a fresh task straight into rename mode.
    const unCapture = listen<CaptureScope>("capture-context", async (e) => {
      const scope = e.payload;
      setCollapsed(false);
      setView("list");
      try {
        const captured = await api.captureTarget(scope);
        const t = await api.createTask(captured.suggested_title || "New task", null, captured.target);
        tasksEpochRef.current += 1;
        setTasks((prev) => [t, ...prev]);
        setCaptureId(t.id);
      } catch (err) {
        console.error("capture failed:", err);
      }
    });
    return () => {
      unSettings.then((f) => f());
      unCorner.then((f) => f());
      unChanged.then((f) => f());
      unCapture.then((f) => f());
    };
  }, []);

  // ---- refresh provider health whenever Settings opens ----
  useEffect(() => {
    if (view === "settings") {
      api.listProviders().then(setProviders).catch(() => {});
    }
  }, [view]);

  // ---- auto-collapse on blur ----
  useEffect(() => {
    const onBlur = () => {
      if (settings.auto_collapse) setCollapsed(true);
    };
    window.addEventListener("blur", onBlur);
    return () => window.removeEventListener("blur", onBlur);
  }, [settings.auto_collapse]);

  // ---- resize the OS panel to hug content ----
  useLayoutEffect(() => {
    const el = measureRef.current;
    if (!el) return;
    const apply = () => {
      const rect = el.getBoundingClientRect();
      const w = collapsed ? Math.ceil(rect.width) : WIDTH;
      const h = Math.min(Math.ceil(rect.height), MAX_HEIGHT);
      api.setSize(w, Math.max(h, 36));
    };
    apply();
    const ro = new ResizeObserver(apply);
    ro.observe(el);
    return () => ro.disconnect();
  }, [collapsed, view, tasks, doneOpen]);

  // ---- local mutation helpers ----
  const replace = (t: Task) => {
    tasksEpochRef.current += 1;
    setTasks((prev) => prev.map((x) => (x.id === t.id ? t : x)));
  };
  const remove = (id: string) => {
    tasksEpochRef.current += 1;
    setTasks((prev) => prev.filter((x) => x.id !== id));
  };

  const updateSettings = useCallback(async (patch: SettingsPatch) => {
    const res = await api.updateSettings(patch);
    settingsEpochRef.current += 1;
    setSettings(res.settings);
    setHotkeyErrors(res.hotkey_errors);
  }, []);

  // ---- ⌘+arrow snaps the panel between corners (when it's focused) ----
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (!e.metaKey || e.shiftKey || e.altKey || e.ctrlKey) return;
      const tag = (e.target as HTMLElement | null)?.tagName;
      if (tag === "INPUT" || tag === "TEXTAREA") return;
      if (e.key === "ArrowLeft") {
        e.preventDefault();
        api.stepCorner("left");
      } else if (e.key === "ArrowRight") {
        e.preventDefault();
        api.stepCorner("right");
      }
      // ⌘↑/⌘↓ are handled natively on macOS (WKWebView swallows them here).
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  // ---- groups ----
  const active = tasks.filter((t) => t.state === "active");
  const done = tasks.filter((t) => t.state === "done");

  // ---- actions ----
  const addTask = useCallback(async () => {
    const parsed = parseQuickAdd(draft);
    if (!parsed) return;
    let target: Target | null = null;
    if (bindNext) {
      try {
        const captured = await api.captureTarget("scene");
        target = captured.target;
      } catch {
        /* no capture provider available — add without a binding */
      }
    }
    try {
      const t = await api.createTask(parsed.title, parsed.project, target);
      tasksEpochRef.current += 1;
      setTasks((prev) => [t, ...prev]);
      setDraft("");
    } catch (e) {
      console.error("create task failed:", e);
    }
  }, [draft, bindNext]);

  // Persist a new order for a group of tasks, reflecting it locally first and
  // rolling back if the DB write rejects.
  const applyOrder = (reordered: Task[]) => {
    const prevTasks = tasks;
    tasksEpochRef.current += 1;
    setTasks(reorderGroup(prevTasks, reordered));
    api.reorder(reordered.map((t) => t.id)).catch((err) => {
      console.error("reorder failed:", err);
      setTasks(prevTasks);
    });
  };

  // Defer: drop the task to the bottom of the active queue so what you can act
  // on rises to the top.
  const defer = (t: Task) => {
    const prevTasks = tasks;
    const result = deferTaskInGroup(prevTasks, t.id);
    if (!result) return;
    tasksEpochRef.current += 1;
    setTasks(result.nextTasks);
    api.reorder(result.reorderedIds).catch((err) => {
      console.error("defer reorder failed:", err);
      setTasks(prevTasks);
    });
  };

  const complete = (t: Task) =>
    api.setState(t.id, "done").then(replace).catch((e) => console.error("complete failed:", e));
  const reopen = (t: Task) =>
    api.setState(t.id, "active").then(replace).catch((e) => console.error("reopen failed:", e));
  const del = (t: Task) =>
    api.deleteTask(t.id).then(() => remove(t.id)).catch((e) => console.error("delete failed:", e));
  const rename = (t: Task, title: string) =>
    api
      .updateTitle(t.id, title, t.project)
      .then(replace)
      .catch((e) => console.error("rename failed:", e));
  const jump = (t: Task) => {
    if (t.target) {
      api.jumpTask(t.id).catch((e) => console.error("jump failed:", e));
    }
  };
  const bind = async (t: Task, focusedOnly = false) => {
    try {
      const scope: CaptureScope = focusedOnly ? "focused" : "scene";
      const captured = await api.captureTarget(scope);
      const updated = await api.setTarget(t.id, captured.target);
      replace(updated);
    } catch (e) {
      console.error("bind failed:", e);
    }
  };

  // ---- drag reorder (within a group) ----
  const sensors = useSensors(
    useSensor(PointerSensor, { activationConstraint: { distance: 6 } }),
  );
  const onDragEnd = (e: DragEndEvent) => {
    const { active: a, over } = e;
    if (!over || a.id === over.id) return;
    const group = [active, done].find((g) => g.some((t) => t.id === a.id));
    if (!group || !group.some((t) => t.id === over.id)) return;
    const oldIndex = group.findIndex((t) => t.id === a.id);
    const newIndex = group.findIndex((t) => t.id === over.id);
    applyOrder(arrayMove(group, oldIndex, newIndex));
  };

  return (
    <div
      ref={measureRef}
      style={{ width: collapsed ? "fit-content" : WIDTH }}
      className="overflow-hidden bg-neutral-900/80 text-white/90"
    >
      {/* header / collapsed pill */}
      <div className={`flex items-center gap-2 px-3 ${collapsed ? "py-1.5 whitespace-nowrap" : "py-2"}`}>
        <button
          onClick={() => setCollapsed((c) => !c)}
          className="shrink-0 text-white/45 hover:text-white"
          title={collapsed ? "Expand" : "Collapse"}
        >
          {collapsed ? "▸" : "▾"}
        </button>
        <div className={`flex items-center gap-2 text-[12px] ${collapsed ? "" : "min-w-0 flex-1"}`}>
          <Count color="bg-emerald-400" n={active.length} label="active" />
        </div>
        {!collapsed && view === "list" && (
          <button
            onClick={() => setView("settings")}
            className="shrink-0 text-white/40 hover:text-white"
            title="Settings"
          >
            ⚙
          </button>
        )}
      </div>

      {!collapsed && view === "settings" && (
        <Settings
          settings={settings}
          hotkeyErrors={hotkeyErrors}
          providers={providers}
          appInfo={appInfo}
          onUpdateSettings={updateSettings}
          onProvidersChange={setProviders}
          onClose={() => setView("list")}
        />
      )}

      {!collapsed && view === "list" && (
        <div className="scroll-area max-h-[600px] overflow-y-auto px-2 pb-2">
          {/* quick add */}
          <div className="mb-1 flex items-center gap-1 px-1">
            <input
              value={draft}
              onChange={(e) => setDraft(e.target.value)}
              onKeyDown={(e) => e.key === "Enter" && addTask()}
              placeholder="Add a task…  #project"
              className="flex-1 rounded-lg bg-white/[0.06] px-2 py-1.5 text-[13px] outline-none placeholder:text-white/30 focus:bg-white/10"
            />
            <button
              onClick={() => setBindNext((b) => !b)}
              title="Bind new task to current spaces (all monitors)"
              className={`flex h-7 w-7 items-center justify-center rounded-lg text-sm ${
                bindNext ? "bg-emerald-500/40 text-white" : "bg-white/[0.06] text-white/45"
              }`}
            >
              ◎
            </button>
          </div>

          <DndContext sensors={sensors} collisionDetection={closestCenter} onDragEnd={onDragEnd}>
            <Group title="Active" tasks={active} hideEmpty>
              {active.map((t) => row(t))}
            </Group>
            {done.length > 0 && (
              <div className="mt-1">
                <button
                  onClick={() => setDoneOpen((o) => !o)}
                  className="flex w-full items-center gap-1 px-2 py-1 text-[10px] uppercase tracking-wide text-white/35 hover:text-white/60"
                >
                  {doneOpen ? "▾" : "▸"} Done · {done.length}
                </button>
                {doneOpen && (
                  <Group title="" tasks={done}>
                    {done.map((t) => row(t))}
                  </Group>
                )}
              </div>
            )}
            {tasks.length === 0 && (
              <div className="px-3 py-4 text-center text-[12px] text-white/35">
                Nothing yet. Add your first thread above.
              </div>
            )}
          </DndContext>
        </div>
      )}
    </div>
  );

  function row(t: Task) {
    return (
      <TaskRow
        key={t.id}
        task={t}
        autoEdit={t.id === captureId}
        onEditDone={() => setCaptureId((cur) => (cur === t.id ? null : cur))}
        onJump={jump}
        onDefer={defer}
        onComplete={complete}
        onReopen={reopen}
        onDelete={del}
        onBind={bind}
        onRename={rename}
      />
    );
  }
}

function Count({ color, n, label }: { color: string; n: number; label: string }) {
  return (
    <span className="flex items-center gap-1 whitespace-nowrap text-white/60">
      <span className={`h-1.5 w-1.5 rounded-full ${color}`} />
      {n} {label}
    </span>
  );
}

function Group({
  title,
  tasks,
  children,
  hideEmpty,
}: {
  title: string;
  tasks: Task[];
  children: React.ReactNode;
  hideEmpty?: boolean;
}) {
  if (hideEmpty && tasks.length === 0) return null;
  return (
    <div className="mb-1">
      {title && (
        <div className="px-2 pb-0.5 pt-1 text-[10px] font-medium uppercase tracking-wide text-white/35">
          {title}
        </div>
      )}
      <SortableContext items={tasks.map((t) => t.id)} strategy={verticalListSortingStrategy}>
        {children}
      </SortableContext>
    </div>
  );
}
