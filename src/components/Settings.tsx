import { useEffect, useState } from "react";
import { api } from "../api";
import { buildBugReportUrl, FEEDBACK_URL } from "../logic/feedback";
import type {
  AppInfo,
  Corner,
  HotkeyAction,
  HotkeyErrors,
  JumpMode,
  ProviderInfo,
  Settings as SettingsT,
  SettingsPatch,
} from "../types";

interface Props {
  settings: SettingsT;
  hotkeyErrors: HotkeyErrors;
  providers: ProviderInfo[];
  appInfo: AppInfo | null;
  onUpdateSettings: (patch: SettingsPatch) => Promise<void>;
  onProvidersChange: (providers: ProviderInfo[]) => void;
  onClose: () => void;
}

const CORNERS: readonly (readonly [Corner, string])[] = [
  ["top-left", "↖"],
  ["top-right", "↗"],
  ["bottom-left", "↙"],
  ["bottom-right", "↘"],
];

const HOTKEY_FIELDS: readonly {
  action: HotkeyAction;
  label: string;
  placeholder?: string;
}[] = [
  { action: "summon", label: "Global hotkey" },
  { action: "capture_scene", label: "Capture scene (all monitors)", placeholder: "off" },
  { action: "capture_workspace", label: "Capture workspace (focused)", placeholder: "off" },
];

