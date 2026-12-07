import { useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { Loader2, AlertCircle } from "lucide-react";
import { ProviderLogo } from "@/components/ui/provider-logo";
import type { AuthUser } from "@/lib/api";
import { openExternalUrl } from "@/lib/links";
import { LogoMark } from "@/components/brand/logo-mark";
import { LaunchLockup } from "./launch-lockup";
import { LAUNCH, spring } from "./launch-motion";

interface WelcomeScreenProps {
  /** Awaited: the button stays busy until it settles (App loads the model
   *  lists before the main shell). */
  onAuth: (user: AuthUser, token: string, isNew: boolean) => void | Promise<void>;
  /** The first launch: the screen opens with the launch. Otherwise (after a sign-out, say) it simply fades
   *  in as one. */
  intro?: boolean;
  /** Signed in: the screen goes out of focus where it stands, then onLeft. */
  leaving?: boolean;
  onLeft?: () => void;
}

function prefersReducedMotion(): boolean {
  return typeof window !== "undefined" && window.matchMedia?.("(prefers-reduced-motion: reduce)").matches === true;
}

const PROVIDERS = ["claude-code", "codex-cli", "ollama", "kimi-code"] as const;

/** fleetify.dev's legal pages: signing in accepts the Terms of Service, and
 *  the Privacy Policy says what the app and fleetify.dev collect. */
const TERMS_URL = "https://fleetify.dev/legal/terms";
const PRIVACY_URL = "https://fleetify.dev/legal/privacy";

/** A link to a page on fleetify.dev. It opens in the system browser: the
 *  main window doesn't stop a page from another site, so a plain `<a href>`
 *  would load the page in place of the app. */
function LegalLink({ href, children }: { href: string; children: ReactNode }) {
  return (
    <a
      className="no-drag"
      href={href}
      rel="noreferrer"
      onClick={(event) => {
        event.preventDefault();
        openExternalUrl(href);
      }}
      style={{ color: "var(--m-text-2)", textDecoration: "underline", textUnderlineOffset: 2, whiteSpace: "nowrap" }}
    >
      {children}
    </a>
  );
}

/**
 * Welcome — a hero in one order of attention (the lockup, the promise, one line of what it does, a single
 * "Sign in with Fleetify" button) centred in the window, and a footer on the bottom edge (the agents it
 * works with, the legal line).
 *
 * The first launch (`intro`) moves the way Apple's interfaces do: real springs (`spring()`), one timeline,
 * only scale, opacity and blur, and nothing slides across the screen. Fleetify's mark comes in alone,
 * large and centred, rising from a touch smaller with a hint of life under a breath of the brand blue; it
 * rests a moment; then it dissolves towards you, a little larger and softer, as the page comes into focus
 * behind it where it stands: the lockup first, then the promise, the line, the button and the footer, each
 * from a touch smaller and soft to sharp. Built paused before the first paint and started together two
 * frames later, so no frame is lost to the mount.
 *
 * Signing in: window.fleetify.signIn() runs the OAuth 2.1 + PKCE flow (the shell owns the browser, the
 * loopback and the token exchange); on success, control passes to App.tsx via onAuth(user, "", isNew).
 */
export function WelcomeScreen({ onAuth, intro = false, leaving = false, onLeft }: WelcomeScreenProps) {
  const [show, setShow] = useState(intro);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState("");
  const bigRef = useRef<HTMLDivElement>(null);
  const lockupRef = useRef<HTMLDivElement>(null);
  const glowRef = useRef<HTMLDivElement>(null);
  const titleRef = useRef<HTMLHeadingElement>(null);
  const lineRef = useRef<HTMLParagraphElement>(null);
  const ctaRef = useRef<HTMLDivElement>(null);
  const footRef = useRef<HTMLElement>(null);

  useEffect(() => {
    if (intro) return;
    const t = setTimeout(() => setShow(true), 60);
    return () => clearTimeout(t);
  }, [intro]);

  useLayoutEffect(() => {
    const big = bigRef.current, lockup = lockupRef.current;
    if (!intro || !big || !lockup || prefersReducedMotion() || typeof big.animate !== "function") return;
    const enter = spring(0.62, 0.8);    // the large mark arriving: quick, with a hint of overshoot
    const away = spring(0.7, 1);        // the large mark drawing towards you as it dissolves
    const focus = spring(0.62, 0.92);   // the page coming into focus
    const fade = "cubic-bezier(0.2, 0, 0, 1)";
    const outAt = Math.round(enter.duration * 0.6) + LAUNCH.holdMs;
    const pageAt = outAt + LAUNCH.pageAfterMs;
    const anims: Animation[] = [];
    // the large mark: comes in, in the middle of the window; rests; then dissolves towards you, a little
    // larger and softer as it goes. Nothing travels across the screen.
    anims.push(big.animate([{ transform: "scale(0.82)" }, { transform: "none" }], { duration: enter.duration, easing: enter.easing, fill: "both" }));
    anims.push(big.animate([{ opacity: 0 }, { opacity: 1 }], { duration: 420, easing: fade, fill: "both" }));
    anims.push(big.animate([{ transform: "none" }, { transform: `scale(${LAUNCH.awayScale})` }], { delay: outAt, duration: away.duration, easing: away.easing, fill: "forwards" }));
    anims.push(big.animate([{ opacity: 1, filter: "blur(0px)" }, { opacity: 0, filter: "blur(8px)" }], { delay: outAt, duration: 300, easing: "cubic-bezier(0.33, 0, 0.67, 1)", fill: "forwards" }));
    const glow = glowRef.current;
    if (glow) anims.push(glow.animate([
      { offset: 0, opacity: 0, transform: "scale(0.7)", easing: fade },
      { offset: 0.42, opacity: 0.38, transform: "scale(1)", easing: "cubic-bezier(0.4, 0, 0.2, 1)" },
      { offset: 1, opacity: 0, transform: "scale(1.12)" },
    ], { duration: outAt + 520, fill: "both" }));
    // the page: every part comes into focus where it stands, from a touch smaller and soft to sharp, the
    // lockup first and the rest just after it. Nothing slides.
    [lockup, titleRef.current, lineRef.current, ctaRef.current, footRef.current].forEach((el, i) => {
      if (!el) return;
      const delay = pageAt + (i === 0 ? 0 : LAUNCH.restAfterMs + (i - 1) * LAUNCH.cascadeMs);
      anims.push(el.animate([{ transform: `scale(${i === 0 ? 0.92 : 0.97})` }, { transform: "none" }],
        { delay, duration: focus.duration, easing: focus.easing, fill: "backwards" }));
      anims.push(el.animate([{ opacity: 0, filter: "blur(6px)" }, { opacity: 1, filter: "blur(0px)" }],
        { delay, duration: 520, easing: fade, fill: "backwards" }));
    });
    for (const a of anims) a.pause();
    let raf = requestAnimationFrame(() => { raf = requestAnimationFrame(() => { for (const a of anims) a.play(); }); });
    return () => { cancelAnimationFrame(raf); for (const a of anims) a.cancel(); };
  }, [intro]);

  // Leaving, once signed in: every part goes a touch smaller, soft and gone
  // together, the reverse of how it came in, so the next screen can come into
  // focus in the same place. Nothing slides. Called off before it has gone
  // (signed out again), the parts come back as they were, and so does the
  // button, for the next sign-in.
  const onLeftRef = useRef(onLeft);
  useEffect(() => { onLeftRef.current = onLeft; }, [onLeft]);
  const [wasLeaving, setWasLeaving] = useState(leaving);
  if (leaving !== wasLeaving) {
    setWasLeaving(leaving);
    if (!leaving) setLoading(false);
  }
  useEffect(() => {
    if (!leaving) return;
    const parts = [lockupRef.current, titleRef.current, lineRef.current, ctaRef.current, footRef.current].filter(
      (el): el is NonNullable<typeof el> => el !== null && typeof el.animate === "function",
    );
    // Behind another window (the browser the sign-in ran in), the system
    // holds animations and frames back, so nothing is waited on there: the
    // next screen takes over at once, as nobody sees the change anyway.
    if (parts.length === 0 || prefersReducedMotion() || document.visibilityState === "hidden") {
      onLeftRef.current?.();
      return;
    }
    const anims = parts.map((el) => el.animate(
      [{ opacity: 1, filter: "blur(0px)", transform: "none" }, { opacity: 0, filter: "blur(6px)", transform: "scale(0.98)" }],
      { duration: 300, easing: "cubic-bezier(0.4, 0, 1, 1)", fill: "forwards" },
    ));
    let done = false;
    const finish = () => { if (!done) { done = true; onLeftRef.current?.(); } };
    void anims[0]!.finished.then(finish, finish);
    // and never wait on the animation alone: a timer hands over regardless
    const backstop = setTimeout(finish, 380);
    // the exit holds the parts gone (`fill: "forwards"`) until it is cancelled
    return () => { done = true; clearTimeout(backstop); for (const a of anims) a.cancel(); };
  }, [leaving]);

  const handleSignIn = async () => {
    if (loading) return;
    setError("");
    setLoading(true);
    try {
      const result = await window.fleetify?.signIn();
      if (!result?.ok) {
        throw new Error(result?.error ?? "Sign-in failed");
      }
      const u = result.user;
      const user: AuthUser = {
        id: u.sub ?? u.id ?? "",
        name: u.name ?? u.email?.split("@")[0] ?? "",
        email: u.email ?? "",
      };
      // Signed in: the button stays busy while App loads the model lists
      // and the screen goes, rather than flicking back to "Sign in".
      await onAuth(user, "", false);
    } catch (err) {
      setError(err instanceof Error ? err.message : "Something went wrong");
      setLoading(false);
    }
  };

  return (
    <div
      className="drag-region"
      style={{
        height: "100vh",
        width: "100vw",
        display: "grid",
        // the hero takes the room and centres in it; the footer sits on the bottom edge
        gridTemplateRows: "minmax(0, 1fr) auto",
        justifyItems: "center",
        background: "transparent",
        // the system's own type for everything but the lockup, which carries the brand's
        fontFamily: "-apple-system, BlinkMacSystemFont, 'SF Pro Text', 'Segoe UI', system-ui, sans-serif",
        padding: "56px 40px 24px",
        boxSizing: "border-box",
        // leaving: laid over the next screen, which comes in under it
        ...(leaving ? { position: "absolute" as const, inset: 0, pointerEvents: "none" as const } : null),
        opacity: show ? 1 : 0,
        transform: show ? "translateY(0)" : "translateY(8px)",
        transition: intro ? "none" : "opacity 0.7s cubic-bezier(0.16, 1, 0.3, 1), transform 0.7s cubic-bezier(0.16, 1, 0.3, 1)",
      }}
    >
      {intro && <div ref={glowRef} className="launch-glow" aria-hidden="true" />}
      {intro && (
        <div ref={bigRef} className="launch-big" aria-hidden="true">
          <LogoMark size={LAUNCH.fromMark} color="var(--m-text)" />
        </div>
      )}
      {/* The hero, in one order of attention: the lockup first, then the promise, then the one thing to do.
          Centred a touch above the middle, where the eye rests. */}
      <main
        style={{
          display: "flex",
          flexDirection: "column",
          alignItems: "center",
          justifyContent: "center",
          textAlign: "center",
          width: "100%",
          maxWidth: 340,
          paddingBottom: 36,
        }}
      >
        <LaunchLockup lockupRef={lockupRef} style={{ marginBottom: 22 }} />

        <h1
          ref={titleRef}
          style={{
            margin: 0,
            fontSize: 15,
            fontWeight: 500,
            color: "color-mix(in srgb, var(--m-text) 88%, transparent)",
            letterSpacing: "-0.01em",
            lineHeight: 1.4,
          }}
        >
          Think it. Your fleet builds it.
        </h1>

        <p
          ref={lineRef}
          style={{
            margin: "6px 0 0",
            fontSize: 12.5,
            color: "var(--m-text-2)",
            lineHeight: 1.55,
            maxWidth: 300,
            textWrap: "balance",
          }}
        >
          Run every agent side by side. See every move, track every dollar, stay in control.
        </p>

        <div ref={ctaRef} style={{ display: "flex", flexDirection: "column", alignItems: "center" }}>
          <button className="no-drag welcome-cta" onClick={handleSignIn} disabled={loading}>
            {loading ? (
              <>
                <Loader2 size={13} style={{ animation: "spin 1s linear infinite" }} />
                Opening browser…
              </>
            ) : (
              "Sign in with Fleetify"
            )}
          </button>

          {/* Error: alert icon and red text under the button, no banner box */}
          {error && (
            <div role="alert" style={{ display: "flex", alignItems: "center", justifyContent: "center", gap: 8, marginTop: 14, maxWidth: 360 }}>
              <AlertCircle size={13} style={{ color: "#ef4444", flexShrink: 0 }} />
              <span style={{ fontSize: 12.5, color: "#ef4444", textAlign: "left" }}>{error}</span>
            </div>
          )}
        </div>
      </main>

      {/* The footer: the agents it runs, then what signing in accepts */}
      <footer ref={footRef} style={{ display: "flex", flexDirection: "column", alignItems: "center", gap: 12, textAlign: "center" }}>
        <div style={{ display: "flex", alignItems: "center", gap: 12, opacity: 0.75 }}>
          <span style={{ fontSize: 11, color: "var(--m-text-3)" }}>Works with</span>
          <span style={{ display: "flex", alignItems: "center", gap: 11 }}>
            {PROVIDERS.map((tool) => (
              <ProviderLogo key={tool} tool={tool} size={13} />
            ))}
          </span>
          {/* the five above are a sample: it runs many more agents and models */}
          <span style={{ fontSize: 11, color: "var(--m-text-3)" }}>&amp; more</span>
        </div>
        <p style={{ margin: 0, fontSize: 10.5, color: "var(--m-text-3)", lineHeight: 1.5, maxWidth: 480, textWrap: "balance" }}>
          By signing in, you agree to the <LegalLink href={TERMS_URL}>Terms of Service</LegalLink> and
          acknowledge the <LegalLink href={PRIVACY_URL}>Privacy Policy</LegalLink>.
        </p>
      </footer>
    </div>
  );
}
