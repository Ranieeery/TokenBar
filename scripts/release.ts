import { copyFileSync, existsSync, mkdirSync, readFileSync, statSync, writeFileSync } from "node:fs";
import { resolve } from "node:path";

interface TauriConf {
  productName: string;
  version: string;
}

const root = process.cwd();
const confPath = resolve(root, "src-tauri", "tauri.conf.json");
const conf = JSON.parse(readFileSync(confPath, "utf8")) as TauriConf;

const skipBuild = process.argv.includes("--skip-build");

if (!skipBuild) {
  const proc = Bun.spawnSync(["bun", "run", "tauri", "build"], {
    cwd: root,
    stdio: ["inherit", "inherit", "inherit"],
  });
  if (proc.exitCode !== 0) {
    process.exit(proc.exitCode ?? 1);
  }
}

const exeSrc = resolve(root, "target", "release", "tokenbar.exe");
const setupName = `${conf.productName}_${conf.version}_x64-setup.exe`;
const portableName = `${conf.productName}_${conf.version}_x64-portable.exe`;
const setupSrc = resolve(root, "target", "release", "bundle", "nsis", setupName);

if (!existsSync(exeSrc)) {
  console.error(`Missing release executable: ${exeSrc}`);
  process.exit(1);
}
if (!existsSync(setupSrc)) {
  console.error(`Missing NSIS installer: ${setupSrc}`);
  process.exit(1);
}

const outDir = resolve(root, "release");
mkdirSync(outDir, { recursive: true });

const setupDst = resolve(outDir, setupName);
const portableDst = resolve(outDir, portableName);

copyFileSync(setupSrc, setupDst);
copyFileSync(exeSrc, portableDst);

function sha256File(filePath: string): string {
  const hasher = new Bun.CryptoHasher("sha256");
  hasher.update(readFileSync(filePath));
  return hasher.digest("hex");
}

function formatMiB(filePath: string): string {
  return (statSync(filePath).size / (1024 * 1024)).toFixed(2);
}

const setupHash = sha256File(setupDst);
const portableHash = sha256File(portableDst);
const sumsContent = `${setupHash}  ${setupName}\n${portableHash}  ${portableName}\n`;
const sumsPath = resolve(outDir, "SHA256SUMS.txt");
writeFileSync(sumsPath, sumsContent, "utf8");

console.log(`Release artifacts ready in ${outDir}:`);
console.log(`  - ${setupName} (${formatMiB(setupDst)} MiB)`);
console.log(`  - ${portableName} (${formatMiB(portableDst)} MiB)`);
console.log(`  - SHA256SUMS.txt`);
