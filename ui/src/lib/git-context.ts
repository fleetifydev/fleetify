/**
 * A folder's git context as the shell reads it (`getGitContext`): its branch,
 * the base, the diff against it and the remote. The branch strip polls it on
 * its own; the session's details and the workspace panel's list read it here.
 */
import { useEffect, useState } from "react";

export interface GitCtx { branch: string | null; baseBranch: string | null; plus: number; minus: number; remoteHttpsUrl: string | null }

/** Read once per `folder`, and again whenever `tick` changes (after each turn, say). */
export function useGitContext(folder: string | null, tick?: unknown): GitCtx | null {
  const [ctx, setCtx] = useState<GitCtx | null>(null);
  useEffect(() => {
    const api = (window as unknown as { electronAPI?: { getGitContext?: (f: string) => Promise<GitCtx> } }).electronAPI;
    if (!folder || !api?.getGitContext) { setCtx(null); return; }
    let off = false;
    api.getGitContext(folder).then(c => { if (!off) setCtx(c ?? null); }).catch(() => {});
    return () => { off = true; };
  }, [folder, tick]);
  return ctx;
}
