//! The brand of an MCP server, for the details of a session
//! (`lib/connector-logo.tsx`). Those with a logo have it by their name in
//! `apps/gpui/assets/logos/brands`, which `scripts/native/gpui-icons.mjs` writes.

use std::sync::LazyLock;

use fleetify_client::protocol::McpServer;
use regex::Regex;

use super::details::DetailIcon;

/// What to look for in the name, the address or the command, the logo, and its
/// colour unless that is too dark to be read.
const LOGOS: [(&str, &str, Option<u32>); 100] = [
    (r"github", "github", None),
    (r"gitlab", "gitlab", Some(0xfc_6d_26)),
    (r"bitbucket", "bitbucket", Some(0x00_52_cc)),
    (r"linear", "linear", Some(0x5e_6a_d2)),
    (r"notion", "notion", None),
    (r"figma", "figma", Some(0xf2_4e_1e)),
    (r"\bjira\b", "jira", Some(0x00_52_cc)),
    (r"confluence", "confluence", None),
    (r"atlassian", "atlassian", Some(0x00_52_cc)),
    (r"google.?drive|gdrive", "googledrive", Some(0x42_85_f4)),
    (r"gmail", "gmail", Some(0xea_43_35)),
    (r"google.?calendar|gcal", "googlecalendar", Some(0x42_85_f4)),
    (r"google.?sheets|gsheets", "googlesheets", Some(0x34_a8_53)),
    (r"google.?docs|gdocs", "googledocs", Some(0x42_85_f4)),
    (r"google.?maps", "googlemaps", Some(0x42_85_f4)),
    (r"gemini", "googlegemini", Some(0x8e_75_b2)),
    (
        r"google.?cloud|gcloud|\bgcp\b",
        "googlecloud",
        Some(0x42_85_f4),
    ),
    (r"sentry", "sentry", None),
    (r"stripe", "stripe", Some(0x63_5b_ff)),
    (r"vercel", "vercel", None),
    (r"supabase", "supabase", Some(0x3f_cf_8e)),
    (r"postgres|\bpg\b|psql", "postgresql", Some(0x41_69_e1)),
    (r"cloudflare", "cloudflare", Some(0xf3_80_20)),
    (r"asana", "asana", Some(0xf0_6a_6a)),
    (r"hubspot", "hubspot", Some(0xff_7a_59)),
    (r"discord", "discord", Some(0x58_65_f2)),
    (r"dropbox", "dropbox", Some(0x00_61_ff)),
    (r"airtable", "airtable", Some(0x18_bf_ff)),
    (r"zapier", "zapier", Some(0xff_4f_00)),
    (r"docker", "docker", Some(0x61_72_ff)),
    (
        r"kubernetes|\bk8s\b|kubectl",
        "kubernetes",
        Some(0x32_6c_e5),
    ),
    (r"mongo", "mongodb", Some(0x47_a2_48)),
    (r"redis", "redis", Some(0xff_44_38)),
    (r"sqlite", "sqlite", None),
    (r"trello", "trello", Some(0x00_52_cc)),
    (r"clickup", "clickup", Some(0x7b_68_ee)),
    (r"intercom", "intercom", Some(0x6a_fd_ef)),
    (r"zendesk", "zendesk", None),
    (r"shopify", "shopify", Some(0x7a_b5_5c)),
    (r"paypal", "paypal", None),
    (r"anthropic|claude", "anthropic", None),
    (r"perplexity", "perplexity", Some(0x1f_b8_cd)),
    (r"hugging.?face|\bhf\b", "huggingface", Some(0xff_d2_1e)),
    (r"youtube", "youtube", None),
    (r"twitter|\bx\.com\b", "x", None),
    (r"reddit", "reddit", Some(0xff_45_00)),
    (r"telegram", "telegram", Some(0x26_a5_e4)),
    (r"whatsapp", "whatsapp", Some(0x25_d3_66)),
    (r"spotify", "spotify", Some(0x1e_d7_60)),
    (r"obsidian", "obsidian", Some(0x7c_3a_ed)),
    (r"raycast", "raycast", Some(0xff_63_63)),
    (r"apple|xcode|\bios\b", "apple", None),
    (r"brave", "brave", Some(0xfb_54_2b)),
    (r"puppeteer", "puppeteer", Some(0x40_b5_a4)),
    (r"firebase", "firebase", Some(0xdd_2c_00)),
    (r"netlify", "netlify", None),
    (r"railway", "railway", None),
    (r"render\.com|\brender\b", "render", None),
    (r"datadog", "datadog", Some(0x63_2c_a6)),
    (r"grafana", "grafana", Some(0xf4_68_00)),
    (r"posthog", "posthog", None),
    (r"mixpanel", "mixpanel", Some(0x78_56_ff)),
    (r"webflow", "webflow", Some(0x14_6e_f5)),
    (r"wordpress", "wordpress", Some(0x21_75_9b)),
    (r"contentful", "contentful", Some(0x24_78_cc)),
    (r"sanity", "sanity", None),
    (r"prisma", "prisma", None),
    (r"\bneon\b", "neon", Some(0x34_d5_9a)),
    (r"planetscale", "planetscale", None),
    (r"mysql", "mysql", Some(0x44_79_a1)),
    (r"elastic", "elasticsearch", Some(0x00_55_71)),
    (r"snowflake", "snowflake", Some(0x29_b5_e8)),
    (r"databricks", "databricks", Some(0xff_36_21)),
    (r"zoom", "zoom", Some(0x0b_5c_ff)),
    (r"calendly", "calendly", Some(0x00_6b_ff)),
    (r"\bmiro\b", "miro", None),
    (r"framer", "framer", Some(0x00_55_ff)),
    (r"storybook", "storybook", Some(0xff_47_85)),
    (r"\bnpm\b", "npm", Some(0xcb_38_37)),
    (r"todoist", "todoist", Some(0xe4_4332)),
    (r"evernote", "evernote", Some(0x00_a8_2d)),
    (r"\bbox\b", "box", Some(0x00_61_d5)),
    (r"digitalocean", "digitalocean", Some(0x00_80_ff)),
    (r"algolia", "algolia", Some(0x00_3d_ff)),
    (r"upstash", "upstash", Some(0x00_e9_a3)),
    (r"turso", "turso", Some(0x4f_f8_d2)),
    (r"clerk", "clerk", Some(0x6c_47_ff)),
    (r"auth0", "auth0", Some(0xeb_54_24)),
    (r"resend", "resend", None),
    (r"mailchimp", "mailchimp", Some(0xff_e0_1b)),
    (r"pagerduty", "pagerduty", Some(0x06_ac_38)),
    (r"jenkins", "jenkins", Some(0xd2_49_39)),
    (r"circleci", "circleci", None),
    (r"terraform", "terraform", Some(0x84_4f_ba)),
    (r"prometheus", "prometheus", Some(0xe6_52_2c)),
    (r"ollama", "ollama", None),
    (r"langchain", "langchain", Some(0x7f_c8_ff)),
    (r"mistral", "mistralai", Some(0xfa_52_0f)),
    (r"replicate", "replicate", None),
    (r"\bgit\b", "git", Some(0xf0_3c_2e)),
];

