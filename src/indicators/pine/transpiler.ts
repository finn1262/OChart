/**
 * Original O-Chart transpiler for a documented subset of Pine Script v5.
 * No TradingView source, Pine stdlib or branding is used.
 */
import type {
  Bar,
  IndicatorInputDef,
  IndicatorInputs,
  IndicatorResult,
  IndicatorStyleDef,
  Plot,
  ScriptCompileError,
  ScriptLanguage,
  ScriptModule,
} from '../../shared/types.js';
import type { ScriptRuntime } from '../../shared/contracts.js';
import { executeScript } from '../quickjs-core.js';
import { normalizeIndicatorStyles, resolveIndicatorConfiguration } from '../settings.js';
import { PINE_RUNTIME_SOURCE } from './runtime.js';

export type PineCompileResult =
  | { readonly ok: true; readonly code: string; readonly module: ScriptModule }
  | { readonly ok: false; readonly error: ScriptCompileError };

type PineError = Extract<PineCompileResult, { readonly ok: false }>;

function isPineError(value: unknown): value is PineError {
  return typeof value === 'object' && value !== null && 'ok' in value && value.ok === false;
}

interface ExprToken {
  readonly text: string;
}

interface Statement {
  readonly line: number;
  readonly indent: number;
  readonly text: string;
}

interface Context {
  readonly statements: readonly Statement[];
  readonly scalarVars: Set<string>;
  readonly seriesVars: Set<string>;
  readonly inputs: IndicatorInputDef[];
  readonly styles: IndicatorStyleDef[];
  readonly hoisted: string[];
  readonly preDecls: string[];
  readonly preStatements: string[];
  readonly body: string[];
  readonly name: string;
  pane: 'overlay' | 'pane';
  taCount: number;
  inlineCount: number;
  plotCount: number;
  background: boolean;
}

/** Palette mirrors the sandboxed runtime's color.* map for static style metadata. */
const PINE_COLOR_HEX: Readonly<Record<string, string>> = {
  red: '#ef5350', green: '#26a69a', blue: '#42a5f5', orange: '#ff9800',
  yellow: '#ffeb3b', purple: '#ab47bc', white: '#ffffff', gray: '#9e9e9e',
  aqua: '#00bcd4', teal: '#009688', lime: '#cddc39', navy: '#1e3a5f',
  maroon: '#8b0000', black: '#000000', silver: '#b0bec5',
};

