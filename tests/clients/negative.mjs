// Do not mistake a missing toolchain or an invalid module for successful type checking.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

const [, , ext, log] = process.argv;
const diagnostics = readFileSync(log, "utf8").split(/\r?\n/);
const reasons = [
  /authMethod/i,
  /sms/i,
  /String|type mismatch/i,
  /eventName|extra argument/i,
  /Int|Methods|type mismatch/i,
  /onboarding/i,
  /AuthMethod|Methods|__Dictionary|type mismatch|cannot convert/i,
];
for (const [i, reason] of reasons.entries()) {
  const line = i + (ext === "kt" ? 6 : 5);
  const match = diagnostics.find((row) => row.includes(`Bad.${ext}:${line}:`) && reason.test(row));
  assert.ok(match, `Missing compiler diagnostic on line ${line}:\n${diagnostics.slice(-55).join("\n")}`);
  console.log("Rejected: " + match.slice(match.indexOf("Bad.")));
}
