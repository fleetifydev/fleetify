/**
 * A connector's (an MCP server's) brand mark, for the session details' Connectors: the brand's
 * own logo from Simple Icons (CC0, kept in lib/brand-icons.ts), found from the server's name, address or command, drawn in
 * the brand's colour, with no tile behind it. A brand Simple Icons doesn't carry gets its initial
 * in its colour; an unknown server, its initial in a colour of its own.
 */
import type { BrandIcon } from "./brand-icons";
import {
  siGithub, siGitlab, siBitbucket, siLinear, siNotion, siFigma, siAtlassian, siJira, siConfluence, siGoogledrive, siGmail,
  siGooglecalendar, siGooglesheets, siGoogledocs, siSentry, siStripe, siVercel, siSupabase, siPostgresql, siCloudflare,
  siAsana, siHubspot, siDiscord, siDropbox, siAirtable, siZapier, siDocker, siKubernetes, siMongodb, siRedis, siSqlite,
  siGit, siTrello, siClickup, siIntercom, siZendesk, siShopify, siPaypal, siAnthropic, siPerplexity, siHuggingface,
  siYoutube, siX, siReddit, siTelegram, siWhatsapp, siSpotify, siObsidian, siRaycast, siApple, siBrave, siPuppeteer,
  siFirebase, siNetlify, siRailway, siRender, siDatadog, siGrafana, siPosthog, siMixpanel, siWebflow, siWordpress,
  siContentful, siSanity, siPrisma, siNeon, siPlanetscale, siMysql, siElasticsearch, siSnowflake, siDatabricks, siZoom,
  siCalendly, siMiro, siFramer, siStorybook, siNpm, siTodoist, siEvernote, siBox, siGooglemaps, siGooglecloud,
  siDigitalocean, siAlgolia, siUpstash, siTurso, siClerk, siAuth0, siResend, siMailchimp, siPagerduty, siJenkins,
  siCircleci, siTerraform, siPrometheus, siOllama, siLangchain, siMistralai, siGooglegemini, siReplicate,
} from "./brand-icons";

type Brand = BrandIcon;
type Look = { brand: Brand } | { letter: string; hex: string; title: string };

/** [what to look for in the name / address / command, the brand]: first match wins. */
const BRANDS: [RegExp, Brand][] = [
  [/github/, siGithub], [/gitlab/, siGitlab], [/bitbucket/, siBitbucket], [/linear/, siLinear], [/notion/, siNotion],
  [/figma/, siFigma], [/\bjira\b/, siJira], [/confluence/, siConfluence], [/atlassian/, siAtlassian],
  [/google.?drive|gdrive/, siGoogledrive], [/gmail/, siGmail], [/google.?calendar|gcal/, siGooglecalendar],
  [/google.?sheets|gsheets/, siGooglesheets], [/google.?docs|gdocs/, siGoogledocs], [/google.?maps/, siGooglemaps],
  [/gemini/, siGooglegemini], [/google.?cloud|gcloud|\bgcp\b/, siGooglecloud], [/sentry/, siSentry], [/stripe/, siStripe],
  [/vercel/, siVercel], [/supabase/, siSupabase], [/postgres|\bpg\b|psql/, siPostgresql], [/cloudflare/, siCloudflare],
  [/asana/, siAsana], [/hubspot/, siHubspot], [/discord/, siDiscord], [/dropbox/, siDropbox], [/airtable/, siAirtable],
  [/zapier/, siZapier], [/docker/, siDocker], [/kubernetes|\bk8s\b|kubectl/, siKubernetes], [/mongo/, siMongodb],
  [/redis/, siRedis], [/sqlite/, siSqlite], [/trello/, siTrello], [/clickup/, siClickup], [/intercom/, siIntercom],
  [/zendesk/, siZendesk], [/shopify/, siShopify], [/paypal/, siPaypal], [/anthropic|claude/, siAnthropic],
  [/perplexity/, siPerplexity], [/hugging.?face|\bhf\b/, siHuggingface], [/youtube/, siYoutube], [/twitter|\bx\.com\b/, siX],
  [/reddit/, siReddit], [/telegram/, siTelegram], [/whatsapp/, siWhatsapp], [/spotify/, siSpotify], [/obsidian/, siObsidian],
  [/raycast/, siRaycast], [/apple|xcode|\bios\b/, siApple], [/brave/, siBrave], [/puppeteer/, siPuppeteer],
  [/firebase/, siFirebase], [/netlify/, siNetlify], [/railway/, siRailway], [/render\.com|\brender\b/, siRender],
  [/datadog/, siDatadog], [/grafana/, siGrafana], [/posthog/, siPosthog], [/mixpanel/, siMixpanel], [/webflow/, siWebflow],
  [/wordpress/, siWordpress], [/contentful/, siContentful], [/sanity/, siSanity], [/prisma/, siPrisma], [/\bneon\b/, siNeon],
  [/planetscale/, siPlanetscale], [/mysql/, siMysql], [/elastic/, siElasticsearch], [/snowflake/, siSnowflake],
  [/databricks/, siDatabricks], [/zoom/, siZoom], [/calendly/, siCalendly], [/\bmiro\b/, siMiro], [/framer/, siFramer],
  [/storybook/, siStorybook], [/\bnpm\b/, siNpm], [/todoist/, siTodoist], [/evernote/, siEvernote], [/\bbox\b/, siBox],
  [/digitalocean/, siDigitalocean], [/algolia/, siAlgolia], [/upstash/, siUpstash], [/turso/, siTurso], [/clerk/, siClerk],
  [/auth0/, siAuth0], [/resend/, siResend], [/mailchimp/, siMailchimp], [/pagerduty/, siPagerduty], [/jenkins/, siJenkins],
  [/circleci/, siCircleci], [/terraform/, siTerraform], [/prometheus/, siPrometheus], [/ollama/, siOllama],
  [/langchain/, siLangchain], [/mistral/, siMistralai], [/replicate/, siReplicate], [/\bgit\b/, siGit],
];

