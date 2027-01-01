import { fileURLToPath } from 'node:url';
import { Worker } from 'node:worker_threads';
import { describe, expect, it } from 'vitest';
import type { Bar } from '../../src/shared/types.js';
import { BLOCKED_PYTHON_MODULES, PYTHON_SANDBOX_BOOTSTRAP, validatePythonSource } from '../../src/indicators/python-guard.js';
import { compilePythonScript, createPythonRuntime, enforceMemFsOnly, executePythonScript, loadSandboxPyodide } from '../../src/indicators/python-worker.js';

const pyodideIndexURL = fileURLToPath(new URL('../../node_modules/pyodide/', import.meta.url));
const bars: Bar[] = [1, 2, 3, 4, 5, 6].map((close, i) => ({
  time: 1_700_000_000_000 + i * 60_000,
  open: close - 0.5,
  high: close + 1,
  low: close - 1,
  close,
  volume: 10,
}));

const emaScript = `
STUDY = {
    'name': 'Python EMA',
    'pane': 'overlay',
    'inputs': [{'key': 'period', 'label': 'Length', 'type': 'integer', 'default': 3, 'min': 1, 'max': 100}],
    'styles': [{'key': 'line', 'label': 'Line color', 'default': '#26a69a'}],
}

def compute(bars, inputs):
    period = int(inputs['period'])
    alpha = 2.0 / (period + 1)
    prev = None
    values = []
    for bar in bars:
        close = bar['close']
        prev = close if prev is None else alpha * close + (1 - alpha) * prev
        values.append(prev)
    ochart_plot('Python EMA', values, {'color': styles['line'], 'kind': 'line', 'lineWidth': 2})
`;

describe('Python static guard', () => {
  it('blocks every forbidden module import with line and unsupported fields', () => {
    expect(BLOCKED_PYTHON_MODULES).toEqual(expect.arrayContaining([
      'js', 'pyodide', 'os', 'subprocess', 'socket', 'urllib', 'http',
    ]));
    for (const mod of BLOCKED_PYTHON_MODULES) {
      const result = validatePythonSource(`# comment\nimport ${mod}\n`);
      expect(result.ok, mod).toBe(false);
      expect(result.error?.line, mod).toBe(2);
      expect(result.error?.unsupported, mod).toBe(`import:${mod}`);
    }
  });

  it('blocks from-import variants, open and dynamic execution builtins', () => {
    const cases: readonly [string, string, number][] = [
      ["from urllib.request import urlopen", 'import:urllib', 1],
      ["from os.path import join", 'import:os', 1],
      ["open('/etc/passwd')", 'builtin:open', 1],
      ["builtins.open('x')", 'builtin:open', 1],
      ["__import__('os')", 'builtin:__import__', 1],
      ["exec('x=1')", 'builtin:exec', 1],
      ["eval('2+2')", 'builtin:eval', 1],
      ["js.eval('1+1')", 'bridge:js', 1],
      ["pyodide.globals", 'bridge:pyodide', 1],
    ];
    for (const [code, unsupported, line] of cases) {
      const result = validatePythonSource(code);
      expect(result.ok, code).toBe(false);
      expect(result.error?.unsupported, code).toBe(unsupported);
      expect(result.error?.line, code).toBe(line);
    }
  });

  it('ignores forbidden names in comments and string literals', () => {
    expect(validatePythonSource("# import os\ntext = 'open()'\nresult = 1 + 2\n").ok).toBe(true);
    expect(validatePythonSource(emaScript).ok).toBe(true);
  });

  it('extracts STUDY metadata without executing Python', async () => {
    const compiled = await compilePythonScript(emaScript, undefined, pyodideIndexURL);
    expect(compiled.error).toBeUndefined();
    expect(compiled.module?.name).toBe('Python EMA');
    expect(compiled.module?.pane).toBe('overlay');
    expect(compiled.module?.inputs[0]?.default).toBe(3);
    expect(compiled.module?.styles[0]?.default).toBe('#26a69a');
    expect(PYTHON_SANDBOX_BOOTSTRAP).toContain('_OCHART_BLOCKED');
  });
});

