/** Minimal TypeScript type erasure for the documented O-Chart script subset. */

export interface StripResult {
  readonly code?: string;
  readonly error?: { readonly message: string; readonly line: number; readonly unsupported: string };
}

interface Token {
  readonly text: string;
  readonly start: number;
  readonly end: number;
  readonly line: number;
  readonly code: boolean; // false for comments and string/template literals
  readonly startOfLine: boolean;
}

const UNSUPPORTED = /^(?:enum|namespace|declare|abstract|class|import|export|@)\b|^\s*@/;

function tokenize(source: string): Token[] {
  const tokens: Token[] = [];
  let i = 0;
  let line = 1;
  let startOfLine = true;
  while (i < source.length) {
    const ch = source[i] as string;
    const start = i;
    const startLine = line;
    if (/\s/.test(ch)) {
      if (ch === '\r' || ch === '\n') {
        if (ch === '\r' && source[i + 1] === '\n') i++;
        line++;
        startOfLine = true;
      }
      i++;
      continue;
    }
    if (ch === '/' && source[i + 1] === '/') {
      while (i < source.length && source[i] !== '\n' && source[i] !== '\r') i++;
      tokens.push({ text: source.slice(start, i), start, end: i, line: startLine, code: false, startOfLine });
      startOfLine = false;
      continue;
    }
    if (ch === '/' && source[i + 1] === '*') {
      i += 2;
      while (i < source.length && !(source[i] === '*' && source[i + 1] === '/')) {
        if (source[i] === '\n') line++;
        i++;
      }
      i = Math.min(source.length, i + 2);
      tokens.push({ text: source.slice(start, i), start, end: i, line: startLine, code: false, startOfLine });
      startOfLine = false;
      continue;
    }
    if (ch === '"' || ch === "'" || ch === '`') {
      i++;
      while (i < source.length) {
        const c = source[i] as string;
        if (c === '\\') {
          i += 2;
          continue;
        }
        if (c === ch) {
          i++;
          break;
        }
        if (c === '\n') line++;
        i++;
      }
      tokens.push({ text: source.slice(start, i), start, end: i, line: startLine, code: false, startOfLine });
      startOfLine = false;
      continue;
    }
    if (/[A-Za-z_$]/.test(ch)) {
      i++;
      while (i < source.length && /[A-Za-z0-9_$]/.test(source[i] as string)) i++;
      tokens.push({ text: source.slice(start, i), start, end: i, line: startLine, code: true, startOfLine });
    startOfLine = false;
      continue;
    }
    if (/[0-9]/.test(ch)) {
      i++;
      while (i < source.length && /[0-9._a-fA-FxX]/.test(source[i] as string)) i++;
      tokens.push({ text: source.slice(start, i), start, end: i, line: startLine, code: true, startOfLine });
    startOfLine = false;
      continue;
    }
    i++;
    tokens.push({ text: ch, start, end: i, line: startLine, code: true, startOfLine });
    startOfLine = false;
  }
  return tokens;
}

function lineOf(source: string, index: number): number {
  let line = 1;
  for (let i = 0; i < Math.min(index, source.length); i++) {
    if (source[i] === '\n') line++;
  }
  return line;
}

function isIdent(token: Token | undefined): boolean {
  return token !== undefined && token.code && /^[A-Za-z_$][A-Za-z0-9_$]*$/.test(token.text);
}

/**
 * Erases type annotations for:
 * - variable declarations (`let x: number = ...`)
 * - function declarations / arrow functions (parameters and return types)
 * - `as Type` casts and simple `<T>` generic parameter lists
 * - `interface` and `type` alias declarations
 * Line breaks are preserved so reported error line numbers match the source.
 */
