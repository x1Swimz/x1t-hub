#!/usr/bin/env node
// Mint an FPS credit license key: X1T1.<base64url(payload)>.<base64url(signature)>
//
// Usage:
//   X1T_CREDIT_SIGNING_KEY=<64 hex chars> node scripts/mint-credit-code.mjs [credits] [id]
//
// The Ed25519 seed must correspond to the VENDOR_PUBLIC_KEY embedded in
// src-tauri/src/credits.rs, otherwise the app rejects the code as INVALID_CODE.

import { createPrivateKey, randomBytes, sign } from "node:crypto";

const seedHex = process.env.X1T_CREDIT_SIGNING_KEY ?? "";
if (!/^[0-9a-fA-F]{64}$/.test(seedHex)) {
  console.error("X1T_CREDIT_SIGNING_KEY must be 64 hex characters (32-byte Ed25519 seed).");
  process.exit(1);
}

const creditsArg = process.argv[2] ?? "50";
const credits = Number(creditsArg);
if (!Number.isInteger(credits) || credits < 1) {
  console.error(`Credits must be a positive integer, got "${creditsArg}".`);
  process.exit(1);
}

const id = process.argv[3] ?? randomBytes(8).toString("hex");
if (!/^[A-Za-z0-9_-]{8,64}$/.test(id)) {
  console.error('Id must be 8-64 chars of ASCII alphanumeric, "-" or "_".');
  process.exit(1);
}

const der = Buffer.concat([
  Buffer.from("302e020100300506032b657004220420", "hex"),
  Buffer.from(seedHex, "hex"),
]);
const privateKey = createPrivateKey({ key: der, format: "der", type: "pkcs8" });

const payloadBuffer = Buffer.from(JSON.stringify({ v: 1, id, credits }));
const signature = sign(null, payloadBuffer, privateKey);

console.log(
  `X1T1.${payloadBuffer.toString("base64url")}.${signature.toString("base64url")}`
);
