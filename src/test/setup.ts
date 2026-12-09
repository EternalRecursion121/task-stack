import "@testing-library/jest-dom/vitest";

// jsdom does not implement ResizeObserver; provide a minimal no-op stub for layout effects.
if (typeof globalThis.ResizeObserver === "undefined") {
  globalThis.ResizeObserver = class ResizeObserver {
    observe() {}
    unobserve() {}
    disconnect() {}
  };
}
