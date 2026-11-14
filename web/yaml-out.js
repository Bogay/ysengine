// The YAML and JSON writer of `fs` write effects, for pages without the
// web/render build. It is a line-by-line copy of src/yaml_out.rs (read that
// file for the rules), and writes the same bytes: both are checked against
// src/testdata/yaml/ (cargo test yaml_out; node web/yaml-out.test.mjs).

const FLOW_MAX = 8;

/** v as a YAML document, ending in a newline. */
export function toYaml(v) {
  if (isFlow(v)) return `${inline(v)}\n`;
  const out = [];
  block(v, 0, out);
  return out.join('');
}

/** v as indented JSON, keys and numbers as in YAML, ending in a newline. */
export function toJson(v) {
  const out = [];
  json(v, 0, out);
  return `${out.join('')}\n`;
}

/** A number as String(x), with any whole number below 2^53 as an integer
 *  (-0 is 0). Not-a-number and infinities are null. */
export function number(x) {
  if (!Number.isFinite(x)) return null;
  if (Number.isInteger(x) && Math.abs(x) < 2 ** 53) return String(x === 0 ? 0 : x);
  return String(x);
}

const isScalar = (v) => v === null || typeof v !== 'object';
const isMap = (v) => v !== null && typeof v === 'object' && !Array.isArray(v);

function isFlow(v) {
  if (Array.isArray(v)) return v.length <= FLOW_MAX && v.every(isScalar);
  if (isMap(v)) {
    const vals = Object.values(v);
    return vals.length <= FLOW_MAX && vals.every(isScalar);
  }
  return true;
}

/** Code point order (UTF-8 byte order), not UTF-16 order. */
export function cmpCodePoints(a, b) {
  const x = [...a], y = [...b];
  for (let i = 0; i < Math.min(x.length, y.length); i++) {
    const d = x[i].codePointAt(0) - y[i].codePointAt(0);
    if (d) return d;
  }
  return x.length - y.length;
}

/** Keys in writing order: id, name, then the rest by code point. */
export function keys(m) {
  const rank = (k) => (k === 'id' ? 0 : k === 'name' ? 1 : 2);
  return Object.keys(m).sort((a, b) => rank(a) - rank(b) || cmpCodePoints(a, b));
}

function inline(v) {
  if (Array.isArray(v)) return `[${v.map((x) => scalar(x, true)).join(', ')}]`;
  if (isMap(v)) return `{${keys(v).map((k) => `${string(k, true)}: ${scalar(v[k], true)}`).join(', ')}}`;
  return scalar(v, false);
}

function scalar(v, flow) {
  if (v === null || v === undefined) return 'null';
  if (typeof v === 'boolean') return String(v);
  if (typeof v === 'number') return number(v) ?? (Number.isNaN(v) ? '.nan' : v < 0 ? '-.inf' : '.inf');
  if (typeof v === 'string') return string(v, flow);
  return inline(v);
}

function block(v, indent, out) {
  const pad = ' '.repeat(indent);
  if (isMap(v)) {
    for (const k of keys(v)) {
      const child = v[k];
      out.push(pad, string(k, false), ':');
      if (isFlow(child)) out.push(' ', inline(child), '\n');
      else if (isMap(child)) { out.push('\n'); block(child, indent + 2, out); }
      else { out.push('\n'); block(child, indent, out); }
    }
  } else if (Array.isArray(v)) {
    for (const item of v) {
      out.push(pad, '-');
      if (isFlow(item)) out.push(' ', inline(item), '\n');
      else {
        // The item's first line goes after the dash.
        const inner = [];
        block(item, indent + 2, inner);
        out.push(' ', inner.join('').slice(indent + 2));
      }
    }
  } else {
    out.push(pad, inline(v), '\n');
  }
}

function json(v, indent, out) {
  const pad = ' '.repeat(indent + 2);
  if (Array.isArray(v) && v.length) {
    out.push('[\n');
    v.forEach((x, i) => {
      out.push(pad);
      json(x, indent + 2, out);
      out.push(i + 1 < v.length ? ',\n' : '\n');
    });
    out.push(' '.repeat(indent), ']');
  } else if (isMap(v) && Object.keys(v).length) {
    out.push('{\n');
    const ks = keys(v);
    ks.forEach((k, i) => {
      out.push(pad, JSON.stringify(k), ': ');
      json(v[k], indent + 2, out);
      out.push(i + 1 < ks.length ? ',\n' : '\n');
    });
    out.push(' '.repeat(indent), '}');
  } else if (Array.isArray(v)) out.push('[]');
  else if (isMap(v)) out.push('{}');
  else if (typeof v === 'number') out.push(number(v) ?? 'null');
  else out.push(JSON.stringify(v ?? null));
}

function needsEscape(c) {
  const n = c.codePointAt(0);
  return n < 0x20 || (n >= 0x7f && n <= 0x9f) || [0x2028, 0x2029, 0xfeff, 0xfffe, 0xffff].includes(n);
}

const RESERVED = ['null', 'true', 'false', 'y', 'yes', 'n', 'no', 'on', 'off', '~', '<<', '='];

function plain(s, flow) {
  if (!s) return false;
  const chars = [...s];
  const first = chars[0], last = chars[chars.length - 1];
  if (first === ' ' || first === '\t' || last === ' ' || last === '\t' || last === ':') return false;
  if ('-?:,[]{}#&*!|>\'"%@`+.'.includes(first) || (first >= '0' && first <= '9')) return false;
  if (chars.some(needsEscape) || s.includes(': ') || s.includes(' #')) return false;
  if (flow && chars.some((c) => ',[]{}:'.includes(c))) return false;
  return !RESERVED.includes(s.toLowerCase());
}

function string(s, flow) {
  if (plain(s, flow)) return s;
  if (![...s].some(needsEscape)) return `'${s.replaceAll("'", "''")}'`;
  let out = '"';
  for (const c of s) {
    if (c === '"') out += '\\"';
    else if (c === '\\') out += '\\\\';
    else if (c === '\n') out += '\\n';
    else if (c === '\t') out += '\\t';
    else if (c === '\r') out += '\\r';
    else if (needsEscape(c)) out += `\\u${c.codePointAt(0).toString(16).padStart(4, '0')}`;
    else out += c;
  }
  return `${out}"`;
}
