// CVR v2.6.0 scripts/prebuild.mjs resource mapping, pinned per target.
// No package installation, shell plugin or runtime downloader.
import { createHash } from "node:crypto";
import { spawn } from "node:child_process";
import { existsSync, readFileSync, mkdirSync, renameSync, writeFileSync, rmSync, lstatSync } from "node:fs";
import { gunzipSync, inflateRawSync } from "node:zlib";
import { fileURLToPath } from "node:url";

process.chdir(fileURLToPath(new URL("../src-tauri/", import.meta.url)));
const manifest = JSON.parse(readFileSync("core-assets.json", "utf8"));
const target = process.argv.slice(2).find(arg => arg !== "--verify") || {
  "darwin-arm64": "aarch64-apple-darwin", "darwin-x64": "x86_64-apple-darwin",
  "win32-x64": "x86_64-pc-windows-msvc", "linux-x64": "x86_64-unknown-linux-gnu",
}[`${process.platform}-${process.arch}`];
const core = manifest.targets[target];
if (!core) throw Error(`No pinned Mihomo for ${target}`);
const verifyOnly = process.argv.includes("--verify");
const sha = data => createHash("sha256").update(data).digest("hex");
function checked(path, digest) {
  if (!lstatSync(path).isFile()) throw Error(`Not a regular file: ${path}`);
  const bytes = readFileSync(path);
  if (sha(bytes) !== digest) throw Error(`SHA-256 mismatch: ${path}`);
  return bytes;
}

async function fetchAsset({ file, sha256 }, url) {
  const path = `.core-cache/${file}`;
  if (!existsSync(path) && !verifyOnly) {
    const tmp = path + "." + process.pid;
    try {
      console.log("Fetching", file);
      await new Promise((resolve, reject) => {
        const child = spawn("curl", ["-fLsS", "--proto", "=https", "--proto-redir", "=https",
          "--retry", "3", "--connect-timeout", "30", "-o", tmp, url], { stdio: "inherit" });
        child.on("error", reject);
        child.on("exit", code => code === 0 ? resolve() : reject(Error(`Download failed: ${file}`)));
      });
      checked(tmp, sha256);
      renameSync(tmp, path);
    } finally { rmSync(tmp, { force: true }); }
  }
  return checked(path, sha256);
}

// The pinned Windows archive has a single deflated .exe. Never extract paths from a zip.
function unzip(data) {
  const end = data.lastIndexOf(Buffer.from("504b0506", "hex"));
  const central = data.readUInt32LE(end + 16);
  const offset = data.readUInt32LE(central + 42);
  if (end < 0 || data.readUInt16LE(end + 10) !== 1 || data.readUInt16LE(central + 10) !== 8 ||
      data.readUInt32LE(offset) !== 0x04034b50) throw Error("Unexpected zip format");
  const start = offset + 30 + data.readUInt16LE(offset + 26) + data.readUInt16LE(offset + 28);
  return inflateRawSync(data.subarray(start, start + data.readUInt32LE(central + 20)));
}

function install(path, bytes, mode) {
  if (verifyOnly || existsSync(path) && sha(readFileSync(path)) === sha(bytes)) {
    checked(path, sha(bytes));
    if (mode === 0o755 && process.platform !== "win32" && !(lstatSync(path).mode & 0o100)) {
      throw Error(`Missing executable permission: ${path}`);
    }
    return;
  }
  const tmp = path + "." + process.pid;
  writeFileSync(tmp, bytes, { mode, flag: "wx" });
  renameSync(tmp, path);
}

async function binary() {
  const data = await fetchAsset(core,
    `https://github.com/MetaCubeX/mihomo/releases/download/${manifest.version}/${core.file}`);
  const windows = target.includes("windows");
  const exe = windows ? unzip(data) : gunzipSync(data);
  const valid = windows
    ? exe.readUInt16LE(0) === 0x5a4d && exe.readUInt16LE(exe.readUInt32LE(60) + 4) === 0x8664
    : target.includes("linux")
      ? exe.readUInt32BE(0) === 0x7f454c46 && exe.readUInt16LE(18) === 62
      : exe.readUInt32LE(0) === 0xfeedfacf &&
        exe.readUInt32LE(4) === (target.startsWith("aarch64") ? 0x100000c : 0x1000007);
  if (!valid) throw Error(`Mihomo architecture mismatch: ${target}`);
  install(`binaries/pico-mihomo-${target}${windows ? ".exe" : ""}`, exe, 0o755);
}
for (const dir of ["binaries", ".core-cache", "resources/geo"]) mkdirSync(dir, { recursive: true });
await Promise.all([binary(), ...Object.entries(manifest.geo).map(async ([name, asset]) => {
  const data = await fetchAsset(asset,
    `https://raw.githubusercontent.com/MetaCubeX/meta-rules-dat/${manifest.geoCommit}/${asset.file}`);
  install("resources/geo/" + name, data, 0o644);
})]);
console.log(`Verified Mihomo ${manifest.version} (${target}), Geo ${manifest.geoDate}`);
