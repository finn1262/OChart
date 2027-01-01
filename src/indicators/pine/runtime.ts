/**
 * Pure JavaScript runtime injected into the QuickJS WASM sandbox for transpiled Pine v5 subset code.
 * This is an original implementation of a documented subset; it does not use TradingView code.
 */
export const PINE_RUNTIME_SOURCE = `
const __pine = (() => {
  const len = bars.length;
  const sma = (src, period) => {
    const p = Math.max(1, Math.floor(Number(period) || 1));
    const out = new Array(len).fill(null);
    let sum = 0, count = 0;
    for (let i = 0; i < len; i++) {
      const v = src[i];
      if (typeof v === 'number' && isFinite(v)) { sum += v; count++; }
      if (i >= p) {
        const old = src[i - p];
        if (typeof old === 'number' && isFinite(old)) { sum -= old; count--; }
      }
      if (count === p) out[i] = sum / p;
    }
    return out;
  };
  const ema = (src, period) => {
    const p = Math.max(1, Math.floor(Number(period) || 1));
    const alpha = 2 / (p + 1);
    const out = new Array(len).fill(null);
    let sum = 0, count = 0, prev = null;
    for (let i = 0; i < len; i++) {
      const v = src[i];
      if (typeof v !== 'number' || !isFinite(v)) continue;
      if (prev === null) {
        sum += v; count++;
        if (count === p) { prev = sum / p; out[i] = prev; }
      } else {
        prev = alpha * v + (1 - alpha) * prev;
        out[i] = prev;
      }
    }
    return out;
  };
  const wilder = (src, period) => {
    const p = Math.max(1, Math.floor(Number(period) || 1));
    const out = new Array(len).fill(null);
    let sum = 0, count = 0, prev = null;
    for (let i = 0; i < len; i++) {
      const v = src[i];
      if (typeof v !== 'number' || !isFinite(v)) continue;
      if (prev === null) {
        sum += v; count++;
        if (count === p) { prev = sum / p; out[i] = prev; }
      } else {
        prev = (prev * (p - 1) + v) / p;
        out[i] = prev;
      }
    }
    return out;
  };
  const rsi = (src, period) => {
    const p = Math.max(1, Math.floor(Number(period) || 1));
    const gains = new Array(len).fill(null);
    const losses = new Array(len).fill(null);
    for (let i = 1; i < len; i++) {
      const a = src[i - 1], b = src[i];
      if (typeof a === 'number' && typeof b === 'number' && isFinite(a) && isFinite(b)) {
        const d = b - a;
        gains[i] = Math.max(d, 0);
        losses[i] = Math.max(-d, 0);
      }
    }
    const ag = wilder(gains, p), al = wilder(losses, p);
    const out = new Array(len).fill(null);
    for (let i = 0; i < len; i++) {
      const g = ag[i], l = al[i];
      if (g === null || l === null) continue;
      out[i] = l === 0 ? (g === 0 ? 50 : 100) : 100 - 100 / (1 + g / l);
    }
    return out;
  };
  const macd = (src, fast, slow, signal) => {
    const line = [];
    const f = ema(src, fast), s = ema(src, slow);
    for (let i = 0; i < len; i++) {
      line.push(f[i] !== null && s[i] !== null ? f[i] - s[i] : null);
    }
    const sig = ema(line, signal);
    const hist = [];
    for (let i = 0; i < len; i++) {
      hist.push(line[i] !== null && sig[i] !== null ? line[i] - sig[i] : null);
    }
    return [line, sig, hist];
  };
  const extrema = (src, period, mode) => {
    const p = Math.max(1, Math.floor(Number(period) || 1));
    const out = new Array(len).fill(null);
    for (let i = p - 1; i < len; i++) {
      let value = null, valid = true;
      for (let j = i - p + 1; j <= i; j++) {
        const v = src[j];
        if (typeof v !== 'number' || !isFinite(v)) { valid = false; break; }
        value = value === null ? v : (mode === 'max' ? Math.max(value, v) : Math.min(value, v));
      }
      if (valid) out[i] = value;
    }
    return out;
  };
  const tr = () => {
    const out = new Array(len).fill(null);
    for (let i = 0; i < len; i++) {
      const b = bars[i];
      const prev = i > 0 ? bars[i - 1].close : b.close;
      out[i] = Math.max(b.high - b.low, Math.abs(b.high - prev), Math.abs(b.low - prev));
    }
    return out;
  };
  const crossover = (a, b) => {
    const out = new Array(len).fill(false);
    for (let i = 1; i < len; i++) {
      const pa = Array.isArray(a) ? a[i - 1] : a;
      const pb = Array.isArray(b) ? b[i - 1] : b;
      const ca = Array.isArray(a) ? a[i] : a;
      const cb = Array.isArray(b) ? b[i] : b;
      if ([pa, pb, ca, cb].every((v) => typeof v === 'number' && isFinite(v))) {
        out[i] = pa <= pb && ca > cb;
      }
    }
    return out;
  };
  const num = (v) => typeof v === 'number' && isFinite(v) ? v : null;
  const bin = (a, b, fn) => { const x = num(a), y = num(b); return x === null || y === null ? null : fn(x, y); };
  const ops = {
    add: (a, b) => bin(a, b, (x, y) => x + y),
    sub: (a, b) => bin(a, b, (x, y) => x - y),
    mul: (a, b) => bin(a, b, (x, y) => x * y),
    div: (a, b) => bin(a, b, (x, y) => y === 0 ? null : x / y),
    mod: (a, b) => bin(a, b, (x, y) => y === 0 ? null : x % y),
    gt: (a, b) => bin(a, b, (x, y) => x > y),
    ge: (a, b) => bin(a, b, (x, y) => x >= y),
    lt: (a, b) => bin(a, b, (x, y) => x < y),
    le: (a, b) => bin(a, b, (x, y) => x <= y),
    eq: (a, b) => (num(a) === null || num(b) === null) ? false : num(a) === num(b),
    neq: (a, b) => (num(a) === null || num(b) === null) ? false : num(a) !== num(b),
    and: (a, b) => Boolean(a) && Boolean(b),
    or: (a, b) => Boolean(a) || Boolean(b),
    not: (a) => !Boolean(a),
    neg: (a) => { const x = num(a); return x === null ? null : -x; },
    truthy: (a) => Boolean(num(a) !== null ? num(a) : a),
  };
  const series = (value) => Array.isArray(value) ? value : new Array(len).fill(value);
  const at = (value, i) => {
    if (Array.isArray(value)) {
      const v = value[i];
      return typeof v === 'number' && isFinite(v) ? v : (v === true || v === false ? v : null);
    }
    if (typeof value === 'string') return value;
    return typeof value === 'number' && isFinite(value) ? value : (value === true || value === false ? value : null);
  };
  const prev = (value, i, offset) => {
    if (!Array.isArray(value)) return offset === 0 ? at(value, i) : null;
    return at(value, i - offset);
  };
  const math = {
    max: (...args) => Math.max(...args),
    min: (...args) => Math.min(...args),
    abs: (v) => Math.abs(v),
    sqrt: (v) => Math.sqrt(v),
    pow: (a, b) => Math.pow(a, b),
    round: (v) => Math.round(v),
    floor: (v) => Math.floor(v),
    ceil: (v) => Math.ceil(v),
    log: (v) => Math.log(v),
    exp: (v) => Math.exp(v),
    sign: (v) => Math.sign(v),
    avg: (...args) => args.reduce((a, b) => a + b, 0) / (args.length || 1),
  };
  const colors = {
    red: '#ef5350', green: '#26a69a', blue: '#42a5f5', orange: '#ff9800',
    yellow: '#ffeb3b', purple: '#ab47bc', white: '#ffffff', gray: '#9e9e9e',
    aqua: '#00bcd4', teal: '#009688', lime: '#cddc39', navy: '#1e3a5f',
    maroon: '#8b0000', black: '#000000', silver: '#b0bec5',
  };
  return {
    len, bars, colors, math, ops, at, prev, series,
    ta: { sma, ema, rsi, macd, highest: (s, p) => extrema(s, p, 'max'), lowest: (s, p) => extrema(s, p, 'min'), tr, crossover },
    p: {
      open: bars.map((b) => b.open),
      high: bars.map((b) => b.high),
      low: bars.map((b) => b.low),
      close: bars.map((b) => b.close),
      volume: bars.map((b) => b.volume),
      hl2: bars.map((b) => (b.high + b.low) / 2),
      hlc3: bars.map((b) => (b.high + b.low + b.close) / 3),
      ohlc4: bars.map((b) => (b.open + b.high + b.low + b.close) / 4),
    },
  };
})();

const __plots = (() => {
  const defs = new Map();
  const values = new Map();
  let nextId = 0;
  const define = (id, name, kind, color, lineWidth) => {
    if (!defs.has(id)) {
      defs.set(id, { id, name, kind, color, lineWidth: lineWidth || 2, values: new Array(__pine.len).fill(null) });
      values.set(id, defs.get(id).values);
    }
  };
  return {
    define,
    fill(id, value) {
      const arr = values.get(id);
      if (arr) for (let i = 0; i < arr.length; i++) arr[i] = value;
    },
    push(id, i, value) {
      const arr = values.get(id);
      if (arr && i >= 0 && i < arr.length) arr[i] = typeof value === 'number' && isFinite(value) ? value : null;
    },
    pushBg(i, value) {
      const arr = values.get('__bg');
      if (arr && i >= 0 && i < arr.length) arr[i] = value ? 1 : null;
    },
    defineBg() { define('__bg', 'Background', 'line', '#4f9cff', 1); },
    hasBg() { return defs.has('__bg'); },
    finish() {
      const out = [];
      for (const plot of defs.values()) out.push(plot);
      return out;
    },
  };
})();
`;
