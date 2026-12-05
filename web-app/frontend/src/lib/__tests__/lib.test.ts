import { afterEach, describe, expect, it, vi } from 'vitest';
import {
  formatBytes,
  formatUserError,
  getPreviewKind,
  isConflictPath,
  joinPath,
  parseConflictName,
  splitPath,
} from '../format';
import { desktopBridge, isDesktopRuntime, normalizeServerUrl } from '../platform';

describe('format helpers', () => {
  it('formats byte sizes cleanly', () => {
    expect(formatBytes(0)).toBe('0 B');
    expect(formatBytes(512)).toBe('512 B');
    expect(formatBytes(1536)).toBe('1.5 KB');
    expect(formatBytes(1024 * 1024 * 2)).toBe('2.0 MB');
  });

  it('splits and joins workspace relative paths', () => {
    expect(splitPath('readme.md')).toEqual({ parent: '', name: 'readme.md' });
    expect(splitPath('art/scenes/hero.ac')).toEqual({
      parent: 'art/scenes',
      name: 'hero.ac',
    });
    expect(joinPath('', 'hero.ac')).toBe('hero.ac');
    expect(joinPath('art/scenes/', '/hero.ac')).toBe('art/scenes/hero.ac');
  });

  it('parses conflict filenames accurately', () => {
    const parsed = parseConflictName('projects/art/hero.conflict-studio-pc-1735000000.png');
    expect(parsed).toEqual({
      originalPath: 'projects/art/hero.png',
      deviceName: 'studio-pc',
      timestamp: 1735000000,
    });
    expect(isConflictPath('projects/art/hero.conflict-studio-pc-1735000000.png')).toBe(true);
    expect(isConflictPath('Makefile.conflict-dev-42')).toBe(true);
    expect(isConflictPath('normal/report.pdf')).toBe(false);
    expect(isConflictPath('notes.conflict-bad-notanumber.txt')).toBe(false);
  });

  it('detects previewable image and text extensions', () => {
    expect(getPreviewKind('renders/shot.PNG')).toBe('image');
    expect(getPreviewKind('notes/readme.md')).toBe('text');
    expect(getPreviewKind('assets/scene.bin')).toBe('none');
  });

  it('formats raw network and API errors into friendly user messages', () => {
    expect(
      formatUserError(new TypeError('Load failed'), {
        serverUrl: 'http://127.0.0.1:8080',
      }),
    ).toBe(
      'Unable to connect to http://127.0.0.1:8080. Check the server address and make sure the Eggman Sync server is running.',
    );

    expect(
      formatUserError({
        status: 401,
        code: 'INVALID_CREDENTIALS',
        message: 'invalid username or password',
      }),
    ).toBe('Incorrect username or password. Please try again.');

    expect(
      formatUserError({
        status: 400,
        code: 'INVALID_WORKSPACE_NAME',
        message: 'workspace name must be between 1 and 128 characters',
      }),
    ).toBe('Workspace name must be between 1 and 128 characters.');
  });
});

describe('platform adapter', () => {
  afterEach(() => {
    vi.unstubAllGlobals();
  });

  it('detects web runtime when __TAURI_INTERNALS__ is absent', async () => {
    vi.stubGlobal('window', {});
    expect(isDesktopRuntime()).toBe(false);
    await expect(desktopBridge.getDaemonStatus()).rejects.toThrow(/desktop runtime/);
  });

  it('forwards commands to __TAURI_INTERNALS__.invoke in desktop mode', async () => {
    const invoke = vi.fn().mockResolvedValue({
      connection: 'online',
      paused: false,
      pending_ops: 0,
      unresolved_conflicts: 0,
      tracked_folders: [],
      artcraft_config: {
        enabled: false,
        autosave_interval_secs: 300,
        control_dir: null,
        cli_binaries: [],
      },
      last_error: null,
      last_sync_at: null,
    });
    vi.stubGlobal('window', { __TAURI_INTERNALS__: { invoke } });

    expect(isDesktopRuntime()).toBe(true);
    const status = await desktopBridge.getDaemonStatus();
    expect(status.connection).toBe('online');
    expect(invoke).toHaveBeenCalledWith('get_daemon_status', undefined);
  });

  it('normalizes user-entered server addresses cleanly', () => {
    expect(normalizeServerUrl('localhost:8080')).toBe('http://localhost:8080');
    expect(normalizeServerUrl('http://127.0.0.1:8080/')).toBe('http://127.0.0.1:8080');
    expect(normalizeServerUrl('https://sync.example.com/subpath/')).toBe(
      'https://sync.example.com/subpath',
    );
    expect(normalizeServerUrl('   ')).toBeNull();
    expect(normalizeServerUrl('ftp://invalid.example.com')).toBeNull();
  });
});
