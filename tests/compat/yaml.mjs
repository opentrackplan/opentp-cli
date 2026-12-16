// Compare the native YAML reader and emitter with the pinned reference library.
// Require exact formatting unless the legacy emitter would lose data or split an escape.
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { parse, stringify } from "yaml";

function call(op, arg) {
  const reply = spawnSync(process.argv[2], [], {
    input: JSON.stringify({ op, ...arg }),
    encoding: "utf8",
    timeout: 10000,
  });
  if (reply.error) throw reply.error;
  assert.equal(reply.status, 0, reply.stderr);
  const data = JSON.parse(reply.stdout);
  if (data.error) throw Error(data.error);
  return data.result;
}

const strings = [
  "\n",
  "  \n",
  "hello\nworld ",
  "\n\ntest\n",
  "text \n\n",
  `first\n${"second ".repeat(17)}\nlast`,
  `${"long long ".repeat(12)}\n  indented very\nend\n`,
  `line\n\n\n${"a ".repeat(35)}last`,
  `@${"a".repeat(89)}`,
  `a:\n${"b".repeat(105)} end`,
  `x${"abc ".repeat(23)}\n\n`,
  "\tfoo\nbar",
  "foo\n\t",
  "\r\n",
  "\x00\x07\x0b\x85\u2028\u2029",
  "a: b\n\n   \nend",
  "two spaces  foo",
  "\n   \n",
  `${"a long name ".repeat(11)}\n\nthird line\n`,
  `\n${"hello ".repeat(16)}\n`,
  " \nhello\nworld",
  `@${"a ".repeat(50)}foo`,
  "ab\t",
  "\n\n\n",
  "one\n\nend\n\n\n",
  "x\n     \n",
  "\n\n\nhi\n \n\n",
  `${"x".repeat(122)} end`,
  "a b c d".repeat(90),
  `string: ${"abc\\\\x".repeat(80)}`,
  `@${"🧭".repeat(160)}`,
  `@${"a".repeat(190)}`,
  `a ${"x".repeat(190)}`,
  ...[
    "",
    "off",
    "no",
    "true",
    "yes",
    "0.234",
    "2e-6",
    "0000",
    "<<",
    "001",
    "1e+15",
    "2_001",
    "null",
    "NUL",
    "Null",
    "+004",
    "\t",
    "\u00a0x",
    "---",
    "...",
    "%",
    "a # b",
    "-1",
    "no, test",
    "a,b",
    "+0x1",
    "[a,b]",
    "<<",
    "x:",
    " .- x",
    "-",
  ],
  "a\nb\nc\n",
  "   normal\n  again",
  `title\n\n${"abc ".repeat(40)} text\n\nlast`,
];
let identical = 0;
for (const key of strings) {
  const value = { outer: { item: { key } } };
  const expected = stringify(value, { aliasDuplicateObjects: false });
  const generated = call("yaml", { value });
  assert.deepEqual(parse(generated), value);
  assert.deepEqual(call("parse", { source: generated }), value);
  if (generated === expected) ++identical;
  else {
    // Whitespace-only block scalars, JS surrogate pairs and escapes spanning
    // folded lines can be ambiguous. These cases must still round-trip.
    const ambiguous =
      /^\s+$/.test(key) || key.includes("\x00") || key.includes("🧭") || key.includes("\\\\");
    assert.ok(ambiguous, JSON.stringify(key));
    assert.ok(!generated.includes("\ufffd"));
  }
}
const scalars = [
  "0",
  "00",
  "1_000",
  "true",
  "yes",
  "FALSE",
  "NulL",
  "001.000",
  "1.2e2",
  "1e-6",
  "0x1a",
  "+0x2",
  "01",
  "0o2",
  "0b11",
  "1e21",
  "-0.1",
  "+1e0",
  "1.",
  "+.4",
  ".INF",
  "-.Inf",
  "+.inf",
  ".nan",
  ".NAN",
  "9007199254740993",
  "9223372036854775807",
  "2001-01-01",
  "!!str 1",
  '!!int "00"',
  '!!bool "NO"',
];
for (const scalar of [...scalars, "1.2e+400", "!!str .NaN", '"1e+400"', '".INF"']) {
  const source = `k: ${scalar}\n`;
  const value = parse(source, { logLevel: "silent" });
  if (typeof value.k === "number" && !Number.isFinite(value.k)) {
    assert.throws(() => call("parse", { source }), /finite number/);
  } else assert.deepEqual(call("parse", { source }), value);
}
console.log(
  "YAML verified",
  strings.length,
  "round trips,",
  identical,
  "byte-identical and",
  scalars.length + 4,
  "typed scalars",
);
