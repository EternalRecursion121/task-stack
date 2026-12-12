import type { AppInfo } from "../types";

export const REPO_ISSUES_URL = "https://github.com/EternalRecursion121/task-stack/issues";
export const FEEDBACK_URL = `${REPO_ISSUES_URL}/new/choose`;

/**
 * Build a GitHub Issue Form URL for bug reports, prefilling `app_version` and
 * `macos_version` query parameters (matching `.github/ISSUE_TEMPLATE/bug_report.yml`).
 */
export function buildBugReportUrl(info: AppInfo | null): string {
  const params = new URLSearchParams({ template: "bug_report.yml" });
  if (info?.app_version?.trim()) {
    params.set("app_version", info.app_version.trim());
  }
  if (info?.os_version?.trim()) {
    params.set("macos_version", info.os_version.trim());
  }
  return `${REPO_ISSUES_URL}/new?${params.toString()}`;
}
