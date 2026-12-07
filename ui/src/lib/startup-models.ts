/**
 * The startup gate for the model lists: App.tsx holds its splash on
 * `preloadModelLists` before it shows the main UI, so every provider's
 * picker list is loaded the first time the picker opens, instead of a live
 * agent showing its "(configured model)" placeholder until a probe started on
 * open comes back.
 *
 * The work is the backend's: it probes every installed CLI agent at boot
 * (`prewarm_agent_models`) and keeps the last lists on disk, so a later start
 * is answered at once from them while the agents are probed again behind it.
 * Only an agent with no list known yet is waited for, and never past
 * `STARTUP_MODELS_TIMEOUT_MS`: a hung or slow CLI can't hold the start for
 * long, and its list still lands in the store when it comes.
 */
import { loadProviderTiles } from "@/hooks/use-providers-config";
import { useDiscoveredModelsStore } from "@/stores/discovered-models-store";

/** The longest the start waits for the model lists. A first start probes each
 *  installed agent (Antigravity's `agy acp` handshake takes about 2 s); later
 *  starts are answered from the lists kept on disk. */
export const STARTUP_MODELS_TIMEOUT_MS = 8_000;

/** Load the provider tiles, then every provider's model list into the
 *  discovered-models store, for at most `timeoutMs`. Never throws: a failure
 *  is logged and leaves the pickers on what they'd have shown anyway. */
export async function preloadModelLists(timeoutMs = STARTUP_MODELS_TIMEOUT_MS): Promise<void> {
  const work = (async () => {
    const tiles = await loadProviderTiles();
    await useDiscoveredModelsStore.getState().preload(tiles);
  })().catch((err: unknown) => {
    console.warn("[models] the startup preload failed:", err);
  });
  let timer: ReturnType<typeof setTimeout> | undefined;
  const timedOut = new Promise<void>((resolve) => {
    timer = setTimeout(() => {
      console.warn(`[models] model lists still loading after ${timeoutMs} ms; starting without them`);
      resolve();
    }, timeoutMs);
  });
  await Promise.race([work, timedOut]);
  clearTimeout(timer);
}
