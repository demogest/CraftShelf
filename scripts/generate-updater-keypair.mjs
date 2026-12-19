#!/usr/bin/env node
/**
 * Generate an Ed25519 keypair for CraftShelf auto-updater manifest signing.
 *
 * - Private key (PKCS#8 PEM) is saved to `scripts/.updater-private-key.pem` by default
 *   (gitignored; never commit or share).
 * - Public key (raw 32-byte Ed25519 key, Base64-encoded, 44 chars) is printed to stdout
 *   for embedding as `DEFAULT_UPDATER_PUBLIC_KEY` or passing via `CRAFTSHELF_UPDATER_PUBLIC_KEY`.
 *
 * Zero external dependencies (Node.js built-ins only).
 */

import crypto from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);
const DEFAULT_PRIVATE_KEY_PATH = path.join(__dirname, ".updater-private-key.pem");

// ASN.1 DER prefix for Ed25519 SubjectPublicKeyInfo (RFC 8410)
const ED25519_SPKI_PREFIX = Buffer.from("302a300506032b6570032100", "hex");

function printUsage() {
  console.log(`Usage: node scripts/generate-updater-keypair.mjs [options]

Options:
  --out <path>   Path to write PKCS#8 PEM private key (default: scripts/.updater-private-key.pem)
  --force        Overwrite existing private key file if it already exists
  -h, --help     Show this help message
`);
}

function parseArgs(argv) {
  let outPath = DEFAULT_PRIVATE_KEY_PATH;
  let force = false;

  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    if (arg === "--force") {
      force = true;
    } else if (arg === "--out") {
      const next = argv[i + 1];
      if (!next || next.startsWith("-")) {
        throw new Error("Missing value for --out");
      }
      outPath = path.resolve(next);
      i += 1;
    } else if (arg === "-h" || arg === "--help") {
      printUsage();
      process.exit(0);
    } else {
      throw new Error(`Unknown argument: ${arg}`);
    }
  }

  return { outPath, force };
}

function main() {
  const { outPath, force } = parseArgs(process.argv.slice(2));

  if (fs.existsSync(outPath) && !force) {
    console.error(
      `Refusing to overwrite existing private key file: ${outPath}\n` +
        `Pass --force if you intentionally want to rotate the keypair.`
    );
    process.exit(1);
  }

  const { publicKey, privateKey } = crypto.generateKeyPairSync("ed25519");

  const privatePem = privateKey.export({ format: "pem", type: "pkcs8" });
  const spkiDer = publicKey.export({ format: "der", type: "spki" });

  if (!Buffer.isBuffer(spkiDer) || spkiDer.length < 32) {
    throw new Error(`Unexpected Ed25519 SPKI DER length: ${spkiDer?.length}`);
  }

  const rawPublicKey = spkiDer.subarray(spkiDer.length - 32);
  if (rawPublicKey.length !== 32) {
    throw new Error(`Expected 32-byte raw Ed25519 public key, got ${rawPublicKey.length}`);
  }

  const publicKeyBase64 = rawPublicKey.toString("base64");
  if (publicKeyBase64.length !== 44) {
    throw new Error(`Expected 44-char Base64 public key, got ${publicKeyBase64.length}`);
  }

  // Self-verify roundtrip using exported PEM and reconstructed SPKI DER from raw 32-byte key
  const testPayload = Buffer.from("craftshelf-updater-keypair-self-test", "utf8");
  const reloadedPrivateKey = crypto.createPrivateKey(privatePem);
  const reconstructedPublicKey = crypto.createPublicKey({
    key: Buffer.concat([ED25519_SPKI_PREFIX, Buffer.from(publicKeyBase64, "base64")]),
    format: "der",
    type: "spki",
  });
  const testSig = crypto.sign(null, testPayload, reloadedPrivateKey);
  const ok = crypto.verify(null, testPayload, reconstructedPublicKey, testSig);
  if (!ok) {
    throw new Error("Generated Ed25519 keypair failed self-verification.");
  }

  fs.mkdirSync(path.dirname(outPath), { recursive: true });
  fs.writeFileSync(outPath, privatePem, {
    encoding: "utf8",
    mode: 0o600,
    flag: force ? "w" : "wx",
  });

  console.log("Ed25519 updater keypair generated and self-verified successfully.\n");
  console.log(`Private key saved to (gitignored, KEEP SECRET):`);
  console.log(`  ${outPath}\n`);
  console.log(`Public key (raw 32-byte Base64, 44 chars — safe to embed/publish):`);
  console.log(`  ${publicKeyBase64}\n`);
  console.log("Next steps:");
  console.log("  1. Embed the 44-char public key above into `src-tauri/src/core/updater_config.rs` (`DEFAULT_UPDATER_PUBLIC_KEY`),");
  console.log("     or override at build time via `CRAFTSHELF_UPDATER_PUBLIC_KEY`.");
  console.log("  2. Add the FULL contents of the private key file to GitHub Actions Secrets:");
  console.log("     Repository -> Settings -> Secrets and variables -> Actions -> New repository secret");
  console.log("     Name : CRAFTSHELF_UPDATER_PRIVATE_KEY");
  console.log("     Value: <paste entire contents of scripts/.updater-private-key.pem, or its single-line Base64>");
  console.log("  3. NEVER commit `scripts/.updater-private-key.pem` or share it in logs/chat.");
}

try {
  main();
} catch (err) {
  console.error(`Error: ${err instanceof Error ? err.message : String(err)}`);
  process.exit(1);
}
