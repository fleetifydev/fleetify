/* ── Router marks for Settings → Routers ── */

import { Cable } from "lucide-react";

import { LogoMark } from "@/components/brand/logo-mark";
import { ImgIcon, MaskIcon } from "@/components/ui/provider-logo";
import cloudflareIcon from "@/components/ui/agent-icons/cloudflare.svg";
// OpenRouter's and Vercel's single-colour marks are lobehub's
// (@lobehub/icons-static-svg 1.107.0), drawn through <MaskIcon> so they
// take the theme's text colour. Requesty's, Portkey's and Weave's are their
// GitHub organisations' marks. Not Diamond's is its mark (a hook and a
// diamond) redrawn with strokes that hold at 22px: its own lines are a
// pixel wide. LiteLLM brands itself with the 🚅 emoji, drawn as text in
// the system's emoji font.
import notDiamondIcon from "@/components/ui/router-icons/notdiamond.svg";
import openRouterIcon from "@/components/ui/router-icons/openrouter.svg";
import portkeyIcon from "@/components/ui/router-icons/portkey.png";
import requestyIcon from "@/components/ui/router-icons/requesty.png";
import vercelIcon from "@/components/ui/router-icons/vercel.svg";
import weaveIcon from "@/components/ui/router-icons/weave.png";

/** A router's mark, `size` pixels square. */
export function RouterLogo({ id, name, size = 22 }: { id: string; name: string; size?: number }) {
  switch (id) {
    case "builtin":
      return <LogoMark size={size} ariaLabel={name} />;
    case "notdiamond":
      return <MaskIcon src={notDiamondIcon} size={size} label={name} />;
    case "openrouter":
      return <MaskIcon src={openRouterIcon} size={size} label={name} />;
    case "vercel":
      return <MaskIcon src={vercelIcon} size={size} label={name} />;
    case "requesty":
      return <ImgIcon src={requestyIcon} size={size} label={name} />;
    case "portkey":
      return <ImgIcon src={portkeyIcon} size={size} label={name} />;
    case "cloudflare":
      return <ImgIcon src={cloudflareIcon} size={size} label={name} />;
    case "weave":
      // An app-icon tile: rounded like one.
      return (
        <span style={{ display: "inline-flex", borderRadius: size * 0.24, overflow: "hidden", flexShrink: 0 }}>
          <ImgIcon src={weaveIcon} size={size} label={name} />
        </span>
      );
    case "litellm":
      return (
        <span
          role="img"
          aria-label={name}
          style={{
            display: "inline-flex",
            alignItems: "center",
            justifyContent: "center",
            width: size,
            height: size,
            flexShrink: 0,
            fontSize: Math.round(size * 0.8),
            lineHeight: 1,
          }}
        >
          🚅
        </span>
      );
    case "direct":
      return <Cable size={Math.round(size * 0.82)} aria-label={name} style={{ flexShrink: 0, color: "var(--c-dim)" }} />;
    default:
      // A router this build has no mark for: its initial.
      return (
        <span
          role="img"
          aria-label={name}
          style={{
            display: "inline-flex",
            alignItems: "center",
            justifyContent: "center",
            width: size,
            height: size,
            flexShrink: 0,
            borderRadius: size * 0.24,
            background: "var(--c-brd)",
            color: "var(--c-low)",
            fontSize: Math.round(size * 0.5),
            fontWeight: 700,
          }}
        >
          {name.slice(0, 1).toUpperCase()}
        </span>
      );
  }
}
