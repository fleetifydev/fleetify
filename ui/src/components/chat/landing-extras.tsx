import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { Bug, Check, FolderOpen, Plus } from "lucide-react";
import { ProviderLogo } from "@/components/ui/provider-logo";
import { LogoMark } from "@/components/brand/logo-mark";
import { useAgentScanStore } from "@/stores/agent-scan-store";

/** Ways to start on the empty Fleet hub: each puts a first task in the
 *  composer (the `fleet:focus-input` channel), for the user to finish and
 *  send. "Open a project" asks for a folder instead, like the composer's +. */
const STARTS = [
  { id: "project", label: "Open a project", Icon: FolderOpen },
  { id: "bug", label: "Fix a bug", Icon: Bug, text: "Fix the bug where " },
  { id: "feature", label: "Build a feature", Icon: Plus, text: "Build " },
  { id: "review", label: "Review my changes", Icon: Check, text: "Review my uncommitted changes and tell me what to fix." },
] as const;

/** Under the empty hub's composer: ways to start, then the agents this Mac
 *  has, read from the agent scan (Settings → Agents shows the same). */
export function LandingStarts({ onOpenProject }: { onOpenProject: () => void }) {
  return (
    <div className="landing-extras">
      <div className="landing-starts">
        {STARTS.map(({ id, label, Icon, ...rest }) => (
          <button
            key={id}
            type="button"
            className="landing-start"
            onClick={() => {
              if (id === "project") { onOpenProject(); return; }
              const text = "text" in rest ? rest.text : "";
              window.dispatchEvent(new CustomEvent("fleet:focus-input", { detail: { text } }));
            }}
          >
            <Icon size={13} strokeWidth={1.8} aria-hidden />
            {label}
          </button>
        ))}
      </div>
      <LandingAgents />
    </div>
  );
}

/** The coding agents installed on this Mac, the way the app sees them: a
 *  quiet list, not buttons. One that still needs a sign-in says so. Nothing
 *  shows until the scan lands, or when no agent is installed. */
function LandingAgents() {
  const scan = useAgentScanStore((s) => s.scan);
  const status = useAgentScanStore((s) => s.status);
  const refresh = useAgentScanStore((s) => s.refresh);
  useEffect(() => { if (status === "idle") void refresh(); }, [status, refresh]);

  const agents = Object.values(scan).filter((a) => a.installed);
  if (status !== "ready" || agents.length === 0) return null;
  return (
    <div className="landing-agents">
      <p className="landing-agents__label">Your agents</p>
      <ul className="landing-agents__list">
        {agents.map((a) => {
          const signedOut = a.auth_required !== false && !a.authenticated;
          return (
            <li key={a.id} className="landing-agent" data-signed-out={signedOut || undefined}>
              <ProviderLogo tool={a.id} size={14} />
              {a.display_name}
              {signedOut ? <span className="landing-agent__hint">· sign in</span> : null}
            </li>
          );
        })}
      </ul>
    </div>
  );
}

function startTask(id: string, onOpenProject: () => void) {
  if (id === "project") { onOpenProject(); return; }
  const start = STARTS.find((x) => x.id === id);
  const text = start && "text" in start ? start.text : "";
  window.dispatchEvent(new CustomEvent("fleet:focus-input", { detail: { text } }));
}

/** The empty Fleet hub as a map (first launch, no sessions yet): Fleetify in
 *  the middle; on the left, the fleet's members it already has, the agents on
 *  this Mac, joined by solid lines; on the right, the ways to start as dashed
 *  branch tips, the branches that a first task grows into. The composer docks
 *  under it (chat-view.tsx). Once the first agent starts, Fleet's map
 *  (fleet-roots.tsx) takes over and grows its first real branch. */