/** Brands Simple Icons doesn't carry: their initial, in their colour. */
const OTHERS: [RegExp, string, string][] = [
  [/slack/, "#E01E5A", "Slack"], [/openai|chatgpt/, "#10A37F", "OpenAI"], [/\baws\b|amazon/, "#FF9900", "AWS"],
  [/teams/, "#5B5FC7", "Microsoft Teams"], [/outlook/, "#0F6CBD", "Outlook"], [/azure/, "#0078D4", "Azure"],
  [/onedrive/, "#0078D4", "OneDrive"], [/microsoft|\bms\b/, "#0078D4", "Microsoft"], [/salesforce/, "#00A1E0", "Salesforce"],
  [/playwright/, "#2EAD33", "Playwright"], [/canva/, "#00C4CC", "Canva"], [/heroku/, "#430098", "Heroku"],
  [/monday/, "#FF3D57", "monday.com"], [/pinecone/, "#1C17FF", "Pinecone"], [/twilio/, "#F22F46", "Twilio"],
  [/sendgrid/, "#1A82E2", "SendGrid"], [/context7/, "#10B981", "Context7"], [/exa\b/, "#1F40ED", "Exa"],
  [/firecrawl/, "#FF6B00", "Firecrawl"], [/browserbase/, "#F5A623", "Browserbase"],
];

const PALETTE = ["#8B7CF6", "#4FCFBD", "#F39A55", "#6EA8FA", "#5FD18B", "#EF84BD", "#EFBD4D"];

function haystack(name: string, config?: unknown): string {
  const c = (config ?? {}) as { url?: string; command?: string; args?: string[]; auth?: { provider?: string } };
  return [name, c.url, c.command, ...(c.args ?? []), c.auth?.provider].filter(Boolean).join(" ").toLowerCase();
}

/** The connector's brand, or its initial in a colour. */
export function connectorLook(name: string, config?: unknown): Look {
  const text = haystack(name, config);
  for (const [re, brand] of BRANDS) if (re.test(text)) return { brand };
  for (const [re, hex, title] of OTHERS) if (re.test(text)) return { letter: title[0]!.toUpperCase(), hex, title };
  let h = 0;
  for (const ch of name) h = (h * 31 + ch.charCodeAt(0)) >>> 0;
  const clean = name.replace(/^fleet[_-]/, "").replace(/[^a-z0-9]/gi, "");
  return { letter: (clean[0] ?? "?").toUpperCase(), hex: PALETTE[h % PALETTE.length]!, title: name };
}

/** Too dark to read on a dark tile (GitHub's, Notion's, X's near-black): drawn in the text colour. */
function isDark(hex: string): boolean {
  const n = parseInt(hex.replace("#", ""), 16);
  const r = (n >> 16) & 255, g = (n >> 8) & 255, b = n & 255;
  return 0.2126 * r + 0.7152 * g + 0.0722 * b < 60;
}

/** The connector's mark on its tile, `size` px square. */
export function ConnectorLogo({ name, config, size = 15 }: { name: string; config?: unknown; size?: number }) {
  const look = connectorLook(name, config);
  const hex = "brand" in look ? `#${look.brand.hex}` : look.hex;
  const ink = isDark(hex) ? "var(--c-med)" : hex;
  const glyph = size;
  return (
    <span className="sd-conn__logo" style={{ width: 18, height: size, color: ink }}
      role="img" aria-label={"brand" in look ? look.brand.title : look.title}>
      {"brand" in look
        ? <svg viewBox="0 0 24 24" width={glyph} height={glyph} fill="currentColor" aria-hidden="true"><path d={look.brand.path} /></svg>
        : <span style={{ fontSize: Math.round(size * 0.95), fontWeight: 600, lineHeight: 1 }}>{look.letter}</span>}
    </span>
  );
}
