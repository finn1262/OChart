import { describe, expect, it } from 'vitest';
import type { Bar } from '../../src/shared/types.js';
import type { ScriptRuntime } from '../../src/shared/contracts.js';
import {
  createIndicatorService, IndicatorRegistry, ScriptComputeError, type WorkspaceFileBridge,
} from '../../src/indicators/index.js';
import { validatePythonSource } from '../../src/indicators/python-guard.js';

const bars: Bar[] = [1, 2, 3, 4, 5].map((close, i) => ({
  time: 1_700_000_000_000 + i * 60_000,
  open: close - 0.5,
  high: close + 1,
  low: close - 1,
  close,
  volume: 10,
}));

function memoryBridge(initial: Record<string, string> = {}): WorkspaceFileBridge & {
  readonly files: Map<string, string>;
} {
  const files = new Map<string, string>(Object.entries(initial));
  return {
    files,
    async readWorkspaceFile(path) {
      const content = files.get(path);
      if (content === undefined) throw new Error(`ENOENT: ${path}`);
      return content;
    },
    async writeWorkspaceFile(path, content) {
      files.set(path, content);
    },
  };
}

const jsSource = `defineStudy({
  name: 'Persisted SMA',
  pane: 'overlay',
  inputs: [{ key: 'period', label: 'Length', type: 'integer', default: 2, min: 1, max: 10 }],
  styles: [{ key: 'line', label: 'Line', default: '#26a69a' }],
});
const out = [];
for (let i = 0; i < bars.length; i++) {
  if (i < inputs.period - 1) { out.push(null); continue; }
  let sum = 0;
  for (let j = i - inputs.period + 1; j <= i; j++) sum += bars[j].close;
  out.push(sum / inputs.period);
}
plot('Persisted SMA', out, { color: styles.line });
`;

const pineSource = '//@version=5\nindicator("Persisted Pine", overlay=true)\nplot(ta.sma(close, 2), "SMA")';

function pythonRuntimeMock(): ScriptRuntime {
  const sources = new Map<string, string>();
  return {
    language: 'python',
    async compile(source, name) {
      const guard = validatePythonSource(source);
      if (!guard.ok) return { error: guard.error ?? { message: 'Blocked Python script' } };
      const id = `python-mock-${sources.size + 1}`;
      sources.set(id, source);
      return { module: { id, language: 'python', name: name ?? 'Python', inputs: [], styles: [], pane: 'pane' } };
    },
    async execute(module, inputBars) {
      return { plots: [{ id: 'py', name: 'Py', kind: 'line', color: '#fff', values: inputBars.map((b) => b.close) }] };
    },
    dispose() { sources.clear(); },
  };
}