export function EmptyFleetMap({ onOpenProject }: { onOpenProject: () => void }) {
  const scan = useAgentScanStore((s) => s.scan);
  const status = useAgentScanStore((s) => s.status);
  const refresh = useAgentScanStore((s) => s.refresh);
  useEffect(() => { if (status === "idle") void refresh(); }, [status, refresh]);
  const agents = status === "ready" ? Object.values(scan).filter((a) => a.installed) : [];

  const root = useRef<HTMLDivElement>(null);
  const lock = useRef<HTMLDivElement>(null);
  const left = useRef<HTMLDivElement>(null);
  const right = useRef<HTMLDivElement>(null);
  const [wires, setWires] = useState<{ solid: string; dashed: string }>({ solid: "", dashed: "" });

  // The lines are drawn from where things actually sit, and again whenever the
  // window, the agents or the fonts move them.
  useLayoutEffect(() => {
    const draw = () => {
      const r = root.current, l = lock.current;
      if (!r || !l) return;
      const o = r.getBoundingClientRect(), c = l.getBoundingClientRect();
      const cy = c.top + c.height / 2 - o.top;
      const branch = (side: HTMLDivElement | null, sign: -1 | 1) => {
        if (!side) return "";
        const items = [...side.querySelectorAll<HTMLElement>("[data-node]")];
        if (!items.length) return "";
        const from = sign < 0 ? c.left - o.left - 14 : c.right - o.left + 14;
        const ends = items.map((el) => { const b = el.getBoundingClientRect(); return { x: sign < 0 ? b.right - o.left : b.left - o.left, y: b.top + b.height / 2 - o.top }; });
        const edge = sign < 0 ? Math.max(...ends.map((e) => e.x)) : Math.min(...ends.map((e) => e.x));
        const spine = edge + sign * -28;
        const ys = ends.map((e) => e.y);
        let d = `M${from} ${cy} H${spine} M${spine} ${Math.min(cy, ...ys)} V${Math.max(cy, ...ys)}`;
        for (const e of ends) d += ` M${spine} ${e.y} H${e.x}`;
        return d;
      };
      setWires({ solid: branch(left.current, -1), dashed: branch(right.current, 1) });
    };
    draw();
    const ro = new ResizeObserver(draw);
    if (root.current) ro.observe(root.current);
    void document.fonts?.ready.then(draw);
    return () => ro.disconnect();
  }, [agents.length]);

  return (
    <div ref={root} className="efm">
      <svg className="efm-wires" aria-hidden>
        <path className="efm-wire" d={wires.solid} />
        <path className="efm-wire efm-wire--next" d={wires.dashed} />
      </svg>
      <div className="efm-row">
        <div ref={left} className="efm-side efm-side--left" aria-label="Your agents">
          <p className="efm-label">Your agents</p>
          {agents.length ? agents.map((a, i) => {
            const signedOut = a.auth_required !== false && !a.authenticated;
            return (
              <div key={a.id} data-node className="efm-agent" data-signed-out={signedOut || undefined} style={{ ["--entry-n" as string]: i }}>
                <ProviderLogo tool={a.id} size={16} />
                <span>{a.display_name}</span>
                <small>{signedOut ? "Sign in" : "Ready"}</small>
              </div>
            );
          }) : status === "ready" ? (
            <div data-node className="efm-agent efm-agent--none"><span>No agent installed yet</span><small>Settings → Agents</small></div>
          ) : null}
        </div>
        <div className="efm-core">
          <div ref={lock} className="efm-lockup" role="img" aria-label="Fleetify">
            <LogoMark size={30} color="currentColor" ariaLabel="" />
            <span>Fleetify</span>
          </div>
          <h1 className="sr-only">Talk to Fleetify</h1>
          <p className="efm-line">Talk to Fleetify. It starts the agents, keeps them moving and asks you when it needs you.</p>
        </div>
        <div ref={right} className="efm-side efm-side--right" aria-label="Ways to start">
          {STARTS.map(({ id, label, Icon }, i) => (
            <button key={id} type="button" data-node className="efm-tip" style={{ ["--entry-n" as string]: i }} onClick={() => startTask(id, onOpenProject)}>
              <Icon size={13} strokeWidth={1.8} aria-hidden />
              {label}
            </button>
          ))}
        </div>
      </div>
    </div>
  );
}
