import { invoke } from "@tauri-apps/api/core";
import type {
  BisectSessionState,
  BisectVerdict,
  DisableCulpritsResult,
  StartBisectRequest,
} from "../types/bisect";

export function startModBisect(request: StartBisectRequest): Promise<BisectSessionState> {
  return invoke<BisectSessionState>("start_mod_bisect", { request });
}

export function getModBisectSession(
  presetId: string | null = null,
): Promise<BisectSessionState | null> {
  return invoke<BisectSessionState | null>("get_mod_bisect_session", { presetId });
}

export function recordModBisectVerdict(
  sessionId: string,
  verdict: BisectVerdict,
): Promise<BisectSessionState> {
  return invoke<BisectSessionState>("record_mod_bisect_verdict", { sessionId, verdict });
}

export function undoModBisectStep(sessionId: string): Promise<BisectSessionState> {
  return invoke<BisectSessionState>("undo_mod_bisect_step", { sessionId });
}

export function finishModBisectSession(sessionId: string): Promise<void> {
  return invoke<void>("finish_mod_bisect_session", { sessionId });
}

export function disableBisectCulprits(
  sessionId: string,
  modHashes: string[],
): Promise<DisableCulpritsResult> {
  return invoke<DisableCulpritsResult>("disable_bisect_culprits", { sessionId, modHashes });
}
