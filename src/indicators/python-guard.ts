/** Static import/IO guard for O-Chart Python indicator scripts. */

import type { ScriptCompileError } from '../shared/types.js';

export const BLOCKED_PYTHON_MODULES: readonly string[] = [
  'js', 'pyodide', 'os', 'subprocess', 'socket', 'urllib', 'http',
  'sys', 'ctypes', 'importlib', 'micropip', 'pathlib', 'shutil',
  'ssl', 'ftplib', 'requests', 'tempfile', 'webbrowser',
];

export interface PythonGuardResult {
  readonly ok: boolean;
  readonly error?: ScriptCompileError;
}

function maskStringsAndComments(source: string): string {
  let out = '';
  let i = 0;
  while (i < source.length) {
    const ch = source[i] as string;
    if (ch === '\r') {
      out += '\r';
      if (source[i + 1] === '\n') {
        out += '\n';
        i += 2;
      } else i++;
      continue;
    }
    if (ch === '\n') {
      out += '\n';
      i++;
      continue;
    }
    if (ch === '#') {
      while (i < source.length && source[i] !== '\n' && source[i] !== '\r') {
        out += ' ';
        i++;
      }
      continue;
    }
    const triple = source.slice(i, i + 3);
    if (triple === "'''" || triple === '"""') {
      out += '   ';
      i += 3;
      while (i < source.length && source.slice(i, i + 3) !== triple) {
        if (source[i] === '\n') {
          out += '\n';
        } else if (source[i] === '\r') {
          out += '\r';
        } else out += ' ';
        i++;
      }
      if (i < source.length) {
        out += '   ';
        i += 3;
      }
      continue;
    }
    if (ch === "'" || ch === '"') {
      const quote = ch;
      out += ' ';
      i++;
      while (i < source.length && source[i] !== quote) {
        if (source[i] === '\\' && i + 1 < source.length) {
          out += '  ';
          i += 2;
          continue;
        }
        if (source[i] === '\n') {
          out += '\n';
        } else if (source[i] === '\r') {
          out += '\r';
        } else out += ' ';
        i++;
      }
      if (i < source.length) {
        out += ' ';
        i++;
      }
      continue;
    }
    out += ch;
    i++;
  }
  return out;
}

function lineAt(source: string, index: number): number {
  let line = 1;
  for (let i = 0; i < Math.min(index, source.length); i++) {
    if (source[i] === '\n') line++;
  }
  return line;
}

/** Rejects forbidden imports and dynamic IO builtins before any Python executes. */
export function validatePythonSource(source: string): PythonGuardResult {
  if (source.length === 0) {
    return { ok: false, error: { message: 'Python script is empty', line: 1, unsupported: 'empty-script' } };
  }
  if (source.length > 64_000) {
    return { ok: false, error: { message: 'Python script exceeds the 64,000 character limit', line: 1, unsupported: 'size-limit' } };
  }
  const code = maskStringsAndComments(source);
  const blocked = new Set(BLOCKED_PYTHON_MODULES);

  const importPattern = /(?:^|\n)[ \t]*(?:import|from)[ \t]+([A-Za-z_][A-Za-z0-9_.]*(?:[ \t]*,[ \t]*[A-Za-z_][A-Za-z0-9_.]*)*)/g;
  for (const match of code.matchAll(importPattern)) {
    const index = match.index ?? 0;
    const names = (match[1] ?? '').split(',').map((name) => name.trim().split('.')[0] ?? '');
    for (const name of names) {
      if (blocked.has(name)) {
        return {
          ok: false,
          error: {
            message: `Import of '${name}' is blocked in the O-Chart Python sandbox`,
            line: lineAt(source, index + match[0].indexOf(name)),
            unsupported: `import:${name}`,
          },
        };
      }
    }
  }

  const directBridge = /\b(?:js|pyodide)\s*\.\s*[A-Za-z_]/g;
  for (const match of code.matchAll(directBridge)) {
    return {
      ok: false,
      error: {
        message: `Direct access to '${match[0].split('.')[0]}' is blocked in the O-Chart Python sandbox`,
        line: lineAt(source, match.index ?? 0),
        unsupported: `bridge:${match[0].split('.')[0]}`,
      },
    };
  }

  const forbiddenCalls = /\b(builtins\s*\.\s*)?(open|__import__|exec|eval|compile|breakpoint)\s*\(/g;
  for (const match of code.matchAll(forbiddenCalls)) {
    const call = match[2] ?? '';
    return {
      ok: false,
      error: {
        message: `Call to '${call}' is blocked in the O-Chart Python sandbox`,
        line: lineAt(source, match.index ?? 0),
        unsupported: `builtin:${call}`,
      },
    };
  }

  return { ok: true };
}

/** Python bootstrap applied before any user script runs. */
export const PYTHON_SANDBOX_BOOTSTRAP = `
import sys as _ochart_sys, builtins as _ochart_builtins
_OCHART_BLOCKED = frozenset([
    'js', 'pyodide', 'os', 'posix', 'subprocess', 'socket', 'urllib', 'http', 'sys',
    'ctypes', 'importlib', 'micropip', 'pathlib', 'shutil', 'ssl', 'ftplib',
    'requests', 'tempfile', 'webbrowser',
])
class _OChartImportBlocker:
    def find_spec(self, fullname, path=None, target=None):
        if fullname.split('.')[0] in _OCHART_BLOCKED:
            raise ImportError('blocked module in O-Chart sandbox: ' + fullname)
        return None
_ochart_sys.meta_path.insert(0, _OChartImportBlocker())
for _name in list(_ochart_sys.modules):
    if _name.split('.')[0] in _OCHART_BLOCKED and _name != 'sys':
        del _ochart_sys.modules[_name]
def _ochart_denied(*args, **kwargs):
    raise PermissionError('operation not permitted in O-Chart Python sandbox')
def _ochart_install_guards():
    getframe = _ochart_sys._getframe
    def trusted(frame):
        return frame.f_code.co_filename.startswith('/lib/python')
    real_import = _ochart_builtins.__import__
    real_compile = _ochart_builtins.compile
    real_eval = _ochart_builtins.eval
    def guarded_import(name, globals=None, locals=None, fromlist=(), level=0):
        root = str(name).split('.')[0]
        if root in _OCHART_BLOCKED:
            raise ImportError('blocked module in O-Chart sandbox: ' + str(name))
        return real_import(name, globals, locals, fromlist, level)
    def guarded_compile(source, filename, mode, *args, **kwargs):
        if trusted(getframe(1)):
            return real_compile(source, filename, mode, *args, **kwargs)
        raise PermissionError('operation not permitted in O-Chart Python sandbox')
    def guarded_eval(source, globals=None, locals=None):
        if trusted(getframe(1)):
            return real_eval(source, globals, locals)
        raise PermissionError('operation not permitted in O-Chart Python sandbox')
    _ochart_builtins.__import__ = guarded_import
    _ochart_builtins.open = _ochart_denied
    _ochart_builtins.breakpoint = _ochart_denied
    _ochart_builtins.exec = _ochart_denied
    _ochart_builtins.eval = guarded_eval
    _ochart_builtins.compile = guarded_compile
_ochart_install_guards()
del _ochart_sys, _ochart_builtins, _name, _OChartImportBlocker, _ochart_denied, _ochart_install_guards
`;