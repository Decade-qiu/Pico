// The matrix never writes to a GitHub Release. One job verifies and publishes
// the exact installer set from this run, after every target has finished.
import { createHash, createPublicKey, verify } from "node:crypto";
import { copyFileSync, lstatSync, mkdirSync, readdirSync, readFileSync, statSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { pathToFileURL } from "node:url";

const repo = "Decade-qiu/Pico";
// Each entry maps the published suffix to the exact Tauri output. The first
// file is the signed updater. The bundle tree can also contain linuxdeploy's
// own AppImages, extracted apps and output from previous builds.
function targets(version) {
  const base = `Pico_${version}_`;
  return {
    "darwin-aarch64": [
      ["aarch64.app.tar.gz", "macos/Pico.app.tar.gz"],
      ["aarch64.dmg", `dmg/${base}aarch64.dmg`],
    ],
    "darwin-x86_64": [
      ["x86_64.app.tar.gz", "macos/Pico.app.tar.gz"],
      ["x86_64.dmg", `dmg/${base}x64.dmg`],
    ],
    "windows-x86_64": [
      ["x64-setup.exe", `nsis/${base}x64-setup.exe`],
      ["x64.msi", `msi/${base}x64_en-US.msi`],
    ],
    "linux-x86_64": [
      ["amd64.AppImage", `appimage/${base}amd64.AppImage`],
      ["amd64.deb", `deb/${base}amd64.deb`],
      ["x86_64.rpm", `rpm/Pico-${version}-1.x86_64.rpm`],
    ],
  };
}

function requireValid(value, message) {
  if (!value) throw new Error(message);
}

export function checkVersion(version, tag, prior) {
  const valid = /^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)$/;
  requireValid(valid.test(version) && tag === "v" + version, "Expected a matching stable version tag");
  if (prior) {
    requireValid(prior.startsWith("v") && valid.test(prior.slice(1)), "Unexpected previous release tag");
    const previous = prior.slice(1).split(".").map(BigInt);
    const delta = version.split(".").map((n, i) => BigInt(n) - previous[i]).find(d => d !== 0n);
    requireValid(delta > 0n, "Release must be newer than the latest stable version");
  }
}

const read = (file) => readFileSync(file, "utf8").trim();
const decode = (s) => Buffer.from(s, "base64");
const lines = (s) => decode(s).toString().trim().split(/\r?\n/);

// Tauri CLI's version-bound minisign format. Verify both signatures against
// the public key embedded in the app, including the trusted version comment.
export function verifyAsset(bytes, signature, pubkey, version) {
  const key = decode(lines(pubkey)[1]);
  const [, packet, comment, global] = lines(signature);
  const sig = decode(packet);
  requireValid(key.length === 42 && sig.length === 74 && sig.subarray(0, 2).toString() === "ED"
    && key.subarray(2, 10).equals(sig.subarray(2, 10)), "Wrong signing key or packet");
  const publicKey = createPublicKey({ format: "jwk", key: {
    kty: "OKP", crv: "Ed25519", x: key.subarray(10).toString("base64url"),
  } });
  const payload = sig.subarray(10);
  const trusted = comment.slice("trusted comment: ".length);
  requireValid(comment.startsWith("trusted comment: ") && trusted.split("\t").includes("version:" + version)
    && verify(null, createHash("blake2b512").update(bytes).digest(), publicKey, payload)
    && verify(null, Buffer.concat([payload, Buffer.from(trusted)]), publicKey, decode(global)),
  "Invalid update signature or signed version");
}

export function stage(target, root, version, out = "staged") {
  mkdirSync(out, { recursive: true });
  for (const [i, [suffix, source]] of targets(version)[target].entries()) {
    for (const extra of i === 0 ? ["", ".sig"] : [""]) {
      const file = join(root, source + extra);
      const info = lstatSync(file, { throwIfNoEntry: false });
      requireValid(info?.isFile() && info.size > 0, `Missing or invalid release file: ${file}`);
      copyFileSync(file, join(out, `Pico_${version}_${suffix}${extra}`));
    }
  }
}

export function manifest(dir, version, notes, pubkey) {
  const platforms = {};
  for (const [target, files] of Object.entries(targets(version))) {
    for (const [i, [suffix]] of files.entries()) {
      const name = `Pico_${version}_${suffix}`;
      const file = join(dir, name);
      const size = statSync(file).size;
      requireValid(size > 0, "Empty asset " + name);
      if (i !== 0) continue;
      requireValid(size <= 192 * 1024 * 1024, "Update too large");
      const signature = read(file + ".sig");
      verifyAsset(readFileSync(file), signature, pubkey, version);
      platforms[target] = {
        url: `https://github.com/${repo}/releases/download/v${version}/${name}`, signature, size,
      };
    }
  }
  return { version, notes: notes.slice(0, 8192), pub_date: new Date().toISOString(), platforms };
}

export function verifyUploads(dir, assets) {
  const names = readdirSync(dir);
  requireValid(names.length === assets.length, "Unexpected asset count");
  for (const name of names) {
    const remote = assets.find(a => a.name === name);
    const data = readFileSync(join(dir, name));
    requireValid(remote?.state === "uploaded" && remote.size === data.length &&
      remote.digest === "sha256:" + createHash("sha256").update(data).digest("hex"), "Missing or mismatched upload " + name);
  }
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const [, , command, target, root] = process.argv;
  const { GITHUB_REF_NAME, GITHUB_REPOSITORY, TAURI_UPDATER_PUBLIC_KEY: key } = process.env;
  const { version } = JSON.parse(read("src-tauri/tauri.conf.json"));
  requireValid(GITHUB_REPOSITORY === repo && key?.trim(), "Missing official repository or release public key");
  checkVersion(version, GITHUB_REF_NAME);
  switch (command) {
    case "configure":
      requireValid(JSON.parse(read("package.json")).version === version &&
        read("src-tauri/Cargo.toml").match(/^version = "([^"]+)"/m)?.[1] === version, "Inconsistent app versions");
      writeFileSync("src-tauri/release.conf.json", JSON.stringify({
        bundle: { createUpdaterArtifacts: true }, plugins: { updater: { pubkey: key.trim() } },
      }));
      break;
    case "stage":
      stage(target, resolve(root), version);
      break;
    case "manifest":
      checkVersion(version, GITHUB_REF_NAME, read("prior-tag.txt"));
      writeFileSync("staged/latest.json", JSON.stringify(manifest("staged", version, read("notes.md"), key)));
      break;
    case "verify":
      verifyUploads("staged", JSON.parse(read("uploads.json")));
      break;
    default: throw new Error("Unknown release step");
  }
}