export function stripTypeScript(source: string): StripResult {
  const tokens = tokenize(source);
  const codeTokens = tokens.filter((token) => token.code);
  for (const token of codeTokens) {
    if (/^[A-Za-z_$]/.test(token.text) && UNSUPPORTED.test(token.text) && (token.startOfLine || isStatementStart(codeTokens.indexOf(token), codeTokens))) {
      const unsupported = token.text.startsWith('@') ? 'decorators' : token.text;
      return {
        error: { message: `TypeScript construct '${unsupported}' is not supported in O-Chart scripts`, line: token.line, unsupported },
      };
    }
  }

  const erased = new Array<boolean>(source.length).fill(false);
  const eraseToken = (token: Token | undefined): void => {
    if (!token) return;
    for (let i = token.start; i < token.end; i++) erased[i] = true;
  };
  const eraseSpan = (start: number, end: number): void => {
    for (let i = start; i < Math.min(end, source.length); i++) erased[i] = true;
  };

  const findMatching = (open: string, close: string, from: number): number => {
    let depth = 0;
    for (let i = from; i < codeTokens.length; i++) {
      const t = codeTokens[i];
      if (!t) continue;
      if (t.text === open) depth++;
      else if (t.text === close) {
        depth--;
        if (depth === 0) return i;
      }
    }
    return -1;
  };

  // Remove interface / type alias declarations first.
  for (let i = 0; i < codeTokens.length; i++) {
    const t = codeTokens[i];
    if (!t || !(t.startOfLine || isStatementStart(codeTokens.indexOf(t), codeTokens))) continue;
    if (t.text !== 'interface' && t.text !== 'type') continue;
    const name = codeTokens[i + 1];
    if (!isIdent(name)) continue;
    if (t.text === 'interface') {
      const brace = codeTokens.findIndex((candidate, idx) => idx > i && candidate.text === '{');
      if (brace < 0) continue;
      const close = findMatching('{', '}', brace);
      if (close < 0) continue;
      eraseSpan(t.start, (codeTokens[close] as Token).end);
      const semi = codeTokens[close + 1];
      if (semi?.text === ';') eraseToken(semi);
    } else {
      const eq = codeTokens.findIndex((candidate, idx) => idx > i && candidate.text === '=');
      if (eq < 0) continue;
      let end = eq + 1;
      let angle = 0;
      let paren = 0;
      let brace = 0;
      for (; end < codeTokens.length; end++) {
        const c = codeTokens[end];
        if (!c) break;
        if (c.text === '<') angle++;
        else if (c.text === '>') angle = Math.max(0, angle - 1);
        else if (c.text === '(') paren++;
        else if (c.text === ')') paren = Math.max(0, paren - 1);
        else if (c.text === '{') brace++;
        else if (c.text === '}') brace = Math.max(0, brace - 1);
        else if (angle === 0 && paren === 0 && brace === 0 && (c.text === ';' || c.text === '\n')) break;
      }
      eraseSpan(t.start, codeTokens[Math.min(end, codeTokens.length - 1)]?.end ?? source.length);
      const semi = codeTokens[end];
      if (semi?.text === ';') eraseToken(semi);
    }
  }

  const isErased = (index: number): boolean => {
    const token = codeTokens[index];
    return token === undefined || erased[token.start] === true;
  };

  // Erase `<T>` generic parameter lists after `function name` or arrow `<T>(`.
  for (let i = 0; i < codeTokens.length; i++) {
    if (codeTokens[i]?.text !== '<' || isErased(i)) continue;
    const prev = codeTokens[i - 1];
    const prev2 = codeTokens[i - 2];
    if (!((prev && isIdent(prev) && prev2?.text === 'function') || prev?.text === '=')) continue;
    const close = findMatching('<', '>', i);
    if (close < 0) continue;
    eraseSpan((codeTokens[i] as Token).start, (codeTokens[close] as Token).end);
  }

  // Erase type annotations anchored on declarations, and `as Type` casts.
  let braceDepth = 0;
  for (let i = 0; i < codeTokens.length; i++) {
    const t = codeTokens[i];
    if (!t) continue;
    if (isErased(i)) {
      if (t.text === '{') braceDepth++;
      else if (t.text === '}') braceDepth = Math.max(0, braceDepth - 1);
      continue;
    }

    if (t.text === ':' && !isErased(i - 1)) {
      const prev = codeTokens[i - 1];
      const prev2 = codeTokens[i - 2];
      const next = codeTokens[i + 1];
      if (!next || !isIdent(prev)) continue;

      let terminators: readonly string[];
      if (prev2 && ['const', 'let', 'var'].includes(prev2.text)) {
        terminators = ['=', ';', ','];
      } else if (next.text === '=>' || prev?.text === ')') {
        if (braceDepth > 0) continue;
        terminators = ['{', '=>', ';'];
      } else {
        // Parameter annotation: `name: Type` or `name?: Type`.
        const paramStart = prev2?.text === '?' ? i - 2 : i - 1;
        const before = codeTokens[paramStart - 1];
        if (braceDepth > 0 || (before?.text !== '(' && before?.text !== ',')) continue;
        if (prev2?.text === '?') eraseToken(prev2);
        terminators = [',', ')', '='];
      }

      let j = i + 1;
      let angle = 0;
      let paren = 0;
      let bracket = 0;
      let brace = 0;
      let sawType = false;
      while (j < codeTokens.length) {
        const c = codeTokens[j] as Token;
        if (angle === 0 && paren === 0 && bracket === 0 && brace === 0 && terminators.includes(c.text)) break;
        if (c.text === '\n' && angle === 0 && paren === 0 && bracket === 0 && brace === 0) break;
        if (c.text === '<') angle++;
        else if (c.text === '>') angle = Math.max(0, angle - 1);
        else if (c.text === '(') paren++;
        else if (c.text === ')') paren = Math.max(0, paren - 1);
        else if (c.text === '[') bracket++;
        else if (c.text === ']') bracket = Math.max(0, bracket - 1);
        else if (c.text === '{') brace++;
        else if (c.text === '}') brace = Math.max(0, brace - 1);
        sawType = true;
        j++;
      }
      if (sawType) eraseSpan(t.start, (codeTokens[Math.min(j, codeTokens.length - 1)] as Token).start);
    } else if (t.text === 'as' && isIdent(codeTokens[i + 1]) && (isIdent(codeTokens[i - 1]) || codeTokens[i - 1]?.text === ')' || codeTokens[i - 1]?.text === ']')) {
      let j = i + 1;
      let angle = 0;
      let bracket = 0;
      while (j < codeTokens.length) {
        const c = codeTokens[j] as Token;
        if (angle === 0 && bracket === 0 && [';', ',', ')', ']', '}', '\n', '+', '-', '*', '/', '=', '<', '>', '==', '===', '&&', '||'].includes(c.text)) break;
        if (c.text === '<') angle++;
        else if (c.text === '>') angle = Math.max(0, angle - 1);
        else if (c.text === '[') bracket++;
        else if (c.text === ']') bracket = Math.max(0, bracket - 1);
        j++;
      }
      eraseSpan(t.start, (codeTokens[Math.min(j, codeTokens.length - 1)] as Token).start);
    }
    if (t.text === '{') braceDepth++;
    else if (t.text === '}') braceDepth = Math.max(0, braceDepth - 1);
  }

  // Non-null assertion `value!` (not `!=` / `!==`).
  for (let i = 0; i < codeTokens.length; i++) {
    const t = codeTokens[i];
    if (t?.text !== '!' || isErased(i)) continue;
    if (isIdent(codeTokens[i - 1]) && codeTokens[i + 1]?.text !== '=' && codeTokens[i + 1]?.text !== '==') {
      eraseToken(t);
    }
  }

  let output = '';
  let last = 0;
  for (let i = 0; i < source.length; i++) {
    if (!erased[i]) continue;
    if (i > last) output += source.slice(last, i);
    output += source[i] === '\r' || source[i] === '\n' ? source[i] : ' ';
    last = i + 1;
  }
  output += source.slice(last);

  // Validate no TypeScript-only punctuation survived in code positions.
  const remaining = tokenize(output).filter((token) => token.code);
  for (const token of remaining) {
    if (token.text === ':' && output.slice(token.start, token.end) === ':') {
      // Ternary, object literal or label colons are allowed; detect declaration leftovers.
      const prev = remaining[remaining.indexOf(token) - 1];
      if (prev !== undefined && isIdent(prev) && ['const', 'let', 'var'].includes(remaining[remaining.indexOf(token) - 2]?.text ?? '')) {
        return {
          error: {
            message: 'Unsupported TypeScript type annotation',
            line: lineOf(source, token.start),
            unsupported: 'complex-type-annotation',
          },
        };
      }
    }
  }

  return { code: output };
}

function isStatementStart(index: number, tokens: readonly Token[]): boolean {
  if (index <= 0) return true;
  const prev = tokens[index - 1];
  return prev !== undefined && [';', '{', '}'].includes(prev.text);
}
