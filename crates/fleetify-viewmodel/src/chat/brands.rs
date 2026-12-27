//! The brand of an MCP server, for the details of a session
//! (`lib/connector-logo.tsx`). Those with a logo have it by their name in
//! `apps/gpui/assets/logos/brands`, which `scripts/native/gpui-icons.mjs` writes.

use std::sync::LazyLock;

use fleetify_client::protocol::{McpServer, McpStatus};
use regex::Regex;

use super::details::DetailIcon;

/// What to look for in the name, the address or the command, the logo, what the
/// brand is called, and its colour unless that is too dark to be read.
const LOGOS: [(&str, &str, &str, Option<u32>); 100] = [
    (r"github", "github", "GitHub", None),
    (r"gitlab", "gitlab", "GitLab", Some(0xfc_6d_26)),
    (r"bitbucket", "bitbucket", "Bitbucket", Some(0x00_52_cc)),
    (r"linear", "linear", "Linear", Some(0x5e_6a_d2)),
    (r"notion", "notion", "Notion", None),
    (r"figma", "figma", "Figma", Some(0xf2_4e_1e)),
    (r"\bjira\b", "jira", "Jira", Some(0x00_52_cc)),
    (r"confluence", "confluence", "Confluence", None),
    (r"atlassian", "atlassian", "Atlassian", Some(0x00_52_cc)),
    (
        r"google.?drive|gdrive",
        "googledrive",
        "Google Drive",
        Some(0x42_85_f4),
    ),
    (r"gmail", "gmail", "Gmail", Some(0xea_43_35)),
    (
        r"google.?calendar|gcal",
        "googlecalendar",
        "Google Calendar",
        Some(0x42_85_f4),
    ),
    (
        r"google.?sheets|gsheets",
        "googlesheets",
        "Google Sheets",
        Some(0x34_a8_53),
    ),
    (
        r"google.?docs|gdocs",
        "googledocs",
        "Google Docs",
        Some(0x42_85_f4),
    ),
    (
        r"google.?maps",
        "googlemaps",
        "Google Maps",
        Some(0x42_85_f4),
    ),
    (r"gemini", "googlegemini", "Google Gemini", Some(0x8e_75_b2)),
    (
        r"google.?cloud|gcloud|\bgcp\b",
        "googlecloud",
        "Google Cloud",
        Some(0x42_85_f4),
    ),
    (r"sentry", "sentry", "Sentry", None),
    (r"stripe", "stripe", "Stripe", Some(0x63_5b_ff)),
    (r"vercel", "vercel", "Vercel", None),
    (r"supabase", "supabase", "Supabase", Some(0x3f_cf_8e)),
    (
        r"postgres|\bpg\b|psql",
        "postgresql",
        "PostgreSQL",
        Some(0x41_69_e1),
    ),
    (r"cloudflare", "cloudflare", "Cloudflare", Some(0xf3_80_20)),
    (r"asana", "asana", "Asana", Some(0xf0_6a_6a)),
    (r"hubspot", "hubspot", "HubSpot", Some(0xff_7a_59)),
    (r"discord", "discord", "Discord", Some(0x58_65_f2)),
    (r"dropbox", "dropbox", "Dropbox", Some(0x00_61_ff)),
    (r"airtable", "airtable", "Airtable", Some(0x18_bf_ff)),
    (r"zapier", "zapier", "Zapier", Some(0xff_4f_00)),
    (r"docker", "docker", "Docker", Some(0x61_72_ff)),
    (
        r"kubernetes|\bk8s\b|kubectl",
        "kubernetes",
        "Kubernetes",
        Some(0x32_6c_e5),
    ),
    (r"mongo", "mongodb", "MongoDB", Some(0x47_a2_48)),
    (r"redis", "redis", "Redis", Some(0xff_44_38)),
    (r"sqlite", "sqlite", "SQLite", None),
    (r"trello", "trello", "Trello", Some(0x00_52_cc)),
    (r"clickup", "clickup", "ClickUp", Some(0x7b_68_ee)),
    (r"intercom", "intercom", "Intercom", Some(0x6a_fd_ef)),
    (r"zendesk", "zendesk", "Zendesk", None),
    (r"shopify", "shopify", "Shopify", Some(0x7a_b5_5c)),
    (r"paypal", "paypal", "PayPal", None),
    (r"anthropic|claude", "anthropic", "Anthropic", None),
    (r"perplexity", "perplexity", "Perplexity", Some(0x1f_b8_cd)),
    (
        r"hugging.?face|\bhf\b",
        "huggingface",
        "Hugging Face",
        Some(0xff_d2_1e),
    ),
    (r"youtube", "youtube", "YouTube", None),
    (r"twitter|\bx\.com\b", "x", "X", None),
    (r"reddit", "reddit", "Reddit", Some(0xff_45_00)),
    (r"telegram", "telegram", "Telegram", Some(0x26_a5_e4)),
    (r"whatsapp", "whatsapp", "WhatsApp", Some(0x25_d3_66)),
    (r"spotify", "spotify", "Spotify", Some(0x1e_d7_60)),
    (r"obsidian", "obsidian", "Obsidian", Some(0x7c_3a_ed)),
    (r"raycast", "raycast", "Raycast", Some(0xff_63_63)),
    (r"apple|xcode|\bios\b", "apple", "Apple", None),
    (r"brave", "brave", "Brave", Some(0xfb_54_2b)),
    (r"puppeteer", "puppeteer", "Puppeteer", Some(0x40_b5_a4)),
    (r"firebase", "firebase", "Firebase", Some(0xdd_2c_00)),
    (r"netlify", "netlify", "Netlify", None),
    (r"railway", "railway", "Railway", None),
    (r"render\.com|\brender\b", "render", "Render", None),
    (r"datadog", "datadog", "Datadog", Some(0x63_2c_a6)),
    (r"grafana", "grafana", "Grafana", Some(0xf4_68_00)),
    (r"posthog", "posthog", "PostHog", None),
    (r"mixpanel", "mixpanel", "Mixpanel", Some(0x78_56_ff)),
    (r"webflow", "webflow", "Webflow", Some(0x14_6e_f5)),
    (r"wordpress", "wordpress", "WordPress", Some(0x21_75_9b)),
    (r"contentful", "contentful", "Contentful", Some(0x24_78_cc)),
    (r"sanity", "sanity", "Sanity", None),
    (r"prisma", "prisma", "Prisma", None),
    (r"\bneon\b", "neon", "Neon", Some(0x34_d5_9a)),
    (r"planetscale", "planetscale", "PlanetScale", None),
    (r"mysql", "mysql", "MySQL", Some(0x44_79_a1)),
    (
        r"elastic",
        "elasticsearch",
        "Elasticsearch",
        Some(0x00_55_71),
    ),
    (r"snowflake", "snowflake", "Snowflake", Some(0x29_b5_e8)),
    (r"databricks", "databricks", "Databricks", Some(0xff_36_21)),
    (r"zoom", "zoom", "Zoom", Some(0x0b_5c_ff)),
    (r"calendly", "calendly", "Calendly", Some(0x00_6b_ff)),
    (r"\bmiro\b", "miro", "Miro", None),
    (r"framer", "framer", "Framer", Some(0x00_55_ff)),
    (r"storybook", "storybook", "Storybook", Some(0xff_47_85)),
    (r"\bnpm\b", "npm", "npm", Some(0xcb_38_37)),
    (r"todoist", "todoist", "Todoist", Some(0xe4_4332)),
    (r"evernote", "evernote", "Evernote", Some(0x00_a8_2d)),
    (r"\bbox\b", "box", "Box", Some(0x00_61_d5)),
    (
        r"digitalocean",
        "digitalocean",
        "DigitalOcean",
        Some(0x00_80_ff),
    ),
    (r"algolia", "algolia", "Algolia", Some(0x00_3d_ff)),
    (r"upstash", "upstash", "Upstash", Some(0x00_e9_a3)),
    (r"turso", "turso", "Turso", Some(0x4f_f8_d2)),
    (r"clerk", "clerk", "Clerk", Some(0x6c_47_ff)),
    (r"auth0", "auth0", "Auth0", Some(0xeb_54_24)),
    (r"resend", "resend", "Resend", None),
    (r"mailchimp", "mailchimp", "MailChimp", Some(0xff_e0_1b)),
    (r"pagerduty", "pagerduty", "PagerDuty", Some(0x06_ac_38)),
    (r"jenkins", "jenkins", "Jenkins", Some(0xd2_49_39)),
    (r"circleci", "circleci", "CircleCI", None),
    (r"terraform", "terraform", "Terraform", Some(0x84_4f_ba)),
    (r"prometheus", "prometheus", "Prometheus", Some(0xe6_52_2c)),
    (r"ollama", "ollama", "Ollama", None),
    (r"langchain", "langchain", "LangChain", Some(0x7f_c8_ff)),
    (r"mistral", "mistralai", "Mistral AI", Some(0xfa_52_0f)),
    (r"replicate", "replicate", "Replicate", None),
    (r"\bgit\b", "git", "Git", Some(0xf0_3c_2e)),
];

