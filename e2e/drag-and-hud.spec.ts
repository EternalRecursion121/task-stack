import { expect, test, type Page } from "@playwright/test";

interface SeedTask {
  id: string;
  title: string;
  state: "active" | "done";
  project: string | null;
  target: null;
  badge: null;
  notes: null;
  sort: number;
  created_at: number;
  updated_at: number;
  completed_at: number | null;
}

/**
 * Inject a minimal Tauri v2 IPC mock (`window.__TAURI_INTERNALS__`) before
 * the page loads so the real React app runs inside Chromium against the Vite
 * dev server without a native Tauri binary.
 */
async function installTauriMock(page: Page, initialTasks: SeedTask[]) {
  await page.addInitScript((seedTasks: SeedTask[]) => {
    const tasks: SeedTask[] = structuredClone(seedTasks);
    const settings = {
      corner: "top-right",
      hotkeys: {
        summon: "CmdOrCtrl+Shift+Space",
        capture_scene: "CmdOrCtrl+Alt+Shift+Space",
        capture_workspace: "Alt+Shift+Space",
      },
      jump_mode: "workspace",
      auto_collapse: false,
    };
    const providers = [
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

    const calls: { cmd: string; args: unknown }[] = [];
    const callbacks = new Map<number, (data: unknown) => void>();
    let nextCbId = 1;

    (window as unknown as Record<string, unknown>).__MOCK_CALLS__ = calls;

    (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__ = {
      metadata: {
        currentWindow: { label: "main" },
        currentWebview: { label: "main", windowLabel: "main" },
      },
      transformCallback(callback: (data: unknown) => void, once = false) {
        const id = nextCbId++;
        callbacks.set(id, (data) => {
          if (once) callbacks.delete(id);
          callback(data);
        });
        return id;
      },
      unregisterCallback(id: number) {
        callbacks.delete(id);
      },
      convertFileSrc: (p: string) => p,
      invoke: async (cmd: string, args: Record<string, unknown> = {}) => {
        calls.push({ cmd, args });
        switch (cmd) {
          case "plugin:event|listen":
            return nextCbId++;
          case "plugin:event|unlisten":
            return null;
          case "bootstrap":
            return { tasks: structuredClone(tasks), settings: structuredClone(settings), providers, hotkey_errors: {} };
          case "list_tasks":
            return structuredClone(tasks);
          case "reorder": {
            const ids = args.ids as string[];
            ids.forEach((id, idx) => {
              const found = tasks.find((t) => t.id === id);
              if (found) found.sort = idx;
            });
            return null;
          }
          case "set_state": {
            const t = tasks.find((x) => x.id === args.id);
            if (!t) throw new Error("not found");
            t.state = args.state as "active" | "done";
            t.completed_at = t.state === "done" ? Date.now() : null;
            return structuredClone(t);
          }
          case "set_size":
          case "hide_window":
          case "step_corner":
            return null;
          default:
            return null;
        }
      },
    };
  }, initialTasks);
}

function makeTask(id: string, title: string, state: "active" | "done", sort: number): SeedTask {
  return {
    id,
    title,
    state,
    project: null,
    target: null,
    badge: null,
    notes: null,
    sort,
    created_at: 1000 + sort,
    updated_at: 1000 + sort,
    completed_at: state === "done" ? 2000 : null,
  };
}

/**
 * Seed a list where DONE tasks sit BETWEEN active tasks in the array —
 * exactly what happens when you complete a task mid-list.
 */
function mixedSeed(): SeedTask[] {
  return [
    makeTask("a1", "Alpha task", "active", 0),
    makeTask("d1", "Finished mid-list", "done", 1),
    makeTask("a2", "Beta task", "active", 2),
    makeTask("d2", "Another finished task", "done", 3),
    makeTask("a3", "Gamma task", "active", 4),
  ];
}

async function activeTitles(page: Page): Promise<string[]> {
  // Active rows sit before the Done section button; read visible task titles in order.
  return page.evaluate(() => {
    const spans = Array.from(document.querySelectorAll("div.group span.truncate"));
    return spans.map((el) => el.textContent?.trim() ?? "").filter(Boolean);
  });
}

test("real pointer drag of top active task to bottom sticks past interleaved done tasks", async ({
  page,
}) => {
  await installTauriMock(page, mixedSeed());
  await page.goto("/");

  await expect(page.getByText("Alpha task")).toBeVisible();
  expect(await activeTitles(page)).toEqual(["Alpha task", "Beta task", "Gamma task"]);

  const alpha = page.getByText("Alpha task");
  const gamma = page.getByText("Gamma task");
  const from = await alpha.boundingBox();
  const to = await gamma.boundingBox();
  if (!from || !to) throw new Error("missing bounding boxes");

  // Perform a real pointer drag exceeding @dnd-kit PointerSensor's 6px activation distance.
  const startX = from.x + from.width / 2;
  const startY = from.y + from.height / 2;
  const endY = to.y + to.height / 2 + 12;

  await page.mouse.move(startX, startY);
  await page.mouse.down();
  // Move in steps so @dnd-kit detects activation and updates sortable collision targets.
  for (let i = 1; i <= 10; i++) {
    await page.mouse.move(startX, startY + ((endY - startY) * i) / 10, { steps: 2 });
  }
  await page.mouse.up();

  // The moved task must stay at the bottom and NOT bounce back above Beta/Gamma!
  await expect
    .poll(() => activeTitles(page), { timeout: 5_000 })
    .toEqual(["Beta task", "Gamma task", "Alpha task"]);
});

test("defer drops top active task to the bottom even with interleaved done tasks", async ({
  page,
}) => {
  await installTauriMock(page, mixedSeed());
  await page.goto("/");

  await expect(page.getByText("Alpha task")).toBeVisible();
  const alphaRow = page.locator("div.group", { hasText: "Alpha task" });
  await alphaRow.hover();
  await alphaRow.getByTitle("Defer — send to the bottom").click();

  await expect
    .poll(() => activeTitles(page), { timeout: 5_000 })
    .toEqual(["Beta task", "Gamma task", "Alpha task"]);
});

test("collapse/expand panel and toggle Done section", async ({ page }) => {
  await installTauriMock(page, mixedSeed());
  await page.goto("/");

  await expect(page.getByText("Alpha task")).toBeVisible();
  await expect(page.getByText("Finished mid-list")).not.toBeVisible();

  // Open Done section
  await page.getByRole("button", { name: /Done · 2/ }).click();
  await expect(page.getByText("Finished mid-list")).toBeVisible();
  await expect(page.getByText("Another finished task")).toBeVisible();

  // Collapse the panel to the compact pill
  await page.getByTitle("Collapse").click();
  await expect(page.getByText("Alpha task")).not.toBeVisible();
  await expect(page.getByText("3 active")).toBeVisible();

  // Expand again
  await page.getByTitle("Expand").click();
  await expect(page.getByText("Alpha task")).toBeVisible();
});