/** Resolves a plot color expression to its static default hex when known at compile time. */
function staticColorDefault(colorJs: string): string | undefined {
  const literal = stringLiteral(colorJs);
  if (literal !== undefined && /^#[0-9a-fA-F]{3,8}$/.test(literal)) return literal;
  const named = /^__pine\.colors\[['"]([A-Za-z]+)['"]\]$/.exec(colorJs);
  if (named?.[1]) return PINE_COLOR_HEX[named[1]];
  return undefined;
}

/** Wraps a plot colour so an editable style override wins over the script literal. */
function styledColor(styleKey: string, colorJs: string): string {
  return `(typeof styles === 'object' && styles !== null && typeof styles[${jsString(styleKey)}] === 'string' ? styles[${jsString(styleKey)}] : ${colorJs})`;
}

function registerPineStyle(ctx: Context, id: string, title: string, colorJs: string): void {
  const staticDefault = staticColorDefault(colorJs);
  if (staticDefault === undefined) return;
  const label = `${title} color`.slice(0, 80);
  ctx.styles.push({ key: id, label, default: staticDefault });
}

const TA_FUNCS: Readonly<Record<string, number>> = {
  sma: 2, ema: 2, rsi: 2, macd: 4, highest: 2, lowest: 2, tr: 0, crossover: 2,
};
const MATH_FUNCS = new Set([
  'max', 'min', 'abs', 'sqrt', 'pow', 'round', 'floor', 'ceil', 'log', 'exp', 'sign', 'avg',
]);
const INPUT_FUNCS = new Set(['int', 'float', 'bool', 'string', 'color', 'source']);
const BUILTIN_SERIES = new Set(['open', 'high', 'low', 'close', 'volume', 'hl2', 'hlc3', 'ohlc4']);
const SHAPE_STYLES = new Set(['circle', 'triangleup', 'triangledown', 'square', 'diamond']);
const SHAPE_LOCATIONS = new Set(['abovebar', 'belowbar', 'absolute', 'top', 'bottom']);

function fail(message: string, line: number, unsupported: string): PineError {
  return { ok: false, error: { message, line, unsupported } };
}

function hashId(source: string): string {
  let hash = 0x811c9dc5;
  for (let i = 0; i < source.length; i++) {
    hash ^= source.charCodeAt(i);
    hash = Math.imul(hash, 0x01000193) >>> 0;
  }
  return `pine-${hash.toString(16).padStart(8, '0')}`;
}

function tokenizeExpr(expr: string, line: number): ExprToken[] | PineError {
  const tokens: ExprToken[] = [];
  let i = 0;
  while (i < expr.length) {
    const ch = expr[i] as string;
    if (/\s/.test(ch)) {
      i++;
      continue;
    }
    if (ch === "'" || ch === '"') {
      const quote = ch;
      const start = i++;
      while (i < expr.length && expr[i] !== quote) {
        if (expr[i] === '\\') i++;
        i++;
      }
      if (i >= expr.length) return fail('Unterminated string literal', line, 'syntax');
      i++;
      tokens.push({ text: expr.slice(start, i) });
      continue;
    }
    if (/[0-9]/.test(ch)) {
      const start = i++;
      while (i < expr.length && /[0-9.eE+]/.test(expr[i] as string)) i++;
      tokens.push({ text: expr.slice(start, i) });
      continue;
    }
    if (/[A-Za-z_]/.test(ch)) {
      const start = i++;
      while (i < expr.length && /[A-Za-z0-9_.]/.test(expr[i] as string)) i++;
      tokens.push({ text: expr.slice(start, i) });
      continue;
    }
    const two = expr.slice(i, i + 2);
    if (['==', '!=', '>=', '<=', ':=', '=>'].includes(two)) {
      tokens.push({ text: two });
      i += 2;
      continue;
    }
    if ('+-*/%?:()[],=<>!'.includes(ch)) {
      tokens.push({ text: ch });
      i++;
      continue;
    }
    return fail(`Unsupported character '${ch}' in expression`, line, 'syntax');
  }
  return tokens;
}

function validateBalanced(tokens: readonly ExprToken[], line: number): PineError | undefined {
  const stack: string[] = [];
  const pairs: Record<string, string> = { ')': '(', ']': '[' };
  for (const token of tokens) {
    if (token.text === '(' || token.text === '[') stack.push(token.text);
    else if (token.text === ')' || token.text === ']') {
      if (stack.pop() !== pairs[token.text]) return fail('Unbalanced parentheses or brackets', line, 'syntax');
    }
  }
  return stack.length === 0 ? undefined : fail('Unclosed parentheses or brackets', line, 'syntax');
}

/** Split call arguments at top-level commas. */
function splitArgs(text: string, line: number): string[] | PineError {
  const tokens = tokenizeExpr(text, line);
  if (isPineError(tokens)) return tokens;
  const balanced = validateBalanced(tokens, line);
  if (balanced) return balanced;
  const args: string[] = [];
  let start = 0;
  let depth = 0;
  for (let i = 0; i < tokens.length; i++) {
    const t = tokens[i]?.text ?? '';
    if (t === '(' || t === '[') depth++;
    else if (t === ')' || t === ']') depth--;
    else if (t === ',' && depth === 0) {
      args.push(tokens.slice(start, i).map((x) => x.text).join(' ').trim());
      start = i + 1;
    }
  }
  const last = tokens.slice(start).map((x) => x.text).join(' ').trim();
  if (last.length > 0) args.push(last);
  if (args.some((arg) => arg.length === 0)) return fail('Empty argument in call', line, 'syntax');
  return args;
}

function callNameAndArgs(text: string, line: number): { name: string; args: string[] } | PineError {
  const open = text.indexOf('(');
  if (open < 0 || !text.trimEnd().endsWith(')')) return fail('Expected a function call', line, 'syntax');
  const name = text.slice(0, open).trim();
  if (!/^[A-Za-z_][A-Za-z0-9_.]*$/.test(name)) return fail(`Invalid function name '${name}'`, line, 'syntax');
  const rawArgs = text.slice(open + 1, -1).trim();
  const args = rawArgs.length === 0 ? [] : splitArgs(rawArgs, line);
  if (isPineError(args)) return args;
  return { name, args };
}

function namedArgs(args: readonly string[], allowed: readonly string[], line: number, fn: string): Record<string, string> | PineError {
  const result: Record<string, string> = {};
  let positional = 0;
  for (const arg of args) {
    const eq = arg.indexOf('=');
    const isNamed = eq > 0 && !/[<>!=]$/.test(arg.slice(0, eq)) && /^[A-Za-z_][A-Za-z0-9_]*$/.test(arg.slice(0, eq).trim());
    if (isNamed) {
      const key = arg.slice(0, eq).trim();
      if (!allowed.includes(key)) return fail(`Unsupported '${fn}' argument '${key}'`, line, `${fn}.${key}`);
      result[key] = arg.slice(eq + 1).trim();
    } else {
      const key = allowed[positional];
      if (key === undefined) return fail(`Too many arguments to '${fn}'`, line, fn);
      result[key] = arg;
      positional++;
    }
  }
  return result;
}

function stringLiteral(value: string | undefined): string | undefined {
  if (value === undefined) return undefined;
  const trimmed = value.trim();
  if (/^'.*'$/.test(trimmed)) return trimmed.slice(1, -1);
  if (/^".*"$/.test(trimmed)) return trimmed.slice(1, -1);
  return undefined;
}

function jsString(value: string): string {
  return JSON.stringify(value);
}

function colorExpr(value: string, ctx: Context, line: number): string | PineError {
  const trimmed = value.trim();
  if (ctx.scalarVars.has(trimmed)) return trimmed;
  const literal = stringLiteral(value);
  if (literal !== undefined) return jsString(literal);
  const m = /^color\.([A-Za-z]+)$/.exec(trimmed);
  if (m?.[1]) return `__pine.colors[${jsString(m[1])}]`;
  return fail(`Unsupported color '${value}'`, line, 'color');
}

function numericLiteral(value: string | undefined, line: number): number | PineError {
  const text = value?.trim() ?? '';
  if (!/^[0-9]+(?:\.[0-9]+)?$/.test(text)) return fail(`Expected a numeric literal, got '${text}'`, line, 'syntax');
  const num = Number(text);
  return Number.isFinite(num) ? num : fail(`Invalid number '${text}'`, line, 'syntax');
}

function boolLiteral(value: string | undefined, line: number): boolean | PineError {
  const text = value?.trim();
  if (text === 'true' || text === 'false') return text === 'true';
  return fail(`Expected 'true' or 'false', got '${text ?? ''}'`, line, 'syntax');
}

function compilePreExpr(text: string, ctx: Context, line: number): string | PineError {
  const expr = text.trim();
  const tokens = tokenizeExpr(expr, line);
  if (isPineError(tokens)) return tokens;
  const balanced = validateBalanced(tokens, line);
  if (balanced) return balanced;
  if (tokens.length === 1) {
    const t = tokens[0]?.text ?? '';
    if (/^[0-9]+(?:\.[0-9]+)?$/.test(t)) return t;
    if (t === 'true' || t === 'false') return t;
    if (BUILTIN_SERIES.has(t)) return `__pine.p.${t}`;
    if (ctx.seriesVars.has(t)) return `__v_${t}`;
    if (ctx.scalarVars.has(t)) return t;
    return fail(`Unsupported identifier '${t}' in series argument`, line, `identifier:${t}`);
  }
  const call = callNameAndArgs(expr, line);
  if (isPineError(call)) return call;
  if (call.name.startsWith('ta.')) {
    const fn = call.name.slice(3);
    if (!(fn in TA_FUNCS)) return fail(`Unsupported function '${call.name}'`, line, call.name);
    return hoistTa(fn, call.args, ctx, line);
  }
  if (call.name.startsWith('input.')) {
    return inlineInput(call.name.slice(6), call.args, ctx, line);
  }
  if (call.name.startsWith('color.')) return colorExpr(call.name, ctx, line);
  return fail(`Unsupported expression '${expr}' in series argument`, line, call.name);
}

function hoistTa(fn: string, args: readonly string[], ctx: Context, line: number): string | PineError {
  const expected = TA_FUNCS[fn];
  if (expected === undefined) return fail(`Unsupported function 'ta.${fn}'`, line, `ta.${fn}`);
  if (args.length !== expected) return fail(`ta.${fn} expects ${expected} argument(s), got ${args.length}`, line, `ta.${fn}`);
  const compiled: string[] = [];
  for (const arg of args) {
    const value = compilePreExpr(arg, ctx, line);
    if (isPineError(value)) return value;
    compiled.push(value);
  }
  const id = `__ta${ctx.taCount++}`;
  ctx.hoisted.push(`const ${id} = __pine.ta.${fn}(${compiled.join(', ')});`);
  return id;
}

function inlineInput(kind: string, args: readonly string[], ctx: Context, line: number): string | PineError {
  if (!INPUT_FUNCS.has(kind)) return fail(`Unsupported function 'input.${kind}'`, line, `input.${kind}`);
  const parsed = namedArgs(args, ['defval', 'title', 'minval', 'maxval', 'options'], line, `input.${kind}`);
  if (isPineError(parsed)) return parsed;
  const defval = parsed['defval'] ?? '';
  const id = `__in${ctx.inlineCount++}`;
  const def = kind === 'int' || kind === 'float'
    ? numericLiteral(defval, line)
    : kind === 'bool'
      ? boolLiteral(defval, line)
      : stringLiteral(defval) !== undefined
        ? jsString(stringLiteral(defval) as string)
        : fail(`input.${kind} requires a literal default value`, line, `input.${kind}`);
  if (isPineError(def)) return def;
  ctx.hoisted.push(`const ${id} = ${typeof def === 'string' ? def : String(def)};`);
  return id;
}

class ExprParser {
  private p = 0;
  constructor(
    private readonly tokens: readonly ExprToken[],
    private readonly ctx: Context,
    private readonly line: number,
  ) {}

  parse(): string | PineError {
    const result = this.parseTernary();
    if (isPineError(result)) return result;
    if (this.p < this.tokens.length) {
      return fail(`Unexpected token '${this.tokens[this.p]?.text ?? ''}'`, this.line, 'syntax');
    }
    return result;
  }

  private peek(): string {
    return this.tokens[this.p]?.text ?? '';
  }

  private consume(): string {
    const text = this.peek();
    this.p++;
    return text;
  }

  private parseTernary(): string | PineError {
    const cond = this.parseOr();
    if (isPineError(cond)) return cond;
    if (this.peek() !== '?') return cond;
    this.consume();
    const yes = this.parseTernary();
    if (isPineError(yes)) return yes;
    if (this.peek() !== ':') return fail('Expected \':\' in ternary expression', this.line, 'syntax');
    this.consume();
    const no = this.parseTernary();
    if (isPineError(no)) return no;
    return `(__pine.ops.truthy(${cond}) ? ${yes} : ${no})`;
  }

  private parseOr(): string | PineError {
    let left = this.parseAnd();
    if (isPineError(left)) return left;
    while (this.peek() === 'or') {
      this.consume();
      const right = this.parseAnd();
      if (isPineError(right)) return right;
      left = `__pine.ops.or(${left}, ${right})`;
    }
    return left;
  }

  private parseAnd(): string | PineError {
    let left = this.parseComparison();
    if (isPineError(left)) return left;
    while (this.peek() === 'and') {
      this.consume();
      const right = this.parseComparison();
      if (isPineError(right)) return right;
      left = `__pine.ops.and(${left}, ${right})`;
    }
    return left;
  }

  private parseComparison(): string | PineError {
    let left = this.parseAdd();
    if (isPineError(left)) return left;
    const ops: Record<string, string> = { '==': 'eq', '!=': 'neq', '>': 'gt', '>=': 'ge', '<': 'lt', '<=': 'le' };
    while (this.peek() in ops) {
      const op = ops[this.consume()] as string;
      const right = this.parseAdd();
      if (isPineError(right)) return right;
      left = `__pine.ops.${op}(${left}, ${right})`;
    }
    return left;
  }

  private parseAdd(): string | PineError {
    let left = this.parseMul();
    if (isPineError(left)) return left;
    while (this.peek() === '+' || this.peek() === '-') {
      const op = this.consume() === '+' ? 'add' : 'sub';
      const right = this.parseMul();
      if (isPineError(right)) return right;
      left = `__pine.ops.${op}(${left}, ${right})`;
    }
    return left;
  }

  private parseMul(): string | PineError {
    let left = this.parseUnary();
    if (isPineError(left)) return left;
    while (['*', '/', '%'].includes(this.peek())) {
      const symbol = this.consume();
      const op = symbol === '*' ? 'mul' : symbol === '/' ? 'div' : 'mod';
      const right = this.parseUnary();
      if (isPineError(right)) return right;
      left = `__pine.ops.${op}(${left}, ${right})`;
    }
    return left;
  }

  private parseUnary(): string | PineError {
    const t = this.peek();
    if (t === '-' || t === '+' || t === 'not') {
      this.consume();
      const value = this.parseUnary();
      if (isPineError(value)) return value;
      return t === '-' ? `__pine.ops.neg(${value})` : t === '+' ? value : `__pine.ops.not(${value})`;
    }
    return this.parsePrimary();
  }

  private parseCallArgs(): string[] | PineError {
    if (this.consume() !== '(') return fail('Expected \'(\'', this.line, 'syntax');
    const raw: string[] = [];
    let depth = 0;
    const parts: string[] = [];
    while (this.p < this.tokens.length) {
      const t = this.peek();
      if ((t === '(' || t === '[') && depth >= 0) depth++;
      if (t === ')' && depth === 0) {
        this.consume();
        const joined = parts.join(' ').trim();
        if (joined.length > 0) raw.push(joined);
        return raw;
      }
      if (t === ']' && depth === 0) return fail('Unexpected \']\'', this.line, 'syntax');
      if (t === ')' || t === ']') depth--;
      if (t === ',' && depth === 0) {
        const item = parts.join(' ').trim();
        if (item.length === 0) return fail('Empty argument', this.line, 'syntax');
        raw.push(item);
        parts.length = 0;
        this.consume();
        continue;
      }
      parts.push(this.consume());
    }
    return fail('Unclosed function call', this.line, 'syntax');
  }

  private parsePrimary(): string | PineError {
    const t = this.peek();
    if (t === '(') {
      this.consume();
      const inner = this.parseTernary();
      if (isPineError(inner)) return inner;
      if (this.peek() !== ')') return fail('Expected \')\'', this.line, 'syntax');
      this.consume();
      return `(${inner})`;
    }
    if (/^[0-9]/.test(t)) {
      this.consume();
      const num = Number(t);
      return Number.isFinite(num) ? String(num) : fail(`Invalid number '${t}'`, this.line, 'syntax');
    }
    if (t.startsWith("'") || t.startsWith('"')) {
      this.consume();
      const value = stringLiteral(t);
      return value !== undefined ? jsString(value) : fail('Invalid string literal', this.line, 'syntax');
    }
    if (t === 'true' || t === 'false' || t === 'na') {
      this.consume();
      return t === 'na' ? 'null' : t;
    }
    if (!/^[A-Za-z_][A-Za-z0-9_.]*$/.test(t)) {
      return fail(`Unexpected token '${t}'`, this.line, 'syntax');
    }
    this.consume();

    if (t.startsWith('ta.')) {
      const fn = t.slice(3);
      if (!(fn in TA_FUNCS)) return fail(`Unsupported function '${t}'`, this.line, t);
      const args = this.parseCallArgs();
      if (isPineError(args)) return args;
      const hoisted = hoistTa(fn, args, this.ctx, this.line);
      if (isPineError(hoisted)) return hoisted;
      const index = this.peek() === '[' ? this.parseTupleIndex(2) : undefined;
      if (index && isPineError(index)) return index;
      const ref = typeof index === 'number' ? `${hoisted}[${index}]` : hoisted;
      return `__pine.at(${ref}, __i)`;
    }
    if (t.startsWith('input.')) {
      const kind = t.slice(6);
      if (!INPUT_FUNCS.has(kind)) return fail(`Unsupported function '${t}'`, this.line, t);
      const args = this.parseCallArgs();
      if (isPineError(args)) return args;
      return inlineInput(kind, args, this.ctx, this.line);
    }
    if (t.startsWith('math.')) {
      const fn = t.slice(5);
      if (!MATH_FUNCS.has(fn)) return fail(`Unsupported function '${t}'`, this.line, t);
      const args = this.parseCallArgs();
      if (isPineError(args)) return args;
      const compiled: string[] = [];
      for (const arg of args) {
        const tokens = tokenizeExpr(arg, this.line);
        if (isPineError(tokens)) return tokens;
        const sub = new ExprParser(tokens, this.ctx, this.line).parse();
        if (isPineError(sub)) return sub;
        compiled.push(sub);
      }
      return `__pine.math.${fn}(${compiled.join(', ')})`;
    }
    if (t.startsWith('color.')) return colorExpr(t, this.ctx, this.line);
    if (t.includes('.')) return fail(`Unsupported identifier '${t}'`, this.line, `identifier:${t}`);

    if (t === 'bar_index') return '__i';
    const offset = this.peek() === '[' ? this.parseTupleIndex() : undefined;
    if (offset && isPineError(offset)) return offset;
    if (BUILTIN_SERIES.has(t)) {
      const ref = `__pine.p.${t}`;
      return typeof offset === 'number' ? `__pine.prev(${ref}, __i, ${offset})` : `__pine.at(${ref}, __i)`;
    }
    if (this.ctx.scalarVars.has(t)) {
      if (offset !== undefined) return fail(`Scalar '${t}' cannot be indexed`, this.line, 'syntax');
      return t;
    }
    if (this.ctx.seriesVars.has(t)) {
      const ref = `__v_${t}`;
      return typeof offset === 'number' ? `__pine.prev(${ref}, __i, ${offset})` : `__pine.at(${ref}, __i)`;
    }
    return fail(`Unsupported identifier '${t}'`, this.line, `identifier:${t}`);
  }

  private parseTupleIndex(maxIndex = 10_000): number | PineError {
    this.consume(); // [
    const index = numericLiteral(this.consume(), this.line);
    if (isPineError(index)) return index;
    if (!Number.isInteger(index) || index < 0 || index > maxIndex) {
      return fail(`Only non-negative indices 0..${maxIndex} are supported`, this.line, 'index');
    }
    if (this.peek() !== ']') return fail('Expected \']\'', this.line, 'syntax');
    this.consume();
    return index;
  }
}

function compileScalarExpr(text: string, ctx: Context, line: number): string | PineError {
  const tokens = tokenizeExpr(text, line);
  if (isPineError(tokens)) return tokens;
  const balanced = validateBalanced(tokens, line);
  if (balanced) return balanced;
  return new ExprParser(tokens, ctx, line).parse();
}

function declareInput(name: string, text: string, ctx: Context, line: number): PineError | undefined {
  if (!/^input\.[A-Za-z]+\s*\(/.test(text)) return undefined;
  const call = callNameAndArgs(text, line);
  if (isPineError(call)) return call;
  const prefix = 'input.';
  if (!call.name.startsWith(prefix)) return undefined;
  const kind = call.name.slice(prefix.length);
  if (!INPUT_FUNCS.has(kind)) return fail(`Unsupported function '${call.name}'`, line, call.name);
  const parsed = namedArgs(call.args, ['defval', 'title', 'minval', 'maxval', 'options'], line, call.name);
  if (isPineError(parsed)) return parsed;
  const title = stringLiteral(parsed['title']) ?? name;
  const defval = parsed['defval'] ?? '';

  if (kind === 'source') {
    const source = stringLiteral(defval) ?? defval.trim();
    if (!BUILTIN_SERIES.has(source)) return fail(`input.source default must be a built-in series, got '${defval}'`, line, 'input.source');
    ctx.inputs.push({ key: name, label: title, type: 'string', default: source });
    ctx.preDecls.push(`let __v_${name} = __pine.p[${jsString(source)}] || __pine.p.close;`);
    ctx.seriesVars.add(name);
    return undefined;
  }

  let type: IndicatorInputDef['type'];
  let def: number | boolean | string;
  if (kind === 'int' || kind === 'float') {
    type = kind === 'int' ? 'integer' : 'number';
    const num = numericLiteral(defval, line);
    if (isPineError(num)) return num;
    def = num;
  } else if (kind === 'bool') {
    type = 'boolean';
    const bool = boolLiteral(defval, line);
    if (isPineError(bool)) return bool;
    def = bool;
  } else if (kind === 'string') {
    type = 'string';
    const str = stringLiteral(defval);
    if (str === undefined) return fail('input.string requires a string default', line, 'input.string');
    def = str;
  } else {
    type = 'color';
    const color = colorExpr(defval, ctx, line);
    if (isPineError(color)) return color;
    def = (typeof color === 'string' ? staticColorDefault(color) : undefined) ?? '#4f9cff';
  }

  const min = parsed['minval'] === undefined ? undefined : numericLiteral(parsed['minval'], line);
  if (min && isPineError(min)) return min;
  const max = parsed['maxval'] === undefined ? undefined : numericLiteral(parsed['maxval'], line);
  if (max && isPineError(max)) return max;
  const input: IndicatorInputDef = {
    key: name,
    label: title,
    type,
    default: def,
    ...(typeof min === 'number' ? { min } : {}),
    ...(typeof max === 'number' ? { max } : {}),
  };
  ctx.inputs.push(input);
  ctx.hoisted.push(`const ${name} = inputs[${jsString(name)}];`);
  ctx.scalarVars.add(name);
  return undefined;
}

function emitPlotCall(text: string, ctx: Context, line: number): PineError | undefined {
  const call = callNameAndArgs(text, line);
  if (isPineError(call)) return call;
  const fn = call.name;
  if (fn === 'plot') {
    const parsed = namedArgs(call.args, ['series', 'title', 'color', 'linewidth', 'style'], line, 'plot');
    if (isPineError(parsed)) return parsed;
    if (parsed['style'] !== undefined) return fail('plot style argument is not supported; use plotshape', line, 'plot.style');
    const title = stringLiteral(parsed['title']) ?? `Plot ${ctx.plotCount + 1}`;
    const color = parsed['color'] === undefined ? "'#4f9cff'" : colorExpr(parsed['color'], ctx, line);
    if (isPineError(color)) return color;
    const width = parsed['linewidth'] === undefined ? 2 : numericLiteral(parsed['linewidth'], line);
    if (isPineError(width)) return width;
    const expr = compileScalarExpr(parsed['series'] ?? '', ctx, line);
    if (isPineError(expr)) return expr;
    const id = `p${ctx.plotCount++}`;
    registerPineStyle(ctx, id, title, color);
    ctx.preStatements.push(`__plots.define(${jsString(id)}, ${jsString(title)}, 'line', ${styledColor(id, color)}, ${width});`);
    ctx.body.push(`__plots.push(${jsString(id)}, __i, ${expr});`);
    return undefined;
  }
  if (fn === 'plotshape') {
    const parsed = namedArgs(call.args, ['series', 'title', 'color', 'style', 'location'], line, 'plotshape');
    if (isPineError(parsed)) return parsed;
    const style = stringLiteral(parsed['style'] ?? 'circle') ?? 'circle';
    if (!SHAPE_STYLES.has(style)) return fail(`Unsupported plotshape style '${style}'`, line, `plotshape.style.${style}`);
    const location = stringLiteral(parsed['location'] ?? 'abovebar') ?? 'abovebar';
    if (!SHAPE_LOCATIONS.has(location)) return fail(`Unsupported plotshape location '${location}'`, line, `plotshape.location.${location}`);
    const title = stringLiteral(parsed['title']) ?? `Shape ${ctx.plotCount + 1}`;
    const color = parsed['color'] === undefined ? "'#f0b90b'" : colorExpr(parsed['color'], ctx, line);
    if (isPineError(color)) return color;
    const expr = compileScalarExpr(parsed['series'] ?? '', ctx, line);
    if (isPineError(expr)) return expr;
    const marker = location === 'abovebar' ? '__pine.at(__pine.p.high, __i)' : location === 'belowbar' ? '__pine.at(__pine.p.low, __i)' : '__pine.at(__pine.p.close, __i)';
    const id = `p${ctx.plotCount++}`;
    registerPineStyle(ctx, id, title, color);
    ctx.preStatements.push(`__plots.define(${jsString(id)}, ${jsString(title)}, 'dots', ${styledColor(id, color)}, 2);`);
    ctx.body.push(`__plots.push(${jsString(id)}, __i, __pine.ops.truthy(${expr}) ? ${marker} : null);`);
    return undefined;
  }
  if (fn === 'hline') {
    const parsed = namedArgs(call.args, ['price', 'title', 'color'], line, 'hline');
    if (isPineError(parsed)) return parsed;
    const price = parsed['price'] ?? '';
    const priceTokens = tokenizeExpr(price, line);
    if (isPineError(priceTokens)) return priceTokens;
    let priceJs: string;
    if (priceTokens.length === 1 && /^[0-9]/.test(priceTokens[0]?.text ?? '')) {
      const num = numericLiteral(price, line);
      if (isPineError(num)) return num;
      priceJs = String(num);
    } else if (priceTokens.length === 1 && ctx.scalarVars.has(price.trim())) {
      priceJs = price.trim();
    } else {
      return fail('hline price must be a numeric literal or scalar input', line, 'hline');
    }
    const title = stringLiteral(parsed['title']) ?? `Level ${ctx.plotCount + 1}`;
    const color = parsed['color'] === undefined ? "'#9e9e9e'" : colorExpr(parsed['color'], ctx, line);
    if (isPineError(color)) return color;
    const id = `p${ctx.plotCount++}`;
    registerPineStyle(ctx, id, title, color);
    ctx.preStatements.push(`__plots.define(${jsString(id)}, ${jsString(title)}, 'line', ${styledColor(id, color)}, 1);`);
    ctx.preStatements.push(`__plots.fill(${jsString(id)}, ${priceJs});`);
    return undefined;
  }
  if (fn === 'bgcolor') {
    const parsed = namedArgs(call.args, ['color', 'title'], line, 'bgcolor');
    if (isPineError(parsed)) return parsed;
    if (parsed['title'] !== undefined) return fail('bgcolor title argument is not supported', line, 'bgcolor.title');
    const expr = compileScalarExpr(parsed['color'] ?? '', ctx, line);
    if (isPineError(expr)) return expr;
    if (!ctx.background) {
      ctx.preStatements.push('__plots.defineBg();');
      ctx.background = true;
    }
    ctx.body.push(`__plots.pushBg(__i, __pine.ops.truthy(${expr}));`);
    return undefined;
  }
  return fail(`Unsupported statement function '${fn}'`, line, fn);
}

function parseStatements(lines: readonly string[]): Statement[] {
  const statements: Statement[] = [];
  lines.forEach((raw, index) => {
    const expanded = raw.replace(/\t/g, '    ');
    const trimmed = expanded.trim();
    if (trimmed.length === 0 || trimmed.startsWith('//')) return;
    const indent = expanded.length - expanded.trimStart().length;
    statements.push({ line: index + 1, indent, text: trimmed });
  });
  return statements;
}

function parseBlock(statements: readonly Statement[], start: number, indent: number, ctx: Context, out: string[]): { next: number; error?: PineError } {
  let i = start;
  while (i < statements.length && statements[i]?.indent === indent) {
    const stmt = statements[i] as Statement;
    const text = stmt.text;
    const line = stmt.line;
    i++;

    if (/^else\b/.test(text)) return { next: i, error: fail('\'else\' without a matching \'if\'', line, 'syntax') };

    if (/^if\s+/.test(text)) {
      const cond = compileScalarExpr(text.slice(3), ctx, line);
      if (isPineError(cond)) return { next: i, error: cond };
      const thenBody: string[] = [];
      const nested = parseBlock(statements, i, statements[i]?.indent ?? indent + 1, ctx, thenBody);
      if (nested.error) return nested;
      i = nested.next;
      let elseBranch = '';
      if (statements[i]?.indent === indent && /^else\b/.test(statements[i]?.text ?? '')) {
        const elseStmt = statements[i] as Statement;
        const rest = elseStmt.text.slice(4).trim();
        i++;
        const elseBody: string[] = [];
        if (rest.startsWith('if ')) {
          const elseIfCond = compileScalarExpr(rest.slice(3), ctx, elseStmt.line);
          if (isPineError(elseIfCond)) return { next: i, error: elseIfCond };
          const inner = parseBlock(statements, i, statements[i]?.indent ?? indent + 1, ctx, elseBody);
          if (inner.error) return inner;
          i = inner.next;
          elseBranch = ` else if (__pine.ops.truthy(${elseIfCond})) {\n${elseBody.join('\n')}\n}`;
        } else if (rest.length === 0) {
          const inner = parseBlock(statements, i, statements[i]?.indent ?? indent + 1, ctx, elseBody);
          if (inner.error) return inner;
          i = inner.next;
          elseBranch = ` else {\n${elseBody.join('\n')}\n}`;
        } else {
          return { next: i, error: fail('Unsupported else clause', elseStmt.line, 'syntax') };
        }
      }
      out.push(`if (__pine.ops.truthy(${cond})) {\n${thenBody.join('\n')}\n}${elseBranch}`);
      continue;
    }

    const forMatch = /^for\s+([A-Za-z_][A-Za-z0-9_]*)\s*=\s*(.+?)\s+to\s+(.+?)(?:\s+by\s+(.+))?$/.exec(text);
    if (forMatch) {
      const [, varName, startExpr, endExpr, stepExpr] = forMatch;
      if (!varName || !startExpr || !endExpr) return { next: i, error: fail('Invalid for loop', line, 'syntax') };
      const start = compileScalarExpr(startExpr, ctx, line);
      if (isPineError(start)) return { next: i, error: start };
      const end = compileScalarExpr(endExpr, ctx, line);
      if (isPineError(end)) return { next: i, error: end };
      let step = '1';
      if (stepExpr !== undefined) {
        const compiledStep = compileScalarExpr(stepExpr, ctx, line);
        if (isPineError(compiledStep)) return { next: i, error: compiledStep };
        step = compiledStep;
      }
      const shadowed = ctx.scalarVars.has(varName);
      ctx.scalarVars.add(varName);
      const loopBody: string[] = [];
      const nested = parseBlock(statements, i, statements[i]?.indent ?? indent + 1, ctx, loopBody);
      if (!shadowed) ctx.scalarVars.delete(varName);
      if (nested.error) return nested;
      i = nested.next;
      out.push(`for (let ${varName} = ${start}; ${varName} <= ${end}; ${varName} += (${step})) {\n${loopBody.join('\n')}\n}`);
      continue;
    }

    if (/^(?:plot|plotshape|hline|bgcolor)\s*\(/.test(text)) {
      const error = emitPlotCall(text, ctx, line);
      if (error) return { next: i, error };
      continue;
    }

    const tupleMatch = /^\[\s*([A-Za-z_][A-Za-z0-9_]*(?:\s*,\s*[A-Za-z_][A-Za-z0-9_]*)*)\s*\]\s*:?=\s*(.+)$/.exec(text);
    if (tupleMatch) {
      const [, namesRaw, rhs] = tupleMatch;
      if (!namesRaw || !rhs) return { next: i, error: fail('Invalid tuple assignment', line, 'syntax') };
      const names = namesRaw.split(',').map((n) => n.trim());
      const call = callNameAndArgs(rhs, line);
      if (isPineError(call)) return { next: i, error: call };
      if (call.name !== 'ta.macd' || names.length !== 3) {
        return { next: i, error: fail('Tuple assignment is supported only for [macd, signal, histogram] = ta.macd(...)', line, 'tuple-assignment') };
      }
      const hoisted = hoistTa('macd', call.args, ctx, line);
      if (isPineError(hoisted)) return { next: i, error: hoisted };
      for (let j = 0; j < names.length; j++) {
        const name = names[j] as string;
        if (ctx.seriesVars.has(name) || ctx.scalarVars.has(name)) {
          return { next: i, error: fail(`Variable '${name}' already declared`, line, 'redeclaration') };
        }
        ctx.preDecls.push(`let __v_${name} = new Array(__pine.len).fill(null);`);
        ctx.seriesVars.add(name);
        out.push(`__v_${name}[__i] = __pine.at(${hoisted}[${j}], __i);`);
      }
      continue;
    }

    const assignMatch = /^([A-Za-z_][A-Za-z0-9_]*)\s*(:=|=)\s*(.+)$/.exec(text);
    if (assignMatch) {
      const [, name, operator, rhs] = assignMatch;
      if (!name || !operator || !rhs) return { next: i, error: fail('Invalid assignment', line, 'syntax') };
      if (/^indicator\s*\(/.test(text)) return { next: i, error: fail('indicator() must be a standalone declaration', line, 'indicator') };
      if (operator === '=') {
        if (ctx.seriesVars.has(name) || ctx.scalarVars.has(name)) {
          return { next: i, error: fail(`Variable '${name}' already declared; use ':=' to reassign`, line, 'redeclaration') };
        }
        const inputError = declareInput(name, rhs, ctx, line);
        if (inputError) return { next: i, error: inputError };
        if (ctx.scalarVars.has(name)) continue; // scalar input hoisted
        if (ctx.seriesVars.has(name)) continue; // input.source hoisted as series
        const expr = compileScalarExpr(rhs, ctx, line);
        if (isPineError(expr)) return { next: i, error: expr };
        ctx.preDecls.push(`let __v_${name} = new Array(__pine.len).fill(null);`);
        ctx.seriesVars.add(name);
        out.push(`__v_${name}[__i] = ${expr};`);
      } else {
        if (!ctx.seriesVars.has(name)) {
          return { next: i, error: fail(`Cannot reassign undeclared series '${name}'`, line, 'assignment') };
        }
        const expr = compileScalarExpr(rhs, ctx, line);
        if (isPineError(expr)) return { next: i, error: expr };
        out.push(`__v_${name}[__i] = ${expr};`);
      }
      continue;
    }

    return { next: i, error: fail(`Unsupported Pine statement '${text}'`, line, 'statement') };
  }
  if (i < statements.length && (statements[i]?.indent ?? 0) > indent) {
    const stmt = statements[i] as Statement;
    return { next: i, error: fail('Unexpected indentation', stmt.line, 'syntax') };
  }
  return { next: i };
}

/** Transpile the documented Pine v5 subset into JavaScript for the QuickJS sandbox. */
export function transpilePine(source: string, name?: string): PineCompileResult {
  const lines = source.replace(/\r\n?/g, '\n').split('\n');
  const statements = parseStatements(lines);

  const firstNonEmpty = lines.findIndex((line) => line.trim().length > 0);
  const versionLine = lines[firstNonEmpty]?.trim() ?? '';
  const versionMatch = /^\/\/@version=(\S+)/.exec(versionLine);
  if (!versionMatch?.[1]) {
    return fail('Pine scripts must start with //@version=5', firstNonEmpty + 1, 'version-missing');
  }
  if (versionMatch[1] !== '5') {
    return fail(`Only Pine Script v5 is supported (found //@version=${versionMatch[1]})`, firstNonEmpty + 1, `version-${versionMatch[1]}`);
  }
  const first: Statement | undefined = statements[0];
  if (first === undefined) return fail('Empty Pine script; start with //@version=5', 1, 'version-missing');

  const ctx: Context = {
    statements,
    scalarVars: new Set(),
    seriesVars: new Set(),
    inputs: [],
    hoisted: [],
    preDecls: [],
    preStatements: [],
    body: [],
    name: name ?? 'Pine Script',
    pane: 'pane',
    styles: [],
    taCount: 0,
    inlineCount: 0,
    plotCount: 0,
    background: false,
  };

  let title: string | undefined;
  let shorttitle: string | undefined;
  let indicatorCount = 0;
  for (const stmt of statements) {
    if (/^(?:strategy|library|study)\s*\(/.test(stmt.text)) {
      return fail(`'${stmt.text.split('(')[0]?.trim()}' declarations are not supported`, stmt.line, stmt.text.split('(')[0]?.trim() ?? 'declaration');
    }
    if (/^indicator\s*\(/.test(stmt.text)) {
      indicatorCount++;
      if (indicatorCount > 1) return fail('Only one indicator() declaration is allowed', stmt.line, 'multiple-indicators');
      const parsed = callNameAndArgs(stmt.text, stmt.line);
      if (isPineError(parsed)) return parsed;
      const args = namedArgs(parsed.args, ['title', 'shorttitle', 'overlay', 'timeframe'], stmt.line, 'indicator');
      if (isPineError(args)) return args;
      if (args['timeframe'] !== undefined) return fail('indicator timeframe argument is not supported', stmt.line, 'indicator.timeframe');
      title = stringLiteral(args['title']);
      shorttitle = stringLiteral(args['shorttitle']);
      const overlayValue = args['overlay'] === undefined ? false : boolLiteral(args['overlay'], stmt.line);
      if (isPineError(overlayValue)) return overlayValue;
      ctx.pane = overlayValue ? 'overlay' : 'pane';
    }
  }
  if (indicatorCount === 0) return fail('Missing indicator() declaration', first.line, 'indicator-missing');

  const bodyStatements = statements.filter((stmt) => !/^indicator\s*\(/.test(stmt.text));
  const block = parseBlock(bodyStatements, 0, bodyStatements[0]?.indent ?? 0, ctx, ctx.body);
  if (block.error) return block.error;
  if (block.next < bodyStatements.length) {
    const leftover = bodyStatements[block.next] as Statement;
    return fail(`Unexpected indentation at line ${leftover.line}`, leftover.line, 'syntax');
  }
  if (ctx.plotCount === 0 && !ctx.background) {
    return fail('Script must emit at least one plot, hline, plotshape or bgcolor', first.line, 'no-plots');
  }

  const moduleName = shorttitle ?? title ?? name ?? 'Pine Script';
  const module: ScriptModule = {
    id: hashId(source),
    language: 'pine',
    name: moduleName,
    inputs: ctx.inputs,
    styles: ctx.styles,
    pane: ctx.pane,
  };

  const code = [
    '"use strict";',
    PINE_RUNTIME_SOURCE,
    ...ctx.preDecls,
    ...ctx.hoisted,
    ...ctx.preStatements,
    'for (let __i = 0; __i < __pine.len; __i++) {',
    ...ctx.body,
    '}',
    'const __finished = __plots.finish();',
    'for (let __k = 0; __k < __finished.length; __k++) {',
    '  const __p = __finished[__k];',
    '  plot(__p.name, __p.values, { color: __p.color, kind: __p.kind, lineWidth: __p.lineWidth });',
    '}',
  ].join('\n');

  return { ok: true, code, module };
}

/** ScriptRuntime adapter that executes transpiled Pine inside the same QuickJS WASM sandbox. */
export function createPineRuntime(): ScriptRuntime {
  const compiled = new Map<string, string>();
  return {
    language: 'pine' as ScriptLanguage,
    async compile(source, name) {
      const result = transpilePine(source, name);
      if (isPineError(result)) return { error: result.error };
      compiled.set(result.module.id, result.code);
      return { module: result.module };
    },
    async execute(module, bars: readonly Bar[], inputs: IndicatorInputs): Promise<IndicatorResult> {
      const code = compiled.get(module.id);
      if (!code) return { plots: [], error: { message: 'Pine script has not been compiled' } };
      const resolved = resolveIndicatorConfiguration(module, inputs);
      return executeScript({
        source: code, language: 'javascript', bars,
        inputs: resolved.inputs, styles: resolved.styles,
      });
    },
    dispose() {
      compiled.clear();
    },
  };
}

export { normalizeIndicatorStyles };
export type { IndicatorInputs, Plot };
