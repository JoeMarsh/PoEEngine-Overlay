// Node built-ins only. Never pass the private key in arguments or write it to dist.
import { createPrivateKey, createPublicKey, generateKeyPairSync, randomBytes, sign, verify, webcrypto } from "node:crypto";
import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { pathToFileURL } from "node:url";

function publicPin(publicKey) {
  const { crv, x } = publicKey.export({ format: "jwk" });
  if (crv !== "Ed25519") throw new Error();
  return Buffer.from(x, "base64url").toString("base64");
}

async function main() {
  const [, , mode, dir] = process.argv;
  if (mode === "generate") {
    const root = new URL("../", import.meta.url).href.toLowerCase();
    if (!dir.endsWith(".key") || pathToFileURL(dir).href.toLowerCase().startsWith(root)) throw new Error();
    const { privateKey, publicKey } = generateKeyPairSync("ed25519");
    const secret = privateKey.export({ type: "pkcs8", format: "der" }).toString("base64");
    writeFileSync(dir, secret, { flag: "wx", mode: 0o600 });
    console.log(publicPin(publicKey)); // public pin only
    return;
  }
  if (!["test", "sign", "validate"].includes(mode)) throw new Error();
  const test = mode === "test";
  const privateKey = test ? generateKeyPairSync("ed25519").privateKey : createPrivateKey({
    key: Buffer.from(process.env.OVERLAY_SIGNING_KEY, "base64"), type: "pkcs8", format: "der",
  });
  const publicKey = createPublicKey(privateKey);
  const pin = publicPin(publicKey);
  if (test) {
    writeFileSync(join(dir, "test.pub"), pin);
  } else {
    const expected = readFileSync(new URL("../src-tauri/updater.pub", import.meta.url), "utf8").trim();
    if (pin !== expected) throw new Error();
    if (mode === "validate") {
      // Never sign a caller-supplied payload or a valid release manifest in this mode.
      if (process.argv.length !== 3) throw new Error();
      const challenge = Buffer.concat([
        Buffer.from("PoEEngine-Overlay/signing-check/v1\0"), randomBytes(32),
      ]);
      const signature = sign(null, challenge, privateKey);
      // Import the checked-in pin independently of the signer's derived public key.
      const verifier = await webcrypto.subtle.importKey(
        "raw", Buffer.from(expected, "base64"), "Ed25519", false, ["verify"],
      );
      if (!await webcrypto.subtle.verify("Ed25519", verifier, signature, challenge)) throw new Error();
      console.log("Ed25519 challenge verified against the Overlay public key.");
      return;
    }
  }
  const bytes = readFileSync(join(dir, "inventory.json"));
  const payload = bytes.toString("utf8");
  const inventory = JSON.parse(payload);
  if (!test && process.env.GITHUB_REF_NAME !== "v" + inventory.version) throw new Error();
  const signature = sign(null, bytes, privateKey);
  if (!verify(null, bytes, publicKey, signature)) throw new Error();
  const result = JSON.stringify({ payload, signature: signature.toString("base64") });
  if (Buffer.byteLength(result) > 4 * 1024 * 1024) throw new Error();
  writeFileSync(join(dir, "overlay-update.json"), result);
}

try {
  await main();
} catch {
  console.error("Update signing failed. Check mode, paths, archive inventory, version and Ed25519 key pair.");
  process.exitCode = 1;
}
