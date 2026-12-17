import { readFileSync } from "node:fs";

const cargo = readFileSync(new URL("../../Cargo.toml", import.meta.url), "utf8");
export const [, version] = cargo.match(/^version = "([^"]+)"/m);