/// Those without a logo. They have their initial, in their colour.
const OTHERS: [(&str, &str, Option<u32>); 20] = [
    (r"slack", "Slack", Some(0xe0_1e_5a)),
    (r"openai|chatgpt", "OpenAI", Some(0x10_a3_7f)),
    (r"\baws\b|amazon", "AWS", Some(0xff_99_00)),
    (r"teams", "Microsoft Teams", Some(0x5b_5f_c7)),
    (r"outlook", "Outlook", Some(0x0f_6c_bd)),
    (r"azure", "Azure", Some(0x00_78_d4)),
    (r"onedrive", "OneDrive", Some(0x00_78_d4)),
    (r"microsoft|\bms\b", "Microsoft", Some(0x00_78_d4)),
    (r"salesforce", "Salesforce", Some(0x00_a1_e0)),
    (r"playwright", "Playwright", Some(0x2e_ad_33)),
    (r"canva", "Canva", Some(0x00_c4_cc)),
    (r"heroku", "Heroku", None),
    (r"monday", "monday.com", Some(0xff_3d_57)),
    (r"pinecone", "Pinecone", None),
    (r"twilio", "Twilio", Some(0xf2_2f_46)),
    (r"sendgrid", "SendGrid", Some(0x1a_82_e2)),
    (r"context7", "Context7", Some(0x10_b9_81)),
    (r"exa\b", "Exa", Some(0x1f_40_ed)),
    (r"firecrawl", "Firecrawl", Some(0xff_6b_00)),
    (r"browserbase", "Browserbase", Some(0xf5_a6_23)),
];

