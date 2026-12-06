import { Calendar, HardDrive, Mail, Slack } from "lucide-react";
import { GitHubIntegrationTile } from "./integrations/github-integration-tile";
import {
  AsanaMark,
  GoogleMark,
  ProviderIntegrationTile,
} from "./integrations/provider-integration-tile";

export function IntegrationsSection() {
  return (
    <div style={{ display: "flex", flexDirection: "column", gap: 0 }}>
      <div style={{
        fontSize: 13, color: "var(--c-low)",
        marginBottom: 16, lineHeight: 1.55,
      }}>
        Connect external services Fleetify can act on for you.
      </div>
      <GitHubIntegrationTile />
      <ProviderIntegrationTile
        id="google"
        title="Google"
        mark={<GoogleMark />}
        services={[
          { id: "gmail", label: "Gmail", icon: <Mail size={13} /> },
          { id: "calendar", label: "Calendar", icon: <Calendar size={13} /> },
          { id: "drive", label: "Drive", icon: <HardDrive size={13} /> },
        ]}
        blurb="Gmail, Calendar and Drive for every agent, with one Google sign-in."
        note="Google is still reviewing Fleetify, so only invited test accounts can connect for now."
      />
      <ProviderIntegrationTile
        id="slack"
        title="Slack"
        mark={<Slack size={20} style={{ color: "var(--c-fg)", flexShrink: 0 }} />}
        services={[{ id: "slack", label: "Slack" }]}
        blurb="Search, read and post in Slack from every agent, with your Slack account."
        note="Slack opens its MCP server only to apps in its Marketplace, so for now this connects only the Fleetify team's own workspace."
      />
      <ProviderIntegrationTile
        id="asana"
        title="Asana"
        mark={<AsanaMark />}
        services={[{ id: "asana", label: "Asana" }]}
        blurb="Tasks, projects and goals in Asana for every agent, with your Asana account."
      />
    </div>
  );
}