export default function Settings({
  settings,
  hotkeyErrors,
  providers,
  appInfo,
  onUpdateSettings,
  onProvidersChange,
  onClose,
}: Props) {
  const [autostart, setAutostart] = useState(false);
  const [hotkeyDrafts, setHotkeyDrafts] = useState<Record<HotkeyAction, string>>(settings.hotkeys);
  const [editError, setEditError] = useState<Partial<Record<HotkeyAction, string>>>({});

  useEffect(() => {
    setHotkeyDrafts(settings.hotkeys);
  }, [settings.hotkeys]);

  useEffect(() => {
    api.getAutostart().then(setAutostart).catch(() => {});
  }, []);

  const commitHotkey = async (action: HotkeyAction) => {
    const next = hotkeyDrafts[action].trim();
    const current = settings.hotkeys[action] ?? "";
    if (next === current) {
      setEditError((prev) => ({ ...prev, [action]: undefined }));
      return;
    }
    try {
      await onUpdateSettings({ hotkeys: { [action]: next } });
      setEditError((prev) => ({ ...prev, [action]: undefined }));
    } catch (err) {
      setHotkeyDrafts((prev) => ({ ...prev, [action]: current }));
      setEditError((prev) => ({ ...prev, [action]: String(err) }));
    }
  };

  return (
    <div className="px-3 pb-3">
      <div className="mb-2 flex items-center justify-between">
        <span className="text-[11px] font-medium uppercase tracking-wide text-white/45">
          Settings
        </span>
        <button
          onClick={onClose}
          className="rounded px-1.5 text-white/55 hover:bg-white/10 hover:text-white"
        >
          done
        </button>
      </div>

      <Field label="Corner">
        <div className="flex gap-1">
          {CORNERS.map(([key, glyph]) => (
            <button
              key={key}
              onClick={() => {
                onUpdateSettings({ corner: key }).catch(() => {});
              }}
              className={`flex h-7 w-7 items-center justify-center rounded-md text-sm
                ${settings.corner === key ? "bg-white/20 text-white" : "bg-white/[0.06] text-white/55 hover:bg-white/10"}`}
            >
              {glyph}
            </button>
          ))}
        </div>
      </Field>

      {HOTKEY_FIELDS.map(({ action, label, placeholder }) => {
        const errMsg = editError[action] ?? hotkeyErrors[action];
        return (
          <div key={action}>
            <Field label={label}>
              <input
                value={hotkeyDrafts[action] ?? ""}
                onChange={(e) =>
                  setHotkeyDrafts((prev) => ({ ...prev, [action]: e.target.value }))
                }
                onBlur={() => {
                  commitHotkey(action);
                }}
                onKeyDown={(e) => {
                  if (e.key === "Enter") (e.target as HTMLInputElement).blur();
                }}
                spellCheck={false}
                placeholder={placeholder}
                className="w-40 rounded bg-white/[0.06] px-2 py-1 text-right text-[12px] outline-none focus:bg-white/10 placeholder:text-white/30"
              />
            </Field>
            {errMsg && (
              <div className="-mt-1 pb-1 text-right text-[10px] text-amber-300/80">{errMsg}</div>
            )}
          </div>
        );
      })}

      <Field label="Click jumps by">
        <Toggle<JumpMode>
          options={[
            ["workspace", "focus"],
            ["summon", "pull here"],
          ]}
          value={settings.jump_mode}
          onChange={(v) => {
            onUpdateSettings({ jump_mode: v }).catch(() => {});
          }}
        />
      </Field>

      <Field label="Auto-collapse on blur">
        <Switch
          on={settings.auto_collapse}
          onChange={(on) => {
            onUpdateSettings({ auto_collapse: on }).catch(() => {});
          }}
        />
      </Field>

      <Field label="Launch at login">
        <Switch
          on={autostart}
          onChange={(on) => {
            api.setAutostart(on).then(() => setAutostart(on)).catch(() => {});
          }}
        />
      </Field>

      <div className="mt-3 space-y-2">
        {providers.map((provider) => (
          <div key={provider.id} className="rounded-md bg-white/[0.04] p-2 text-[11px]">
            <div className="mb-1 flex items-center gap-1.5">
              <span
                className={`h-1.5 w-1.5 rounded-full ${
                  provider.status.health === "ready" ? "bg-emerald-400" : "bg-amber-400"
                }`}
              />
              <span className="text-white/70">
                {provider.name} {provider.status.summary}
              </span>
            </div>
            {provider.status.setup_label && (
              <button
                onClick={() =>
                  api.providerSetup(provider.id).then(onProvidersChange).catch(() => {})
                }
                className="rounded bg-white/10 px-2 py-0.5 text-white/80 hover:bg-white/20"
              >
                {provider.status.setup_label}
              </button>
            )}
            {provider.status.message && (
              <div className="mt-1 text-white/35">{provider.status.message}</div>
            )}
          </div>
        ))}
      </div>

      <div className="mt-3 flex items-center justify-between gap-2 border-t border-white/10 pt-2.5 text-[11px]">
        <div className="flex items-center gap-1">
          <button
            onClick={() => {
              api.openUrl(FEEDBACK_URL).catch(() => {});
            }}
            className="rounded bg-white/[0.08] px-2 py-1 text-white/75 hover:bg-white/15 hover:text-white"
          >
            Send feedback
          </button>
          <button
            onClick={() => {
              api.openUrl(buildBugReportUrl(appInfo)).catch(() => {});
            }}
            className="rounded px-2 py-1 text-white/50 hover:bg-white/10 hover:text-white/85"
          >
            Report a bug
          </button>
        </div>
        <button
          onClick={() => {
            api.quitApp().catch(() => {});
          }}
          className="rounded px-2 py-1 text-red-300/70 hover:bg-red-500/15 hover:text-red-200"
        >
          Quit
        </button>
      </div>
    </div>
  );
}

function Field({ label, children }: { label: string; children: React.ReactNode }) {
  return (
    <div className="flex items-center justify-between py-1.5">
      <span className="text-[12px] text-white/65">{label}</span>
      {children}
    </div>
  );
}

function Switch({ on, onChange }: { on: boolean; onChange: (on: boolean) => void }) {
  return (
    <button
      onClick={() => onChange(!on)}
      className={`relative h-5 w-9 rounded-full transition-colors ${on ? "bg-emerald-500/70" : "bg-white/15"}`}
    >
      <span
        className={`absolute top-0.5 h-4 w-4 rounded-full bg-white transition-all ${on ? "left-[18px]" : "left-0.5"}`}
      />
    </button>
  );
}

function Toggle<T extends string>({
  options,
  value,
  onChange,
}: {
  options: readonly (readonly [T, string])[];
  value: T;
  onChange: (v: T) => void;
}) {
  return (
    <div className="flex rounded-md bg-white/[0.06] p-0.5">
      {options.map(([key, label]) => (
        <button
          key={key}
          onClick={() => onChange(key)}
          className={`rounded px-2 py-0.5 text-[11px] ${
            value === key ? "bg-white/20 text-white" : "text-white/55"
          }`}
        >
          {label}
        </button>
      ))}
    </div>
  );
}