/// The colours of those that nobody knows.
const COLORS: [u32; 7] = [
    0x8b_7c_f6, 0x4f_cf_bd, 0xf3_9a_55, 0x6e_a8_fa, 0x5f_d1_8b, 0xef_84_bd, 0xef_bd_4d,
];

struct Brand {
    pattern: Regex,
    name: &'static str,
    mark: DetailIcon,
}

static ALL: LazyLock<Vec<Brand>> = LazyLock::new(|| {
    let logos = LOGOS.iter().map(|(pattern, logo, name, color)| {
        let mark = DetailIcon::Brand {
            name: (*logo).to_owned(),
            color: *color,
        };
        (*pattern, *name, mark)
    });
    let others = OTHERS.iter().map(|(pattern, name, color)| {
        let mark = DetailIcon::Letter {
            letter: name[..1].to_uppercase(),
            color: *color,
        };
        (*pattern, *name, mark)
    });
    let all = logos.chain(others);
    all.filter_map(|(pattern, name, mark)| {
        let pattern = Regex::new(pattern).ok()?;
        Some(Brand {
            pattern,
            name,
            mark,
        })
    })
    .collect()
});

fn brand_of(server: &McpServer) -> Option<&'static Brand> {
    let config = &server.config;
    let args = config["args"].as_array().into_iter().flatten();
    let texts = [&config["url"], &config["command"]];
    let texts = texts.into_iter().chain(args);
    let texts = texts.chain([&config["auth"]["provider"]]);
    let texts = texts.filter_map(|text| text.as_str());
    let texts: Vec<_> = [&*server.name].into_iter().chain(texts).collect();
    let text = texts.join(" ").to_lowercase();
    ALL.iter().find(|brand| brand.pattern.is_match(&text))
}

/// A server that needs the user, for the composer's "…".
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ServerTrouble {
    pub name: String,
    pub mark: DetailIcon,
    /// "GitHub needs sign-in"
    pub says: String,
    /// What the user is to do: "Sign in" or "Fix".
    pub act: String,
    /// Its name, with its brand's where they differ.
    pub hint: String,
    /// It isn't connected at all.
    pub has_failed: bool,
}

/// Those of `servers` that failed or wait for the user to sign in.
pub fn troubles(servers: &[McpServer]) -> Vec<ServerTrouble> {
    let all = servers.iter().filter_map(|server| {
        let has_failed = match server.status.status {
            McpStatus::Failed => true,
            McpStatus::AuthNeeded => false,
            _ => return None,
        };
        let known = brand_of(server).map(|brand| brand.name);
        let called = known.unwrap_or(&server.name);
        let (says, act) = if has_failed {
            (format!("{called} isn't connected"), "Fix")
        } else {
            (format!("{called} needs sign-in"), "Sign in")
        };
        let other = known.filter(|known| !known.eq_ignore_ascii_case(&server.name));
        Some(ServerTrouble {
            name: server.name.clone(),
            mark: mark_of(server),
            says,
            act: act.to_owned(),
            hint: match other {
                Some(known) => format!("{} ({known})", server.name),
                None => server.name.clone(),
            },
            has_failed,
        })
    });
    all.collect()
}

/// The logo of a server, or its initial.
pub fn mark_of(server: &McpServer) -> DetailIcon {
    if let Some(brand) = brand_of(server) {
        return brand.mark.clone();
    }
    let name = &*server.name;
    let number = name.encode_utf16().fold(0_u32, |number, unit| {
        number.wrapping_mul(31).wrapping_add(unit.into())
    });
    let own = ["fleet_", "fleet-"]
        .iter()
        .find_map(|start| name.strip_prefix(start));
    let letter = own
        .unwrap_or(name)
        .chars()
        .find(char::is_ascii_alphanumeric);
    DetailIcon::Letter {
        letter: letter.unwrap_or('?').to_ascii_uppercase().to_string(),
        color: Some(COLORS[number as usize % COLORS.len()]),
    }
}