/// Those without one: their initial, in their colour.
const OTHERS: [(&str, char, Option<u32>); 20] = [
    (r"slack", 'S', Some(0xe0_1e_5a)),
    (r"openai|chatgpt", 'O', Some(0x10_a3_7f)),
    (r"\baws\b|amazon", 'A', Some(0xff_99_00)),
    (r"teams", 'M', Some(0x5b_5f_c7)),
    (r"outlook", 'O', Some(0x0f_6c_bd)),
    (r"azure", 'A', Some(0x00_78_d4)),
    (r"onedrive", 'O', Some(0x00_78_d4)),
    (r"microsoft|\bms\b", 'M', Some(0x00_78_d4)),
    (r"salesforce", 'S', Some(0x00_a1_e0)),
    (r"playwright", 'P', Some(0x2e_ad_33)),
    (r"canva", 'C', Some(0x00_c4_cc)),
    (r"heroku", 'H', None),
    (r"monday", 'M', Some(0xff_3d_57)),
    (r"pinecone", 'P', None),
    (r"twilio", 'T', Some(0xf2_2f_46)),
    (r"sendgrid", 'S', Some(0x1a_82_e2)),
    (r"context7", 'C', Some(0x10_b9_81)),
    (r"exa\b", 'E', Some(0x1f_40_ed)),
    (r"firecrawl", 'F', Some(0xff_6b_00)),
    (r"browserbase", 'B', Some(0xf5_a6_23)),
];

/// The colours of those that nobody knows.
const COLORS: [u32; 7] = [
    0x8b_7c_f6, 0x4f_cf_bd, 0xf3_9a_55, 0x6e_a8_fa, 0x5f_d1_8b, 0xef_84_bd, 0xef_bd_4d,
];

static ALL: LazyLock<Vec<(Regex, DetailIcon)>> = LazyLock::new(|| {
    let logos = LOGOS.iter().map(|(pattern, name, color)| {
        let name = (*name).to_owned();
        (
            *pattern,
            DetailIcon::Brand {
                name,
                color: *color,
            },
        )
    });
    let others = OTHERS.iter().map(|(pattern, letter, color)| {
        let letter = letter.to_string();
        (
            *pattern,
            DetailIcon::Letter {
                letter,
                color: *color,
            },
        )
    });
    let all = logos.chain(others);
    all.filter_map(|(pattern, icon)| Some((Regex::new(pattern).ok()?, icon)))
        .collect()
});

/// The logo of a server, or its initial.
pub fn mark_of(server: &McpServer) -> DetailIcon {
    let config = &server.config;
    let args = config["args"].as_array().into_iter().flatten();
    let texts = [&config["url"], &config["command"]];
    let texts = texts.into_iter().chain(args);
    let texts = texts.chain([&config["auth"]["provider"]]);
    let texts = texts.filter_map(|text| text.as_str());
    let texts: Vec<_> = [&*server.name].into_iter().chain(texts).collect();
    let text = texts.join(" ").to_lowercase();
    if let Some((_, icon)) = ALL.iter().find(|(pattern, _)| pattern.is_match(&text)) {
        return icon.clone();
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
