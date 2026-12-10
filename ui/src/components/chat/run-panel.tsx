/**
 * The composer's run panel: how the next message runs, in one narrow column
 * that grows out of the run chip. On top what is picked most, the providers
 * and their models; below, three quiet rows (Permissions, Effort, Usage),
 * each opening in place to its choices. Settings and Workflows keep the
 * wide three-column UnifiedModelPicker.
 */
import { useEffect, useLayoutEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { Check, ChevronRight, Gauge, Lock } from "lucide-react";
import { useServerFeature } from "@/lib/features/server-features";
import { claimEscape } from "@/hooks/use-escape-to-stop";
import { ProviderLogo } from "@/components/ui/provider-logo";
import { resolveDispatchTool, type PickerGroup, type PickerModel } from "@/lib/picker-groups";
import type { PermMode } from "@/lib/providers-api";
import { useBypassPermissions, modeAllowed, openBypassSetting } from "@/lib/bypass-permissions";
import type { Effort } from "./unified-model-picker";
import { modeLook, MODE_WORD } from "./mode-look";
import { UsageRing } from "./composer-limits";

const EFFORT_LABELS: Record<string, string> = {
  minimal: "Minimal", low: "Low", medium: "Medium", high: "High", xhigh: "Extra high", max: "Max", ultra_code: "Ultracode",
};
/** Auto asks every routed model for the session's effort, so it offers the whole ladder. */
const AUTO_LEVELS = ["low", "medium", "high", "xhigh", "max", "ultra_code"];
const capToSession = (lvl: string): string => (lvl === "xhigh" ? "extra_high" : lvl);
const sessionToCap = (e: string): string => (e === "extra_high" ? "xhigh" : e);

/** A segmented control whose highlight slides to the picked option. */
export function Seg<T extends string>({ options, value, onPick, label }: {
  options: Array<{ id: T; label: ReactNode; title?: string; locked?: boolean; tone?: string }>;
  value: T | null;
  onPick: (id: T, locked: boolean) => void;
  label: string;
}) {
  const wrap = useRef<HTMLDivElement>(null);
  const [thumb, setThumb] = useState<{ x: number; w: number } | null>(null);
  useLayoutEffect(() => {
    const el = wrap.current?.querySelector<HTMLElement>("[data-on]");
    setThumb(el ? { x: el.offsetLeft, w: el.offsetWidth } : null);
  }, [value, options.length]);
  return (
    <div ref={wrap} className="rp-seg" role="radiogroup" aria-label={label}>
      {thumb && <span className="rp-seg__thumb" style={{ transform: `translateX(${thumb.x}px)`, width: thumb.w }} />}
      {options.map((o) => (
        <button key={o.id} type="button" role="radio" aria-checked={o.id === value} title={o.title}
          data-on={o.id === value ? "" : undefined}
          className={`rp-seg__opt${o.id === value ? " is-on" : ""}${o.locked ? " is-locked" : ""}${o.tone ? ` tone-${o.tone}` : ""}`}
          onMouseDown={(e) => e.preventDefault()} onClick={() => onPick(o.id, !!o.locked)}>
          {o.label}
        </button>
      ))}
    </div>
  );
}

type Row = "perm" | "effort" | "usage";

export function RunPanel({
  tool, model, effort, groups: allGroups, onPickModel, onPickEffort, onClose, providerLock,
  modes, mode, onPickMode, modeCap = null, usage, usageInfo,
}: {
  tool: string;
  model: string | null;
  effort: Effort;
  groups: PickerGroup[];
  onPickModel: (groupId: string, modelId: string) => void;
  onPickEffort: (effort: Effort) => void;
  onClose: () => void;
  /** Set when the session can't move to another provider (the tooltip says why). */
  providerLock?: string;
  /** The session's permission modes, the one in use, and switching. */
  modes?: PermMode[];
  mode?: string;
  onPickMode?: (id: string) => void;
  /** A server session's cap: a mode its server's policy doesn't allow is
   *  off, with why. */
  modeCap?: { allowed: (mode: string) => boolean; reason: string | null } | null;
  /** The usage limits rows (UsageRows), shown when the Usage row opens. */
  usage?: ReactNode;
  /** The tightest limit, for the Usage row's ring and figure. */
  usageInfo?: { peak: number; limited: boolean; known: boolean };
}) {
  const autoRouting = useServerFeature("auto_routing");
  const bypassAllowed = useBypassPermissions((s) => s.allowed);
  /** Whether the server's policy turns mode `id` off; never the one in use. */
  const offOnServer = (id: string) => !!modeCap && !modeCap.allowed(id) && id !== mode;
  const groups = useMemo(() => (autoRouting ? allGroups : allGroups.filter((g) => g.id !== "auto")), [allGroups, autoRouting]);
  const isAuto = tool === "auto";

  const initialGroup = useMemo(() => {
    if (isAuto && groups.some((g) => g.id === "auto")) return "auto";
    const owns = (g: PickerGroup) => !!model && g.models.some((m) => m.id === model);
    return (groups.find((g) => resolveDispatchTool(g.id) === tool && owns(g)) ?? groups.find(owns) ?? groups.find((g) => g.id === tool) ?? groups[0])?.id ?? "";
  }, [groups, tool, model, isAuto]);
  const [groupId, setGroupId] = useState(initialGroup);
  const group = groups.find((g) => g.id === groupId) ?? groups[0];
  const lockedOut = (g: PickerGroup) => providerLock !== undefined && (g.id === "auto" ? !isAuto : resolveDispatchTool(g.id) !== tool);

  const activeModel: PickerModel | undefined = useMemo(() => {
    for (const g of groups) { const m = g.models.find((x) => x.id === model); if (m) return m; }
    return undefined;
  }, [groups, model]);
  const eff = isAuto ? { kind: "levels" as const, levels: AUTO_LEVELS } : (activeModel?.effort ?? { kind: "none" as const });
  const levels = eff.kind === "levels" || eff.kind === "thinking_level" ? eff.levels : [];

  const [row, setRow] = useState<Row | null>(null);
  const toggle = (r: Row) => setRow((cur) => (cur === r ? null : r));

  // Leaving plays the panel's shrink before it unmounts.
  const [leaving, setLeaving] = useState(false);
  const leave = useRef(onClose);
  useEffect(() => { leave.current = onClose; }, [onClose]);
  const close = () => { setLeaving(true); window.setTimeout(() => leave.current(), 120); };

  const rootRef = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const onDown = (e: MouseEvent) => {
      const t = e.target as Element | null;
      if (t?.closest?.("[data-model-trigger]")) return;
      if (!rootRef.current?.contains(e.target as Node)) close();
    };
    const onKey = (e: KeyboardEvent) => { if (e.key === "Escape") { claimEscape(e); close(); } };
    document.addEventListener("mousedown", onDown, true);
    document.addEventListener("keydown", onKey);
    return () => { document.removeEventListener("mousedown", onDown, true); document.removeEventListener("keydown", onKey); };
  }, []);

  // Sit right above the chip, its left edge on the chip's.
  const [left, setLeft] = useState(0);
  useLayoutEffect(() => {
    const el = rootRef.current;
    const host = el?.offsetParent as HTMLElement | null;
    const chip = host?.querySelector<HTMLElement>("[data-model-trigger]");
    if (!el || !host || !chip) return;
    const x = chip.getBoundingClientRect().left - host.getBoundingClientRect().left - 4;
    setLeft(Math.max(0, Math.min(x, host.clientWidth - el.offsetWidth)));
  }, []);

  const models = group?.models ?? [];
  const groupLocked = !!group && lockedOut(group);
  const modeShown = modes && mode ? (modes.some((m) => m.id === mode) ? mode : modes[0]?.id) : undefined;
  const modeL = modeShown ? modeLook(modeShown) : null;
  const effId = sessionToCap(effort);

  return (
    <div ref={rootRef} role="menu" aria-label="How the message runs" className={`rp${leaving ? " is-leaving" : ""}`} style={{ left }}>
      {/* Providers and their models: what is picked most. */}
      <div className="rp-provs" role="tablist" aria-label="Providers">
        {groups.map((g) => {
          const locked = lockedOut(g);
          const on = g.id === group?.id;
          return (
            <button key={g.id} type="button" role="tab" aria-selected={on} disabled={locked} title={locked ? providerLock : undefined}
              className={`rp-prov${on ? " is-on" : ""}`}
              onMouseEnter={locked ? undefined : () => setGroupId(g.id)}
              onMouseDown={(e) => e.preventDefault()}
              onClick={locked ? undefined : () => (g.id === "auto" ? onPickModel("auto", "auto") : setGroupId(g.id))}>
              <ProviderLogo tool={resolveDispatchTool(g.id)} size={13} />
              <span>{g.label}</span>
            </button>
          );
        })}
      </div>
      {group?.id === "auto" ? (
        <div className="rp-note">{group.subtitle ?? "Picks the best model for each message."}</div>
      ) : (
        <div className="rp-models" role="listbox" aria-label="Models" key={group?.id}>
          {models.map((m) => {
            const on = m.id === model && !isAuto && resolveDispatchTool(group!.id) === tool;
            // Catalog-retired models stay listed, but can't be picked.
            const retired = m.active === false;
            const off = retired || groupLocked;
            return (
              <button key={m.id} type="button" role="option" aria-selected={on} aria-label={m.label}
                disabled={off} title={retired ? "Retired — no longer available" : groupLocked ? providerLock : undefined}
                className={`rp-model${on ? " is-on" : ""}`}
                onMouseDown={(e) => e.preventDefault()} onClick={off ? undefined : () => onPickModel(group!.id, m.id)}>
                <span className="rp-model__name">{m.label}</span>
                {m.ctx && <span className="rp-model__ctx">{m.ctx}</span>}
                <span className="rp-model__check">{on && <Check size={13} strokeWidth={2.2} />}</span>
              </button>
            );
          })}
        </div>
      )}

      {/* Three quiet rows; each opens in place. */}
      <div className="rp-rows">
        {modes && modes.length > 1 && modeL && onPickMode && (
          <div className={`rp-row${row === "perm" ? " is-open" : ""}`}>
            <button type="button" className="rp-row__head" aria-expanded={row === "perm"} onMouseDown={(e) => e.preventDefault()} onClick={() => toggle("perm")}>
              <modeL.Icon size={14} strokeWidth={1.9} className={`rp-row__icon tone-${modeL.tone}`} />
              <span className="rp-row__label">Permissions</span>
              <span className="rp-row__value">{MODE_WORD[modeShown!] ?? modes.find((m) => m.id === modeShown)?.label}</span>
              <ChevronRight size={13} strokeWidth={2} className="rp-row__chev" />
            </button>
            <div className="rp-row__body"><div className="rp-row__inner">
              <Seg
                label="Permission mode"
                value={modeShown ?? null}
                options={modes.map((m) => {
                  const capped = offOnServer(m.id);
                  const locked = capped || (!modeAllowed(m.id, bypassAllowed) && m.id !== modeShown);
                  return { id: m.id, title: capped ? `${m.label}: ${modeCap?.reason ?? ""}` : locked ? `${m.label}: turned off. Allow it in Settings → General → Permissions.` : m.label, locked, tone: modeLook(m.id).tone,
                    label: <>{locked && <Lock size={10} strokeWidth={2.2} />}{MODE_WORD[m.id] ?? m.label.split(/\s+/)[0]}</> };
                })}
                onPick={(id, locked) => { if (offOnServer(id)) return; if (locked) { openBypassSetting(); return; } onPickMode(id); }}
              />
              <div className="rp-row__hint">{modeCap?.reason ?? "Shift+Tab switches from the message box"}</div>
            </div></div>
          </div>
        )}
        {levels.length > 0 && (
          <div className={`rp-row${row === "effort" ? " is-open" : ""}`}>
            <button type="button" className="rp-row__head" aria-expanded={row === "effort"} onMouseDown={(e) => e.preventDefault()} onClick={() => toggle("effort")}>
              <Gauge size={14} strokeWidth={1.9} className="rp-row__icon" />
              <span className="rp-row__label">Effort</span>
              <span className="rp-row__value">{EFFORT_LABELS[effId] ?? effId}</span>
              <ChevronRight size={13} strokeWidth={2} className="rp-row__chev" />
            </button>
            <div className="rp-row__body"><div className="rp-row__inner">
              <Seg
                label="Effort"
                value={levels.includes(effId) ? effId : null}
                options={levels.map((l) => ({ id: l, label: EFFORT_LABELS[l] ?? l }))}
                onPick={(id) => onPickEffort(capToSession(id) as Effort)}
              />
            </div></div>
          </div>
        )}
        {usage && usageInfo?.known && (
          <div className={`rp-row${row === "usage" ? " is-open" : ""}`}>
            <button type="button" className="rp-row__head" aria-expanded={row === "usage"} onMouseDown={(e) => e.preventDefault()} onClick={() => toggle("usage")}>
              <span className="rp-row__icon"><UsageRing peak={usageInfo.peak} limited={usageInfo.limited} size={14} /></span>
              <span className="rp-row__label">Usage</span>
              <span className="rp-row__value">{usageInfo.peak}%</span>
              <ChevronRight size={13} strokeWidth={2} className="rp-row__chev" />
            </button>
            <div className="rp-row__body"><div className="rp-row__inner">{usage}</div></div>
          </div>
        )}
      </div>
    </div>
  );
}
