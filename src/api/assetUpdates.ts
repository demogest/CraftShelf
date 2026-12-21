import { invoke } from "@tauri-apps/api/core";
import type {
  ApplyAssetUpdatesRequest,
  ApplyAssetUpdatesResult,
  AssetUpdateCheckReport,
  CheckAssetUpdatesRequest,
} from "../types/assetUpdates";

export function checkInstanceAssetUpdates(
  request: CheckAssetUpdatesRequest,
): Promise<AssetUpdateCheckReport> {
  return invoke<AssetUpdateCheckReport>("check_instance_asset_updates", { request });
}

export function applyInstanceAssetUpdates(
  request: ApplyAssetUpdatesRequest,
): Promise<ApplyAssetUpdatesResult> {
  return invoke<ApplyAssetUpdatesResult>("apply_instance_asset_updates", { request });
}
