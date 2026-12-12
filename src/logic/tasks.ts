import type { Corner, Direction, TargetBadge, Task } from "../types";

/**
 * Place `reordered` tasks back into the exact slots currently occupied by that
 * group in `tasks`, updating each moved task's `sort` index (`0..n-1`) to match
 * what the SQLite `reorder` transaction writes.
 *
 * Unlike `Array.prototype.sort` with a comparator returning 0 for other groups
 * (which is non-transitive and prevents moved tasks from passing interleaved
 * done tasks), slot replacement is O(n) and always produces the exact group order.
 */
export function reorderGroup(tasks: readonly Task[], reordered: readonly Task[]): Task[] {
  const updated = reordered.map((t, index) => ({ ...t, sort: index }));
  const groupIds = new Set(updated.map((t) => t.id));
  let k = 0;
  return tasks.map((t) => (groupIds.has(t.id) ? updated[k++] : t));
}

/**
 * Drop an active task to the bottom of the active queue.
 * Returns `null` if the task is not found in the active group.
 */
export function deferTaskInGroup(
  tasks: readonly Task[],
  taskId: string,
): { nextTasks: Task[]; reorderedIds: string[] } | null {
  const active = tasks.filter((t) => t.state === "active");
  const target = active.find((t) => t.id === taskId);
  if (!target) return null;
  const reordered = [...active.filter((t) => t.id !== taskId), target];
  return {
    nextTasks: reorderGroup(tasks, reordered),
    reorderedIds: reordered.map((t) => t.id),
  };
}

/**
 * Parse quick-add input like `"fix auth #infra"` into `{ title, project }`.
 * Returns `null` when empty or whitespace-only.
 */
export function parseQuickAdd(raw: string): { title: string; project: string | null } | null {
  const trimmed = raw.trim();
  if (!trimmed) return null;

  let project: string | null = null;
  const parts: string[] = [];
  for (const token of trimmed.split(/\s+/)) {
    if (project === null && token.startsWith("#") && token.length > 1) {
      project = token.slice(1);
    } else {
      parts.push(token);
    }
  }

  const title = parts.length > 0 ? parts.join(" ") : trimmed;
  return { title, project };
}

/**
 * Step a screen corner one edge in a cardinal direction without changing the
 * orthogonal axis.
 */
export function stepCorner(corner: Corner, dir: Direction): Corner {
  const [v, h] = corner.split("-") as ["top" | "bottom", "left" | "right"];
  switch (dir) {
    case "left":
      return `${v}-left`;
    case "right":
      return `${v}-right`;
    case "up":
      return `top-${h}`;
    case "down":
      return `bottom-${h}`;
  }
}

/**
 * Normalize a provider badge for display in `TaskRow`.
 */
export function formatBadge(
  badge: TargetBadge | null,
): { glyph: string | null; label: string; tooltip: string | undefined } | null {
  if (!badge) return null;
  const label = badge.label.trim();
  if (!label) return null;
  const glyph = badge.glyph?.trim() || null;
  const tooltip = badge.tooltip?.trim() || undefined;
  return { glyph, label, tooltip };
}
