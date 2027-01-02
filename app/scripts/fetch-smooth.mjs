// Puts the Smooth setup file named in src-tauri/taskbar/smooth.json where the
// installer picks it up. It is checked against the hash there, so what ships
// is exactly the release that was chosen.
import { createHash } from "node:crypto";
import { readFile, rename, writeFile } from "node:fs/promises";

const dir = new URL("../src-tauri/taskbar/", import.meta.url);
const wanted = JSON.parse(await readFile(new URL("smooth.json", dir), "utf8"));
const file = new URL("smooth-setup.exe", dir);
const matches = (bytes) =>
  bytes.length === wanted.size && createHash("sha256").update(bytes).digest("hex") === wanted.sha256;

const present = await readFile(file).catch(() => null);
if (!present || !matches(present)) {
  console.log(`Fetching Smooth ${wanted.version}`);
  const response = await fetch(wanted.url);
  if (!response.ok) throw new Error(`Smooth could not be fetched: HTTP ${response.status}`);
  const bytes = Buffer.from(await response.arrayBuffer());
  if (!matches(bytes)) throw new Error("The Smooth setup file is not the one named in smooth.json");
  const part = new URL("smooth-setup.exe.part", dir);
  await writeFile(part, bytes);
  await rename(part, file);
}
