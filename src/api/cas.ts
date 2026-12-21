import { invoke } from "@tauri-apps/api/core";
import type {
  CasAuditReport,
  CasGcPreview,
  CasGcResult,
  CasQuarantineResult,
  CasRepairResult,
  PresetSyncMode,
} from "../types/cas";

export const auditCasIntegrity = () => invoke<CasAuditReport>("audit_cas_integrity");

export const quarantineCorruptedBlobs = (hashes: string[]) =>
  invoke<CasQuarantineResult>("quarantine_corrupted_blobs", { hashes });

export const repairCorruptedBlobs = (hashes: string[]) =>
  invoke<CasRepairResult>("repair_corrupted_blobs", { hashes });

export const previewCasGc = () => invoke<CasGcPreview>("preview_cas_gc");

export const executeCasGc = () => invoke<CasGcResult>("execute_cas_gc");

export const retryFailedCasDeletions = () =>
  invoke<CasGcResult>("retry_failed_cas_deletions");

export const getPresetSyncMode = (presetId: string) =>
  invoke<PresetSyncMode>("get_preset_sync_mode", { presetId });

export const setPresetSyncMode = (presetId: string, mode: PresetSyncMode) =>
  invoke<PresetSyncMode>("set_preset_sync_mode", { presetId, mode });