describe('Pyodide WASM sandbox runtime', () => {
  it('computes an EMA-style Python indicator and plots expected values', async () => {
    const result = await executePythonScript({
      source: emaScript,
      bars,
      inputs: { period: 3 },
      styles: { line: '#abcdef' },
      cpuTimeoutMs: 5_000,
      indexURL: pyodideIndexURL,
    });
    expect(result.error).toBeUndefined();
    expect(result.plots.length).toBe(1);
    expect(result.plots[0]?.name).toBe('Python EMA');
    expect(result.plots[0]?.color).toBe('#abcdef');
    expect(result.plots[0]?.values[0]).toBe(1);
    expect(result.plots[0]?.values[2]).toBeCloseTo(2.25, 9);
    expect(result.plots[0]?.values[5]).toBeCloseTo(5.03125, 9);
  }, 60_000);

  it('blocks os, js, pyodide and open at runtime, and has no host filesystem mounts', async () => {
    const pyodide = await loadSandboxPyodide(pyodideIndexURL);
    const fs = pyodide.FS as unknown as { readonly mounts: readonly { readonly type: string; readonly mountpoint: string }[] };
    expect(fs.mounts.every((mount) => mount.type === 'MEMFS')).toBe(true);
    for (const code of ['import os', 'import js', 'import pyodide', 'import socket', 'open("x")']) {
      const result = await executePythonScript({ source: code, bars, indexURL: pyodideIndexURL, cpuTimeoutMs: 5_000 });
      expect(result.plots, code).toEqual([]);
      expect(result.error?.message, code).toMatch(/Error|blocked|not permitted|No module/i);
    }
  }, 60_000);

  it('interrupts Python infinite loops via the SIGINT interrupt buffer', async () => {
    await loadSandboxPyodide(pyodideIndexURL);
    const shared = new SharedArrayBuffer(1);
    const interruptBuffer = new Uint8Array(shared);
    const timerThread = new Worker(
      "const { parentPort, workerData } = require('node:worker_threads'); setTimeout(() => { new Uint8Array(workerData)[0] = 2; parentPort.postMessage('sigint'); }, 150);",
      { eval: true, workerData: shared },
    );
    try {
      const result = await executePythonScript({
        source: 'while True:\n    pass',
        bars,
        cpuTimeoutMs: 150,
        indexURL: pyodideIndexURL,
        interruptBuffer,
      });
      expect(result.plots).toEqual([]);
      expect(result.error?.message).toMatch(/limit exceeded|KeyboardInterrupt/i);
    } finally {
      await timerThread.terminate();
    }
  }, 60_000);

  it('implements the ScriptRuntime contract', async () => {
    const runtime = createPythonRuntime({ indexURL: pyodideIndexURL });
    const compiled = await runtime.compile('def compute(bars, inputs):\n    ochart_plot("Count", [len(bars)] * len(bars))', 'Count');
    expect(compiled.error).toBeUndefined();
    const result = await runtime.execute(compiled.module as NonNullable<typeof compiled.module>, bars, {});
    expect(result.error).toBeUndefined();
    expect(result.plots[0]?.values).toEqual(new Array(6).fill(6));
    runtime.dispose();
  }, 60_000);
});

describe('Python runtime stubs and MEMFS hardening', () => {
  it('stubs __import__, exec, eval and compile at runtime, including obfuscated builtins access', async () => {
    for (const code of [
      "__builtins__['__imp' + 'ort__']('os')",
      "__builtins__['__imp' + 'ort__']('sys')",
      "__builtins__['eval']('2 + 2')",
      "__builtins__['exec']('x = 1')",
      "__builtins__['compile']('1', 'x', 'eval')",
    ]) {
      const result = await executePythonScript({ source: code, bars, indexURL: pyodideIndexURL, cpuTimeoutMs: 5_000 });
      expect(result.plots, code).toEqual([]);
      expect(result.error?.message, code).toMatch(/blocked|not permitted|Error/i);
    }
    const ok = await executePythonScript({
      source: "ochart_plot('sqrt', [__builtins__['__imp' + 'ort__']('math').sqrt(9)])",
      bars,
      indexURL: pyodideIndexURL,
    });
    expect(ok.error).toBeUndefined();
    expect(ok.plots[0]?.values[0]).toBe(3);
  }, 60_000);

  it('unmounts every non-MEMFS mount, including root', () => {
    const unmounted: string[] = [];
    const fakeFs = {
      mounts: [
        { type: 'NODEFS', mountpoint: '/' },
        { type: 'WORKERFS', mountpoint: '/host' },
        { type: 'MEMFS', mountpoint: '/tmp' },
      ],
      unmount(point: string) { unmounted.push(point); },
    };
    enforceMemFsOnly(fakeFs);
    expect(unmounted).toEqual(['/', '/host']);
  });
});
