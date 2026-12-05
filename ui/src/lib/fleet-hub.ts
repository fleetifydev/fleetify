import { createSession, delegateFleet } from "@/lib/api";
import { neutralizeDirectives } from "@/lib/directives";
import { folderName } from "@/lib/utils";

/** The Fleet Hub's "Pick a folder & run here": make an agent in `folder` and
 *  fire the user's goal on it. The click is the user's own, with the user's
 *  own goal, so the batch is approved, the same as "Dispatch all". The agent's
 *  title comes from the folder's name and goes in neutralised, since the
 *  backend refuses a title with double brackets. Resolves the batch id. */
export async function runGoalOnFreshAgent(folder: string, goal: string): Promise<string> {
  const agent = await createSession({
    title: neutralizeDirectives(folderName(folder) || "Fleet Agent"),
    project_path: folder,
    tool: "claude-code",
    permission_mode: "bypassPermissions",
  });
  const r = await delegateFleet([{ target_id: agent.id, task: goal }], { approved: true, goal });
  return r.batch_id;
}
