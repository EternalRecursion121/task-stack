import { describe, expect, it } from "vitest";
import fc from "fast-check";
import { arrayMove } from "@dnd-kit/sortable";
import {
  deferTaskInGroup,
  formatBadge,
  parseQuickAdd,
  reorderGroup,
  stepCorner,
} from "./tasks";
import { buildBugReportUrl, FEEDBACK_URL } from "./feedback";
import type { Corner, Direction, Task, TaskState } from "../types";

function makeTask(id: string, state: TaskState, sort = 0): Task {
  return {
    id,
    title: `Task ${id}`,
    state,
    project: null,
    target: null,
    badge: null,
    notes: null,
    sort,
    created_at: 1000,
    updated_at: 1000,
    completed_at: state === "done" ? 2000 : null,
  };
}

describe("reorderGroup", () => {
  it("moves an active task past interleaved done tasks to the bottom", () => {
    const tasks = [
      makeTask("a1", "active", 0),
      makeTask("d1", "done", 1),
      makeTask("a2", "active", 2),
      makeTask("d2", "done", 3),
      makeTask("a3", "active", 4),
    ];

    const active = tasks.filter((t) => t.state === "active");
    const reordered = arrayMove(active, 0, 2); // a1 -> bottom
    const next = reorderGroup(tasks, reordered);

    expect(next.filter((t) => t.state === "active").map((t) => t.id)).toEqual(["a2", "a3", "a1"]);
    // Done tasks remain in their exact order and positions.
    expect(next.filter((t) => t.state === "done").map((t) => t.id)).toEqual(["d1", "d2"]);
    expect(next[1].id).toBe("d1");
    expect(next[3].id).toBe("d2");
    // Updated sort fields match 0..n-1.
    expect(next.filter((t) => t.state === "active").map((t) => t.sort)).toEqual([0, 1, 2]);
  });

  it("satisfies random reorder property across mixed active/done lists (fast-check)", () => {
    const taskListArb = fc
      .array(fc.constantFrom<TaskState>("active", "done"), { minLength: 2, maxLength: 20 })
      .map((states) => states.map((s, idx) => makeTask(`t${idx}`, s, idx)));

    fc.assert(
      fc.property(
        taskListArb,
        fc.constantFrom<TaskState>("active", "done"),
        fc.nat(),
        fc.nat(),
        (tasks, groupState, fromSeed, toSeed) => {
          const group = tasks.filter((t) => t.state === groupState);
          if (group.length < 2) return;

          const from = fromSeed % group.length;
          const to = toSeed % group.length;
          const expectedGroup = arrayMove(group, from, to);

          const next = reorderGroup(tasks, expectedGroup);

          // 1. Exact same set of tasks (no duplicates, no drops).
          expect(next.length).toBe(tasks.length);
          expect(new Set(next.map((t) => t.id))).toEqual(new Set(tasks.map((t) => t.id)));

          // 2. Moved group appears in the exact requested order.
          expect(next.filter((t) => t.state === groupState).map((t) => t.id)).toEqual(
            expectedGroup.map((t) => t.id),
          );

          // 3. The other group is completely untouched in order and indices.
          const otherState: TaskState = groupState === "active" ? "done" : "active";
          expect(next.filter((t) => t.state === otherState).map((t) => t.id)).toEqual(
            tasks.filter((t) => t.state === otherState).map((t) => t.id),
          );
          tasks.forEach((t, idx) => {
            if (t.state === otherState) {
              expect(next[idx].id).toBe(t.id);
            }
          });
        },
      ),
      { numRuns: 1000 },
    );
  });
});

describe("deferTaskInGroup", () => {
  it("drops an active task to the bottom past interleaved done tasks", () => {
    const tasks = [
      makeTask("a1", "active", 0),
      makeTask("d1", "done", 1),
      makeTask("a2", "active", 2),
      makeTask("a3", "active", 3),
    ];

    const res = deferTaskInGroup(tasks, "a1");
    expect(res).not.toBeNull();
    expect(res!.reorderedIds).toEqual(["a2", "a3", "a1"]);
    expect(res!.nextTasks.filter((t) => t.state === "active").map((t) => t.id)).toEqual([
      "a2",
      "a3",
      "a1",
    ]);
  });

  it("returns null for done or missing task ids", () => {
    const tasks = [makeTask("a1", "active", 0), makeTask("d1", "done", 1)];
    expect(deferTaskInGroup(tasks, "d1")).toBeNull();
    expect(deferTaskInGroup(tasks, "missing")).toBeNull();
  });
});

describe("parseQuickAdd", () => {
  it("extracts first #project tag and preserves title", () => {
    expect(parseQuickAdd("   ")).toBeNull();
    expect(parseQuickAdd("Ship release #core")).toEqual({
      title: "Ship release",
      project: "core",
    });
    expect(parseQuickAdd("#onlytag")).toEqual({
      title: "#onlytag",
      project: "onlytag",
    });
    expect(parseQuickAdd("Fix # bug")).toEqual({
      title: "Fix # bug",
      project: null,
    });
    expect(parseQuickAdd("First #one and #two")).toEqual({
      title: "First and #two",
      project: "one",
    });
  });
});

describe("stepCorner", () => {
  const ALL_CORNERS: Corner[] = ["top-left", "top-right", "bottom-left", "bottom-right"];
  const ALL_DIRS: Direction[] = ["left", "right", "up", "down"];

  it("always stays inside the four corners and is idempotent when repeated", () => {
    fc.assert(
      fc.property(
        fc.constantFrom(...ALL_CORNERS),
        fc.constantFrom(...ALL_DIRS),
        (corner, dir) => {
          const once = stepCorner(corner, dir);
          const twice = stepCorner(once, dir);
          expect(ALL_CORNERS).toContain(once);
          expect(twice).toBe(once);
        },
      ),
    );
  });
});

describe("formatBadge", () => {
  it("formats valid badges and drops empty labels", () => {
    expect(formatBadge(null)).toBeNull();
    expect(formatBadge({ glyph: "▭", label: "   ", tooltip: null })).toBeNull();
    expect(
      formatBadge({
        glyph: " ⧉ 2 ",
        label: " 1 · 2 ",
        tooltip: " Scene ",
      }),
    ).toEqual({
      glyph: "⧉ 2",
      label: "1 · 2",
      tooltip: "Scene",
    });
    expect(formatBadge({ glyph: "", label: "example.com", tooltip: null })).toEqual({
      glyph: null,
      label: "example.com",
      tooltip: undefined,
    });
  });
});

describe("feedback URLs", () => {
  it("builds feedback chooser and prefilled bug report URLs safely", () => {
    expect(FEEDBACK_URL).toBe(
      "https://github.com/EternalRecursion121/task-stack/issues/new/choose",
    );
    expect(buildBugReportUrl(null)).toBe(
      "https://github.com/EternalRecursion121/task-stack/issues/new?template=bug_report.yml",
    );
    const url = new URL(
      buildBugReportUrl({ app_version: "0.1.0", os_version: "macOS 15.3" }),
    );
    expect(url.origin + url.pathname).toBe(
      "https://github.com/EternalRecursion121/task-stack/issues/new",
    );
    expect(url.searchParams.get("template")).toBe("bug_report.yml");
    expect(url.searchParams.get("app_version")).toBe("0.1.0");
    expect(url.searchParams.get("macos_version")).toBe("macOS 15.3");
  });
});
