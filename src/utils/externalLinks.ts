// Recognize the platform only. Rust validates the full path and resolves the file.
export function externalLinkSource(raw: string) {
  const url = raw.trim().replace(/^[<>"']+|[<>"']+$/g, "").trim();
  if (/^(?:modrinth:\/\/|https?:\/\/(?:(?:www|cdn)\.)?modrinth\.com\/)/i.test(url)) {
    return "Modrinth";
  }
  if (/^(?:curseforge:\/\/|https?:\/\/(?:(?:www|legacy)\.)?curseforge\.com\/)/i.test(url)) {
    return "CurseForge";
  }
  return null;
}

export function isSupportedExternalLink(raw: string) {
  return externalLinkSource(raw) !== null;
}
