import { _electron as electron, type ElectronApplication, type Page } from '@playwright/test';
import { mkdirSync, mkdtempSync, rmSync } from 'node:fs';
import { rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import path from 'node:path';

export interface OChartLaunchOptions {
  /** Environment overrides; a value of `undefined` removes an inherited variable. */
  readonly env?: Readonly<Record<string, string | undefined>>;
  /** Extra Electron/Chromium switches appended after the isolation switches. */
  readonly extraArgs?: readonly string[];
  /** Reuse an explicit userData directory (for repeated-launch tests). */
  readonly userDataDir?: string;
  /** When false the caller owns/removes `userDataDir`; defaults to true. */
  readonly cleanup?: boolean;
}

export interface LaunchedOChart {
  readonly app: ElectronApplication;
  readonly page: Page;
  readonly userDataDir: string;
}

const trackedUserDataDirs = new Set<string>();
let exitHookRegistered = false;

function cleanupSync(): void {
  for (const dir of trackedUserDataDirs) {
    try {
      rmSync(dir, { recursive: true, force: true, maxRetries: 3, retryDelay: 50 });
    } catch {
      // Best-effort cleanup of a temp directory.
    }
  }
  trackedUserDataDirs.clear();
}

function track(dir: string): void {
  trackedUserDataDirs.add(dir);
  if (!exitHookRegistered) {
    exitHookRegistered = true;
    process.once('exit', cleanupSync);
  }
}

function buildEnv(overrides: Readonly<Record<string, string | undefined>> | undefined): NodeJS.ProcessEnv {
  const env: NodeJS.ProcessEnv = { ...process.env };
  for (const [key, value] of Object.entries(overrides ?? {})) {
    if (value === undefined) delete env[key];
    else env[key] = value;
  }
  return env;
}

/**
 * Launches the built (or OCHART_E2E_EXE packaged) O-Chart app against a unique
 * temporary userData directory so tests can never read or write the real user's
 * workspace. Main verifies `app.getPath('userData')` against OCHART_E2E_USER_DATA_DIR
 * and aborts if Electron ignored the switch. The temp directory is removed when
 * the returned `app.close()` resolves.
 */
export async function launchOChart(options: OChartLaunchOptions = {}): Promise<LaunchedOChart> {
  const exe = process.env.OCHART_E2E_EXE;
  const shouldCleanup = options.cleanup !== false;
  const userDataDir = options.userDataDir
    ? path.resolve(options.userDataDir)
    : mkdtempSync(path.join(tmpdir(), 'ochart-e2e-'));
  mkdirSync(userDataDir, { recursive: true });
  if (shouldCleanup) track(userDataDir);
  const env = buildEnv(options.env);
  env.OCHART_E2E_USER_DATA_DIR = userDataDir;
  const switches = ['--disable-gpu', `--user-data-dir=${userDataDir}`, ...(options.extraArgs ?? [])];
  let app: ElectronApplication;
  try {
    app = await electron.launch(exe
      ? { executablePath: exe, args: switches, env }
      : { args: ['.', ...switches], env });
  } catch (error) {
    if (shouldCleanup) {
      trackedUserDataDirs.delete(userDataDir);
      rmSync(userDataDir, { recursive: true, force: true, maxRetries: 3, retryDelay: 50 });
    }
    throw error;
  }
  let cleanupPromise: Promise<void> | null = null;
  const cleanupDir = (): Promise<void> => {
    if (!shouldCleanup) return Promise.resolve();
    if (cleanupPromise === null) {
      trackedUserDataDirs.delete(userDataDir);
      cleanupPromise = rm(userDataDir, { recursive: true, force: true, maxRetries: 5, retryDelay: 100 })
        .catch(() => undefined);
    }
    return cleanupPromise;
  };
  const originalClose = app.close.bind(app);
  let closed = false;
  app.close = async (): Promise<void> => {
    if (closed) return;
    closed = true;
    try {
      await originalClose();
    } finally {
      await cleanupDir();
    }
  };
  try {
    const page = await app.firstWindow();
    await page.waitForLoadState('domcontentloaded');
    return { app, page, userDataDir };
  } catch (error) {
    await app.close().catch(() => undefined);
    throw error;
  }
}

export { rmSync as removeTempDirSync };
export function makeTempUserDataDir(prefix = 'ochart-e2e-'): string {
  return mkdtempSync(path.join(tmpdir(), prefix));
}
