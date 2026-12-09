/**
 * Export names of the ts generator: every segment of the event key in camelCase.
 */

/** Names the module itself exports */
export const MODULE_NAMES: ReadonlySet<string> = new Set([
  "binding",
  "AppFields",
  "createAnalytics",
]);

/** Words that cannot be a `const` name in a module (reserved words, strict mode, TS) */
const RESERVED = new Set([
  "arguments",
  "await",
  "break",
  "case",
  "catch",
  "class",
  "const",
  "continue",
  "debugger",
  "default",
  "delete",
  "do",
  "else",
  "enum",
  "eval",
  "export",
  "extends",
  "false",
  "finally",
  "for",
  "function",
  "if",
  "implements",
  "import",
  "in",
  "instanceof",
  "interface",
  "let",
  "new",
  "null",
  "package",
  "private",
  "protected",
  "public",
  "return",
  "static",
  "super",
  "switch",
  "this",
  "throw",
  "true",
  "try",
  "typeof",
  "undefined",
  "var",
  "void",
  "while",
  "with",
  "yield",
]);

const WORD_SEPARATOR = /[^\p{L}\p{Nl}\p{Nd}\p{Mn}\p{Mc}]+/u;

/**
 * `app::catalog::sort_column` -> `appCatalogSortColumn`. Words are the runs of letters, digits and
 * combining marks in the key; the first starts lowercase, the others uppercase (a word that starts
 * with a digit gets a `_` before it instead), the rest of each word is kept. A name that would not start with a letter gets a leading `_`, a reserved word or a
 * name of the module a trailing `_`. null when the key has no letter or digit.
 */
export function exportName(key: string): string | null {
  const words = key.split(WORD_SEPARATOR).filter((word) => word.length > 0);
  if (words.length === 0) return null;
  const name = words
    .map((word, index) => {
      const [head = "", ...rest] = word;
      if (index === 0) return head.toLowerCase() + rest.join("");
      // A word that starts with a digit keeps its separator: `9_ili_10` and `9_ili10` differ
      if (/^\p{Nd}/u.test(head)) return `_${word}`;
      return head.toUpperCase() + rest.join("");
    })
    .join("");
  if (!/^[\p{L}\p{Nl}]/u.test(name)) return `_${name}`;
  if (RESERVED.has(name) || MODULE_NAMES.has(name)) return `${name}_`;
  return name;
}

const IDENTIFIER = /^[\p{L}\p{Nl}_$][\p{L}\p{Nl}\p{Nd}\p{Mn}\p{Mc}\p{Pc}$]*$/u;

/**
 * A property key as written in an object type or literal: bare when it is an identifier, else a
 * string. In an object literal `__proto__` (bare or quoted) sets the prototype, so there it is a
 * computed key.
 */
export function propertyKey(name: string, literal = false): string {
  if (literal && name === "__proto__") return '["__proto__"]';
  return IDENTIFIER.test(name) ? name : JSON.stringify(name);
}