describe('script persistence, reload, edit and delete', () => {
  it('re-registers persisted JS, TS and Pine scripts with their original deterministic IDs', async () => {
    const bridge = memoryBridge();
    const first = createIndicatorService({ bridge });
    const js = await first.registerScript(jsSource, 'javascript', 'Persisted SMA');
    expect(js.id).toMatch(/^script-javascript-[0-9a-f]{8}$/);
    const ts = await first.registerScript('const p: number = 2;\nplot("Close", bars.map(b => b.close / p));', 'typescript', 'Persisted TS');
    const pine = await first.registerScript(pineSource, 'pine', 'Persisted Pine');
    expect(js.error ?? ts.error ?? pine.error).toBeUndefined();
    for (const id of [js.id, ts.id, pine.id]) {
      expect((await first.persistScript(id as string, bridge)).ok).toBe(true);
    }
    expect(bridge.files.has('scripts/index.json')).toBe(true);
    expect([...bridge.files.keys()].filter((f) => f.startsWith('scripts/')).length).toBe(4);

    const restarted = createIndicatorService({ bridge });
    const report = await restarted.restoreScripts({ bridge });
    expect(report.failed).toEqual([]);
    expect(report.restored.sort()).toEqual([js.id, ts.id, pine.id].sort());
    expect(restarted.listPlugins().some((p) => p.id === js.id)).toBe(true);
    expect(restarted.getScriptSource(js.id as string)).toBe(jsSource);
    expect(restarted.getScriptSource('sma')).toBeUndefined();
    const plots = await restarted.computeResult(js.id as string, bars, { period: 3, 'style.line': '#ff0000' });
    expect(plots.error).toBeUndefined();
    expect(plots.plots[0]?.color).toBe('#ff0000');
    expect(plots.plots[0]?.values).toEqual([null, null, 2, 3, 4]);
  });

  it('supports editing a script (new deterministic ID) and deleting the old one', async () => {
    const bridge = memoryBridge();
    const service = createIndicatorService({ bridge });
    const original = await service.registerScript(jsSource, 'javascript', 'Persisted SMA');
    await service.persistScript(original.id as string, bridge);
    expect(service.getScriptSource(original.id as string)).toBe(jsSource);

    const editedSource = jsSource.replace('default: 2', 'default: 3');
    const edited = await service.registerScript(editedSource, 'javascript', 'Persisted SMA');
    expect(edited.id).toBeDefined();
    expect(edited.id).not.toBe(original.id);
    await service.persistScript(edited.id as string, bridge);
    expect((await service.deleteScript(original.id as string, bridge)).ok).toBe(true);
    expect(service.getScriptSource(original.id as string)).toBeUndefined();
    expect((await service.deleteScript('sma', bridge)).ok).toBe(false);
    expect((await service.deleteScript('does-not-exist', bridge)).ok).toBe(false);

    const restarted = createIndicatorService({ bridge });
    const report = await restarted.restoreScripts();
    expect(report.restored).toEqual([edited.id]);
    expect(restarted.getScriptSource(edited.id as string)).toBe(editedSource);
    expect(restarted.listPlugins().some((p) => p.id === original.id)).toBe(false);
  });

  it('recovers legacy scripts saved without a manifest from workspace study IDs', async () => {
    const bridge = memoryBridge();
    const first = createIndicatorService({ bridge });
    const registered = await first.registerScript(pineSource, 'pine', 'Persisted Pine');
    // Legacy shell wrote only scripts/<id>.<ext>, with no scripts/index.json.
    bridge.files.set(`scripts/${registered.id}.pine`, pineSource);
    bridge.files.delete('scripts/index.json');

    const restarted = createIndicatorService({ bridge });
    const report = await restarted.restoreScripts({ knownIds: [registered.id as string, 'sma'] });
    expect(report.restored).toEqual([registered.id]);
    expect(report.failed).toEqual([]);
    expect(restarted.getPlugin(registered.id as string)?.name).toBe('Persisted Pine');
    const plots = await restarted.compute(registered.id as string, bars, {});
    expect(plots[0]?.values).toEqual([null, 1.5, 2.5, 3.5, 4.5]);
  });

  it('restores idempotently and tries metadata-derived name candidates for legacy IDs', async () => {
    const bridge = memoryBridge();
    const first = createIndicatorService({ bridge });
    const registered = await first.registerScript(jsSource, 'javascript', 'Persisted SMA');
    bridge.files.set(`scripts/${registered.id}.js`, jsSource);
    bridge.files.delete('scripts/index.json');

    const restarted = createIndicatorService({ bridge });
    const firstReport = await restarted.restoreScripts({ knownIds: [registered.id as string] });
    expect(firstReport.restored).toEqual([registered.id]);
    const secondReport = await restarted.restoreScripts({ knownIds: [registered.id as string] });
    expect(secondReport.restored).toEqual([]);
    expect(secondReport.failed).toEqual([]);
    expect(restarted.listPlugins().filter((p) => p.id === registered.id).length).toBe(1);
  });

  it('reports deterministic ID mismatches and malformed manifest entries', async () => {
    const bridge = memoryBridge({
      'scripts/index.json': JSON.stringify({ version: 1, entries: [
        { id: 'pine-00000000', language: 'pine', name: 'Persisted Pine', file: 'scripts/pine-00000000.pine' },
        { id: 'bad', language: 'pine', name: 'Traversal', file: 'scripts/../evil.pine' },
      ] }),
      'scripts/pine-00000000.pine': pineSource,
    });
    const service = createIndicatorService({ bridge });
    const report = await service.restoreScripts();
    expect(report.restored).toEqual([]);
    expect(report.failed.some((f) => f.error.includes('script-id-mismatch'))).toBe(true);
    expect(report.failed.some((f) => f.error.includes('Invalid persisted script record'))).toBe(true);
  });

  it('quarantines a corrupt manifest on writes, warns visibly and preserves recoverable entries', async () => {
    const corruptJson = '{ "version": 1, "entries": [ {"id":"bad","language":"pine"},';
    const bridge = memoryBridge({ 'scripts/index.json': corruptJson });
    const service = createIndicatorService({ bridge });

    const first = await service.registerScript(jsSource, 'javascript', 'Persisted SMA');
    const second = await service.registerScript(pineSource, 'pine', 'Persisted Pine');
    const written = await service.persistScript(first.id as string, bridge);
    expect(written.ok).toBe(true);
    expect(written.warnings?.some((w) => w.includes('quarantined'))).toBe(true);
    const quarantined = [...bridge.files.keys()].filter((f) => f.startsWith('scripts/index.corrupt.'));
    expect(quarantined.length).toBe(1);
    expect(bridge.files.get(quarantined[0] as string)).toBe(corruptJson);

    await service.persistScript(second.id as string, bridge);
    const manifest = JSON.parse(bridge.files.get('scripts/index.json') as string) as {
      entries: readonly { id: string }[];
    };
    expect(manifest.entries.map((e) => e.id).sort()).toEqual([first.id, second.id].sort());

    // A malformed individual entry is skipped with a warning rather than silently dropped.
    const withBadEntry = JSON.stringify({ version: 1, entries: [
      { id: second.id, language: 'pine', name: 'Persisted Pine', file: `scripts/${second.id}.pine` },
      { id: 'broken', language: 'unknown', file: 'scripts/broken.pine' },
    ] });
    bridge.files.set('scripts/index.json', withBadEntry);
    const removed = await service.deleteScript(first.id as string, bridge);
    expect(removed.ok).toBe(true);
    expect(removed.warnings?.some((w) => w.includes('Skipped malformed script manifest entry'))).toBe(true);
    const afterDelete = JSON.parse(bridge.files.get('scripts/index.json') as string) as {
      entries: readonly { id: string }[];
    };
    expect(afterDelete.entries.map((e) => e.id)).toEqual([second.id]);
  });

  it('surfaces script compute errors as structured ScriptError with line and message', async () => {
    const service = createIndicatorService();
    const registered = await service.registerScript(
      "plot('ok', [1]);\nthrow new Error('boom');",
      'javascript',
      'Boom',
    );
    const result = await service.computeResult(registered.id as string, bars, {});
    expect(result.plots).toEqual([]);
    expect(result.error?.message).toContain('boom');
    expect(result.error?.line).toBe(2);
    expect(result.error?.unsupported).toBeUndefined();

    try {
      await service.compute(registered.id as string, bars, {});
      expect.unreachable('compute should throw');
    } catch (failure) {
      expect(failure).toBeInstanceOf(ScriptComputeError);
      const detailed = failure as ScriptComputeError;
      expect(detailed.detail.line).toBe(2);
      expect(detailed.message).toContain('(line 2)');
    }
  });

  it('propagates structured compile errors including unsupported features', async () => {
    const service = createIndicatorService({ pythonRuntime: pythonRuntimeMock() });
    const result = await service.registerScript('import os\n', 'python', 'Blocked');
    expect(result.id).toBeUndefined();
    expect(result.detail).toEqual({
      message: "Import of 'os' is blocked in the O-Chart Python sandbox",
      line: 1,
      unsupported: 'import:os',
    });
    const pine = await service.registerScript('//@version=4\nindicator("Old")\nplot(close)', 'pine');
    expect(pine.detail?.unsupported).toBe('version-4');
    expect(pine.detail?.line).toBe(1);
  });

  it('exposes registry APIs for direct consumers', () => {
    const registry = new IndicatorRegistry();
    expect(registry.getPlugin('sma')?.name).toBe('Simple Moving Average');
    expect(registry.getScriptSource('sma')).toBeUndefined();
    registry.dispose();
  });
});
