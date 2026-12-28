// Fixtures for config.rs / cli.rs / keymap.rs / api.rs: runs LosslessCut's own config store (real
// electron-store on a temp dir with a fake electron), yargs-parser, zod, the express HTTP API, the menu
// template and the keyboard helpers, and records their outputs for the Rust port to replay.
import assert from 'node:assert/strict';
import { mkdtempSync, readFileSync, readdirSync, existsSync, writeFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import net from 'node:net';
import { tmpdir } from 'node:os';
import path from 'node:path';

import yargsParser from 'yargs-parser';
import JSON5 from 'json5';
import { z } from 'zod';

import { test, expect, vi } from 'vitest';
import { LLC, writeFixture, fakeMain } from './setup';
import { configSchema, keyboardActionSchema, keyBindingSchema, openFilesActionArgsSchema } from '/Users/stan/Projects/learn/lossless-cut/src/common/types.ts';
import * as configStore from '/Users/stan/Projects/learn/lossless-cut/src/main/configStore.ts';
import * as mainUtil from '/Users/stan/Projects/learn/lossless-cut/src/main/util.ts';
import { isRequestAllowed } from '/Users/stan/Projects/learn/lossless-cut/src/main/httpServerUtil.ts';
import { langNames, mapLang } from '/Users/stan/Projects/learn/lossless-cut/src/common/i18n.ts';
import { appLinkTargets, getAppLinkUrl, websiteUrl } from '/Users/stan/Projects/learn/lossless-cut/src/common/websiteUrls.ts';
import * as constants from '/Users/stan/Projects/learn/lossless-cut/src/common/constants.ts';
import * as links from '/Users/stan/Projects/learn/lossless-cut/src/common/links.ts';
import startHttpServerFactory from '/Users/stan/Projects/learn/lossless-cut/src/main/httpServer.ts';
import menu from '/Users/stan/Projects/learn/lossless-cut/src/main/menu.ts';

const nodeRequire = createRequire(path.join(LLC, 'package.json'));
const uniq = nodeRequire('lodash/uniq') as (v: unknown[]) => unknown[];
const orderBy = nodeRequire('lodash/orderBy') as <T>(v: T[], preds: ((x: T) => unknown)[]) => T[];

// ---- Electron / store / logger fakes (hoisted so the vi.mock factories can use them) ----
const fakes = vi.hoisted(() => {
  const logs: { level: string, message: unknown, args: unknown[] }[] = [];
  const calls: { kind: string, args: unknown[] }[] = [];
  const app = {
    getVersion: () => '3.70.3',
    getPath: (_name: string) => '/fake/userData',
    isPackaged: true,
    quit: () => { calls.push({ kind: 'app.quit', args: [] }); },
  };
  const lastMenu = { template: undefined as unknown };
  const Menu = {
    buildFromTemplate: (template: unknown) => template,
    setApplicationMenu: (m: unknown) => { lastMenu.template = m; },
  };
  const shell = {
    showItemInFolder: (p: string) => { calls.push({ kind: 'shell.showItemInFolder', args: [p] }); },
    openPath: (p: string) => { calls.push({ kind: 'shell.openPath', args: [p] }); },
  };
  const logger = {
    info: (message: unknown, ...args: unknown[]) => { logs.push({ level: 'info', message, args }); },
    warn: (message: unknown, ...args: unknown[]) => { logs.push({ level: 'warn', message, args }); },
    error: (message: unknown, ...args: unknown[]) => { logs.push({ level: 'error', message, args }); },
    debug: (message: unknown, ...args: unknown[]) => { logs.push({ level: 'debug', message, args }); },
  };
  return { logs, calls, app, lastMenu, Menu, shell, logger };
});

vi.mock('electron', () => ({ default: { app: fakes.app, Menu: fakes.Menu, shell: fakes.shell }, app: fakes.app, Menu: fakes.Menu, shell: fakes.shell }));
vi.mock('/Users/stan/Projects/learn/lossless-cut/src/main/logger.ts', () => ({ default: fakes.logger, logFilePath: '/fake/userData/app.log' }));
// electron-store's own `require('electron')` is not intercepted, so wrap the real `conf` exactly like electron-store 5.1.1 does.
vi.mock('electron-store', () => {
  const { createRequire } = require('node:module') as { createRequire: (p: string) => NodeRequire };
  const path = require('node:path') as typeof import('node:path');
  const Conf = createRequire('/Users/stan/Projects/learn/lossless-cut/package.json')('conf');
  class ElectronStore extends Conf {
    constructor(options: Record<string, unknown> = {}) {
      const defaultCwd = fakes.app.getPath('userData');
      const opts = { name: 'config', ...options } as { name: string, cwd?: string };
      if (opts.cwd) {
        opts.cwd = path.isAbsolute(opts.cwd) ? opts.cwd : path.join(defaultCwd, opts.cwd);
      } else {
        opts.cwd = defaultCwd;
      }
      super({ ...opts, configName: opts.name });
    }
  }
  return { default: ElectronStore };
});
// `t()` returns the key (no resources load), with i18next interpolation applied.
vi.mock('i18next', () => {
  const t = (key: string, opts?: Record<string, unknown>) => key.replace(/\{\{(\w+)\}\}/g, (_m, k: string) => String(opts?.[k] ?? ''));
  const i18n = { t, changeLanguage: async () => undefined, init: async () => undefined, dir: () => 'ltr' };
  return { default: i18n, t };
});

const configKeys = Object.keys(configSchema.shape);

/** JSON.stringify drops `undefined`; keep it visible so the Rust side can be compared exactly. */
const UNDEF = { $undefined: true };
function keepUndefined(v: unknown): unknown {
  if (v === undefined) return UNDEF;
  if (Array.isArray(v)) return v.map(keepUndefined);
  if (v !== null && typeof v === 'object') {
    return Object.fromEntries(Object.entries(v as Record<string, unknown>).map(([k, val]) => [k, keepUndefined(val)]));
  }
  return v;
}
function withoutUndefined(v: unknown): unknown {
  return JSON.parse(JSON.stringify(v));
}
/** winston's console format: `util.format(message, ...splat)` with errors reduced to their message. */
const formatLog = (l: { level: string, message: unknown, args: unknown[] }) => [l.level, l.message, ...l.args.map((a) => (a instanceof Error ? `Error: ${a.message}` : a))].join(' ');

// ---- 1. Config store on a temp dir: defaults, migrations, --settings-json, set/delete/reset ----
type StoreOp = { op: 'set', key: string, value: unknown } | { op: 'settingsJson', json: string } | { op: 'reset', key: string } | { op: 'init' };
type StoreScenario = { name: string, seed?: string, ops?: StoreOp[], customConfigDir?: string };

const storeScenarios: StoreScenario[] = [
  { name: 'empty' },
  {
    name: 'legacy-all',
    seed: JSON.stringify({
      enableTransferTimestamps: true,
      darkMode: false,
      customOutDir: '/tmp/out',
      cleanupChoices: { trashTmpFiles: false },
      keyBindings: [
        { keys: 'Ctrl+Shift+S', action: 'export' },
        { keys: 'plus+q', action: 'addSegment' },
        { keys: 'command+option+return', action: 'makeCursorTimeZero' },
        { keys: 'Escape', action: 'reloadFile' },
        { keys: 'ctrl+unknownkey', action: 'undo' },
        { keys: 'ctrl+', action: 'redo' },
        { keys: 'f13', action: 'play' },
        { keys: 'Shift+P', action: 'pause' },
        { keys: 'PLUS+Q', action: 'togglePlayResetSpeed' },
        { keys: 'Ctrl+Alt+Del+Ins+NumLock+Help+(+)+*+`+\\+;+\'+[+]+,+./+-+=+Space+Tab+Backspace+Esc+Enter+0+9+pause+f24', action: 'toggleFullscreenVideo' },
        { keys: 'up+down+left+right+pageup+pagedown+home+end+capslock', action: 'jumpTimelineStart' },
        { keys: '', action: 'reloadFile' },
        { keys: 'Ctrl+shift+Meta+Alt', action: 'toggleSettings' },
      ],
      unknownKey: { a: 1 },
      playbackVolume: 'loud',
      keyframeCut: 'yes',
      version: 1,
      theme: 'dark',
    }),
    ops: [
      { op: 'init' },
      { op: 'settingsJson', json: '{playbackVolume: 0.5, keyBindings: [{keys: "KeyQ", action: "play"}], cleanupChoices: {trashTmpFiles: false, askForCleanup: true, closeFile: true, trashSourceFile: true, extra: 1}}' },
      { op: 'settingsJson', json: '{playbackVolume: 0.7}' },
    ],
  },
  {
    name: 'legacy-falsy-values',
    seed: JSON.stringify({ enableTransferTimestamps: 0, darkMode: 0, customOutDir: '', keyBindings: [{ keys: 'ctrl+shift+KeyS', action: 'export' }], version: 7 }),
  },
  {
    name: 'legacy-keybindings-case-insensitive',
    seed: JSON.stringify({ keyBindings: [{ keys: 'CTRL+A', action: 'undo' }, { keys: 'KeyZ', action: 'undo' }], version: 5 }),
  },
  {
    name: 'no-ctrl-no-migration',
    seed: JSON.stringify({ keyBindings: [{ keys: 'Shift+A', action: 'undo' }, { keys: 'Ctrl', action: 'x' }], version: 1 }),
  },
  {
    name: 'ctrl-only-in-action-name',
    seed: JSON.stringify({ keyBindings: [{ keys: 'KeyX', action: 'ctrlSomething' }, { keys: 'ctrl+x', action: 'undo' }], version: 1 }),
  },
  { name: 'invalid-json', seed: '{"a": 1,,}' },
  { name: 'json-array', seed: '[1,2]' },
  { name: 'json-null', seed: 'null' },
  { name: 'empty-file', seed: '' },
  {
    name: 'sets',
    ops: [
      { op: 'set', key: 'outSegTemplate', value: '{{name}}-{{segNum}}' },
      { op: 'set', key: 'outSegTemplate', value: undefined },
      { op: 'set', key: 'treatOutputFileModifiedTimeAsStart', value: null },
      { op: 'set', key: 'hideNotifications', value: 'all' },
      { op: 'set', key: 'hideNotifications', value: undefined },
      { op: 'set', key: 'unknownKey', value: { x: 5 } },
      { op: 'set', key: 'windowBounds', value: { x: 1, y: 2, width: 3, height: 4, isMaximized: true } },
      { op: 'set', key: 'recentCustomOutDirs', value: ['/a', '/b'] },
      { op: 'set', key: 'version', value: 3 },
      { op: 'reset', key: 'keyBindings' },
      { op: 'set', key: 'keyBindings', value: [{ keys: 'KeyQ', action: 'play' }, { keys: 'KeyQ', action: 'pause' }, { keys: 'KeyQ', action: 'renamedAction' }] },
      { op: 'set', key: 'cleanupChoices', value: { trashTmpFiles: true, askForCleanup: true, closeFile: true, cleanupAfterExport: true, trashSourceFile: true, trashProjectFile: false, deleteIfTrashFails: true } },
      { op: 'set', key: 'language', value: null },
      { op: 'set', key: 'theme', value: 'system' },
      { op: 'set', key: 'invertTimelineScroll', value: false },
      { op: 'set', key: 'waveformMode', value: 'waveform' },
    ],
  },
  {
    name: 'settings-json-valid',
    ops: [
      { op: 'settingsJson', json: '{playbackVolume: 0.5, language: null, windowBounds: {x: 1, y: 2, width: 3, height: 4, extra: true}, cleanupChoices: {trashTmpFiles: false, askForCleanup: true, closeFile: true, trashSourceFile: true}, hideNotifications: "all", waveformMode: "big-waveform", invertTimelineScroll: false, treatOutputFileModifiedTimeAsStart: false, outSegTemplate: "x"}' },
      { op: 'settingsJson', json: '{version: 3, lastAppVersion: "1.0.0", ffmpegHwaccel: "auto", theme: "system", videoFit: "none", reducedMotion: "never", keyBindings: [], recentCustomOutDirs: ["a", "b"], captureFrameQuality: 1e-3, keyboardSeekSpeed3: 0x10, mouseWheelZoomModifierKey: "meta", enableTransferTimestamps: false}' },
    ],
  },
  {
    name: 'settings-json-invalid-then-valid',
    ops: [
      { op: 'settingsJson', json: '{playbackVolume: "loud"}' },
      { op: 'settingsJson', json: '{unknownKey: 1}' },
      { op: 'settingsJson', json: 'not json' },
      { op: 'settingsJson', json: '{theme: "dark",}' },
      { op: 'settingsJson', json: '// comment\n{theme: "light", /* c */ outSegTemplate: \'x\',} ' },
      { op: 'settingsJson', json: '{keyBindings: [{keys: "ControlLeft+KeyZ", action: "undo"}, {keys: "ShiftLeft+KeyZ", action: "makeCursorTimeZero"}]}' },
    ],
  },
  {
    name: 'custom-config-dir-relative',
    customConfigDir: 'sub/dir',
    ops: [{ op: 'set', key: 'theme', value: 'light' }],
  },
  {
    name: 'second-init-rereads-file',
    ops: [{ op: 'set', key: 'theme', value: 'light' }, { op: 'init' }, { op: 'set', key: 'theme', value: 'system' }],
  },
  {
    name: 'migrate-after-settings-json',
    ops: [{ op: 'set', key: 'darkMode', value: true }, { op: 'set', key: 'enableTransferTimestamps', value: 'yes' }, { op: 'init' }],
  },
];

const realDateNow = Date.now;
let dateNow = 1700000000000;
Date.now = () => { const v = dateNow; dateNow += 1234; return v; };

const mkTempDir = () => mkdtempSync(path.join(tmpdir(), 'llc-config-'));
const setUserDataDir = (dir: string) => {
  fakes.app.getPath = (name: string) => {
    assert(name === 'userData');
    return dir;
  };
};

async function runStoreScenario(sc: StoreScenario) {
  const dir = mkTempDir();
  setUserDataDir(dir);
  fakes.logs.length = 0;
  let file = path.join(dir, 'config.json');
  if (sc.seed != null) writeFileSync(file, sc.seed);
  let initialized = false;
  const init = async () => {
    const customConfigDir = sc.customConfigDir == null ? undefined : path.join(dir, sc.customConfigDir);
    await configStore.init({ customConfigDir });
    initialized = true;
    file = configStore.getConfigPath();
  };
  await init(); // configStore.init always runs first; ops may init again (a second Store over the same file)
  for (const op of sc.ops ?? []) {
    if (op.op === 'init') await init();
    else if (op.op === 'set') (configStore.set as (k: string, v: unknown) => void)(op.key, op.value);
    else if (op.op === 'reset') configStore.reset(op.key as never);
    else if (op.op === 'settingsJson') {
      const settings = mainUtil.parseSettingsJson(op.json);
      if (settings.success) {
        Object.entries(settings.data).forEach(([key, value]) => (configStore.set as (k: string, v: unknown) => void)(key, value));
        fakes.logs.push({ level: 'info', message: 'applied settings', args: [] });
      } else {
        fakes.logs.push({ level: 'error', message: 'Invalid --settings-json, ignoring it', args: [z.prettifyError(settings.error)] });
      }
    }
  }
  assert(initialized);
  const strip = (s: string) => s.split(dir).join('<userData>');
  return {
    path: path.relative(dir, file).split(path.sep).join('/'),
    file: existsSync(file) ? readFileSync(file, 'utf8') : null,
    gets: configKeys.map((key) => [key, keepUndefined(configStore.get(key as never))]),
    logs: fakes.logs.map(formatLog).map(strip),
    backupFiles: readdirSync(path.dirname(file)).filter((f) => f.startsWith('config.json.backup')).map((f) => f.replace(/backup-v3\.70\.3-1-\d+$/, 'backup-v<appVersion>-1-<ts>')),
  };
}

const storeResults = [];
for (const sc of storeScenarios) storeResults.push({ ...sc, out: await runStoreScenario(sc) });

// Defaults incl. undefined-valued keys: `get` right after a fresh init on an empty dir.
setUserDataDir(mkTempDir());
await configStore.init({ customConfigDir: undefined });
const defaults = Object.fromEntries(configKeys.map((key) => [key, keepUndefined(configStore.get(key as never))]));
Date.now = realDateNow;

// ---- 2. parseSettingsJson on a matrix of strings ----
const settingsJsonInputs = [
  '{}', '', ' ', 'null', '[1,2]', '"str"', '5', 'true',
  '{playbackVolume: 0.5}', "{playbackVolume: '0.5'}", '{playbackVolume: true}', '{playbackVolume: null}', '{playbackVolume: []}', '{playbackVolume: {}}', '{playbackVolume: Infinity}', '{playbackVolume: -Infinity}', '{playbackVolume: NaN}', '{playbackVolume: 1e400}', '{playbackVolume: 0x10}', '{playbackVolume: .5}', '{playbackVolume: 1.}',
  '{unknown: 1}', '{unknown: 1, other: 2}', '{theme: "dark", unknown: 1, playbackVolume: "x", captureFormat: "gif", language: "sv", language2: null}',
  '{theme: "dark"}', "{theme: 'dark'}", '{theme: " DARK "}', '{theme: null}', '{theme: 1}', '{theme: ["dark"]}',
  '{language: null}', '{language: "en"}', '{language: "pt-BR"}', '{language: "sv"}', '{language: ""}', '{language: 5}',
  '{hideNotifications: "all"}', '{hideNotifications: "none"}', '{hideNotifications: null}', '{hideNotifications: 1}', '{hideOsNotifications: "all"}',
  '{outSegTemplate: "x"}', '{outSegTemplate: 5}', '{outSegTemplate: null}', '{mergedFileTemplate: "y", mergedFilesTemplate: "z", outFormatLocked: 1, customFfPath: null}',
  '{treatOutputFileModifiedTimeAsStart: true}', '{treatOutputFileModifiedTimeAsStart: false}', '{treatOutputFileModifiedTimeAsStart: null}', '{treatOutputFileModifiedTimeAsStart: "true"}',
  '{invertTimelineScroll: true}', '{invertTimelineScroll: null}', '{invertTimelineScroll: 1}', '{waveformMode: "big-waveform"}', '{waveformMode: "waveform"}', '{waveformMode: "huge"}', '{waveformMode: null}',
  '{windowBounds: {x: 1, y: 2, width: 3, height: 4}}', '{windowBounds: {x: 1, y: 2, width: 3, height: 4, isMaximized: "yes"}}', '{windowBounds: {x: 1, y: 2, width: 3}}', '{windowBounds: {x: 1, y: 2, width: 3, height: 4, isMaximized: false, extra: 1}}', '{windowBounds: null}', '{windowBounds: []}', '{windowBounds: 5}',
  '{cleanupChoices: {trashTmpFiles: false, askForCleanup: false, closeFile: false}}', '{cleanupChoices: {trashTmpFiles: false, askForCleanup: false, closeFile: false, cleanupAfterExport: true, trashSourceFile: true}}', '{cleanupChoices: {trashTmpFiles: 1, askForCleanup: true, closeFile: true}}', '{cleanupChoices: {trashTmpFiles: false, askForCleanup: true, closeFile: true, cleanupAfterExport: null}}', '{cleanupChoices: {}}', '{cleanupChoices: null}', '{cleanupChoices: "x"}', '{cleanupChoices: {trashTmpFiles: false, askForCleanup: true, closeFile: true, cleanupAfterExport: false}}',
  '{keyBindings: []}', '{keyBindings: [{keys: "KeyQ", action: "play"}]}', '{keyBindings: [{keys: "KeyQ", action: "renamedAction"}]}', '{keyBindings: [{keys: 5, action: "play"}]}', '{keyBindings: [{action: "play"}]}', '{keyBindings: [{keys: "KeyQ", action: "play", extra: 1}]}', '{keyBindings: [{keys: "KeyQ", action: "play"}, {keys: "ControlLeft+KeyZ", action: "undo"}]}', '{keyBindings: "KeyQ"}', '{keyBindings: [null]}', '{keyBindings: {}}', '{keyBindings: [{keys: "KeyQ", action: "play"}, {keys: 5, action: "nope"}]}',
  '{recentCustomOutDirs: ["a"]}', '{recentCustomOutDirs: []}', '{recentCustomOutDirs: "a"}', '{recentCustomOutDirs: [1]}', '{recentCustomOutDirs: [null, "a"]}',
  '{version: 2}', '{version: "2"}', '{version: 2.5}', '{version: -1}', '{lastAppVersion: "1.0"}', '{lastAppVersion: 1}',
  '{captureFormat: "jpeg"}', '{captureFormat: "png"}', '{captureFormat: "webp"}', '{captureFormat: "JPEG"}', '{captureFormat: 1}',
  '{timecodeFormat: "frameCount"}', '{timecodeFormat: "seconds"}', '{timecodeFormat: "timecodeWithFramesFraction"}', '{timecodeFormat: "timecodeWithDecimalFraction"}', '{timecodeFormat: "other"}',
  '{enableImportChapters: "always"}', '{enableImportChapters: "never"}', '{enableImportChapters: "ask"}', '{enableImportChapters: "sometimes"}',
  '{avoidNegativeTs: "make_zero"}', '{avoidNegativeTs: "auto"}', '{avoidNegativeTs: "make_non_negative"}', '{avoidNegativeTs: "disabled"}', '{avoidNegativeTs: "zero"}',
  '{preserveMetadata: "default"}', '{preserveMetadata: "nonglobal"}', '{preserveMetadata: "none"}', '{preserveMetadata: "global"}',
  '{mouseWheelZoomModifierKey: "ctrl"}', '{mouseWheelZoomModifierKey: "shift"}', '{mouseWheelZoomModifierKey: "alt"}', '{mouseWheelZoomModifierKey: "meta"}', '{mouseWheelZoomModifierKey: "super"}', '{mouseWheelFrameSeekModifierKey: "alt", mouseWheelKeyframeSeekModifierKey: "shift", segmentMouseModifierKey: "meta"}',
  '{captureFrameMethod: "videotag"}', '{captureFrameMethod: "ffmpeg"}', '{captureFrameMethod: "canvas"}', '{captureFrameFileNameFormat: "timestamp"}', '{captureFrameFileNameFormat: "index"}', '{captureFrameFileNameFormat: "idx"}',
  '{theme: "dark"}', '{theme: "light"}', '{theme: "system"}', '{theme: "blue"}', '{videoFit: "contain"}', '{videoFit: "scale-down"}', '{videoFit: "cover"}', '{videoFit: "fill"}', '{videoFit: "none"}', '{videoFit: "stretch"}',
  '{reducedMotion: "always"}', '{reducedMotion: "never"}', '{reducedMotion: "user"}', '{reducedMotion: "sometimes"}',
  '{ffmpegHwaccel: "none"}', '{ffmpegHwaccel: "auto"}', '{ffmpegHwaccel: "vdpau"}', '{ffmpegHwaccel: "dxva2"}', '{ffmpegHwaccel: "d3d11va"}', '{ffmpegHwaccel: "vaapi"}', '{ffmpegHwaccel: "qsv"}', '{ffmpegHwaccel: "videotoolbox"}', '{ffmpegHwaccel: "cuda"}',
  '{enableTransferTimestamps: true}', '{darkMode: true}', '{customOutDir: "/x"}',
  '{keyframeCut: true, autoMerge: false, autoDeleteMergedSegments: true, segmentsToChaptersOnly: false, enableSmartCut: true, invertCutSegments: true, autoExportExtraStreams: false, exportConfirmEnabled: false, askBeforeClose: true, enableAskForFileOpenAction: false, autoSaveProjectFile: false, ffmpegExperimental: true, preserveChapters: false, preserveMetadataOnMerge: true, preserveMovData: true, movFastStart: false, autoLoadTimecode: true, segmentsToChapters: true, simpleMode: false, treatInputFileModifiedTimeAsStart: false, safeOutputFileName: false, storeWindowBounds: false, enableAutoHtml5ify: false, storeProjectInWorkingDir: false, enableOverwriteOutput: false, enableNativeHevc: false, enableUpdateCheck: false, allowMultipleInstances: true, preferStrongColors: true, thumbnailsEnabled: true, keyframesEnabled: false, enableCustomOutDir: true}',
  '{wheelSensitivity: 0.1, waveformHeight: 50, keyboardSeekAccFactor: 1.1, keyboardNormalSeekSpeed: 2, keyboardSeekSpeed2: 20, keyboardSeekSpeed3: 120, captureFrameQuality: 0.5, outputFileNameMinZeroPadding: 2, cutFromAdjustmentFrames: 1, cutToAdjustmentFrames: -1}',
  // JSON5 features
  "{theme: 'dark', // comment\n}", '{theme: "dark", /* multi\n line */ }', '{ theme: "dark", playbackVolume: .5, wheelSensitivity: 1e3, version: 0x2 }', '{"theme": "dark","playbackVolume":0.5,}', '{unquoted: 1, theme: "dark"}', '{theme: "da\\u0072k"}', '{theme: "dark", outSegTemplate: "line\\\n break"}', '{theme: "dark", outSegTemplate: "tab\\tquote\\""}', "{'theme': 'dark'}", "{$theme: 'dark'}", '{theme: "dark", playbackVolume: +Infinity}', '{theme: "dark", playbackVolume: -0}',
  '{theme: "dark", playbackVolume: 1, theme: "light"}', '{theme: "dark", theme: "light", playbackVolume: 1}', '{1: "a", theme: "dark", 0: "b"}', '{theme: "dark", "playbackVolume": 1,}',
  '{enableTransferTimestamps: true, theme: "dark"}', '{a: {b: 1}, theme: "dark"}', '{π: 1, theme: "dark"}', '{theme: "dark", \u00e9: 1}', '{theme: "dark", \\u0061: 1}',
  // JSON5 syntax errors (recorded by json5Error)
  '', ' ', '{language: undefined}', '{theme:\n "dark"}', '{theme:"dark"} trailing', '{theme: "dark"} {playbackVolume: 1}', '{theme: "dark", playbackVolume: 1_000}', '{theme: "dark", playbackVolume: 0o7}', '{theme: "dark", /* unterminated', '{theme: "dark", outSegTemplate: "raw\nnewline"}', '{theme: "dark", outSegTemplate: "\\x1"}', '{theme: "dark", outSegTemplate: "\\u12"}', '{theme: "dark", outSegTemplate: "\\u{110000}"}', '{theme: "dark", outSegTemplate: "\\01"}', '{theme: "dark", playbackVolume: 01}', '{theme: "dark", playbackVolume: +}', '{theme: "dark", playbackVolume: -}', '{theme: "dark", playbackVolume: 1e}', '{theme: "dark", playbackVolume: 0x}', '{theme: "dark", playbackVolume: Infinity}', '{theme: "dark", playbackVolume: NaN}', '{theme: "dark", playbackVolume: 1e400}', '{theme: "dark",}', '{theme "dark"}', '{theme: "dark"', '[', ']', '}', '{theme: "dark",]', "'", '"', '{"theme": "dark",}', '{theme: "dark", playbackVolume: 1, /* x */ } extra',
];
const settingsJsonCases = settingsJsonInputs.map((input) => {
  let json5Error: string | undefined;
  try { JSON5.parse(input); } catch (err) { json5Error = (err as Error).message; }
  const r = mainUtil.parseSettingsJson(input);
  return { input, json5Error, success: r.success, data: r.success ? withoutUndefined(r.data) : undefined, error: r.success ? undefined : z.prettifyError(r.error) };
});

// ---- 3. Schema checks on complete objects ----
const configParseCases = settingsJsonInputs.map((s) => { try { return JSON5.parse(s); } catch { return undefined; } }).filter((v) => v !== undefined && typeof v === 'object' && v !== null)
  .map((input) => {
    const r = configSchema.partial().safeParse(input);
    return { input, success: r.success, error: r.success ? undefined : z.prettifyError(r.error) };
  });
const keyBindingCases = [
  { keys: 'KeyQ', action: 'play' }, { keys: 'KeyQ', action: 'renamed' }, { keys: 5, action: 'play' }, { keys: 'KeyQ' }, { keys: 'KeyQ', action: 'play', extra: 1 }, { keys: 'KeyQ', action: 'export', other: { a: 1 } }, 'x', null, [], { keys: null, action: 'play' }, { keys: 'KeyQ', action: null }, { keys: 'KeyQ', action: 5 }, { keys: '', action: 'play' }, { keys: 'a+b', action: 'play' },
].map((input) => {
  const r = keyBindingSchema.safeParse(input);
  return { input, success: r.success, data: r.success ? r.data : undefined, error: r.success ? undefined : z.prettifyError(r.error) };
});
const openFilesArgsCases = [['a.mp4'], ['a.mp4', 5], [], [['a.mp4', 'b.mp4']], [['a.mp4'], 'extra'], 'a.mp4', null, [5], [null], [[]]].map((input) => {
  const r = openFilesActionArgsSchema.safeParse(input);
  return { input, success: r.success, data: r.success ? r.data : undefined };
});
const keyboardActions = keyboardActionSchema.options;

// ---- 4. yargs-parser argv matrix (same options as parseCliArgs in src/main/index.ts) ----
const yargsOptions = { boolean: ['disable-networking'], string: ['settings-json', 'config-dir', 'lossy-mode', 'keyboard-action'] };
const argvMatrix: string[][] = [
  [], ['file.mp4'], ['/abs/file.mp4', 'rel dir/file.mp4', 'ünï.mp4'],
  ['--http-api'], ['--http-api', '8081'], ['--http-api=8081'], ['--http-api=abc'], ['--http-api', '-5'], ['--http-api=-5'], ['--http-api', 'file.mp4'], ['--http-api', '--disable-networking'],
  ['--no-http-api'], ['--no-http-api', '8081'], ['--http-api', '8081.5'], ['--http-api', '1e3'], ['--http-api=0x10'], ['--http-api', '0080'], ['--http-api', '8081abc'], ['--http-api', '900000000000000000000'], ['--http-api', '1e400'], ['--http-api', '.5'], ['--http-api', '5.'], ['--http-api', '+5'], ['--http-api', '1E3'], ['--http-api', '1e+3'], ['--http-api', '-0'], ['--http-api', '0.5.1'], ['--http-api', '1.7976931348623157e308'], ['--http-api', '5e-324'], ['--http-api', '1e-400'], ['--http-api', '0x1F'], ['--http-api', '0x'], ['--http-api="8081"'], ['--http-api=', '1'], ['--http-api', 'a', '--http-api', 'b'], ['--http-api', '1', '--http-api', '1'], ['--http-api=1', '--http-api'],
  ['--disable-networking'], ['--no-disable-networking'], ['--disable-networking=false'], ['--disable-networking=false', 'f'], ['--disable-networking=falsef'], ['--disable-networking=true'], ['--disable-networking=x'], ['--disable-networking', 'true'], ['--disable-networking', 'false'], ['--disable-networking', 'TRUE'], ['--disable-networking', '--foo'], ['--disable-networking', '-'], ['--disable-networking', ''], ['--disable-networking=', 'x'], ['--no-disable-networking=true'], ['--no-disable-networking=x', 'y'], ['--no-disable-networking', '--no-disable-networking'], ['--disable-networking', '--no-disable-networking'], ['--no-disable-networking', '--disable-networking', 'x'], ['--disable-networking', '--disable-networking'], ['--disable-networking', '1', '--disable-networking', '1'],
  ['--settings-json', '{a:1}'], ['--settings-json={"a":1,"b":2}', 'x.mp4'], ['--settingsJson=1', 'y'], ['--settings-json', '123', 'z'], ['--settings-json', 'a+b'], ['--settings-json', '-'], ['--settings-json', '--'], ['--settings-json', '-x'], ['--settings-json', '--foo'], ['--settings-json', ' --foo'], ['--settings-json', 'a', '--settings-json', 'b'], ['--settings-json=x', '--settings-json=y'], ['--settings-json', 'x', '--no-settings-json', 'y'], ['--settings-json', 'a', '--config-dir', 'b', '--settings-json', 'c'], ['--settings-json="{a:1}"'], ["--settings-json='{a:1}'"], ['--settings-json=""', 'x'], ['--settings-json="'], ["--settings-json='"], ['--settings-json', '1', '--settings-json', '1'], ['--settings-json', 'x', '--settings-json'], ['--settings-json', 'x', '--settingsJson', 'y'], ['--settingsJson', 'x', '--settings-json', 'y'],
  ['--config-dir', '/tmp'], ['--config-dir=/x/y', '--config-dir', 'z'], ['--lossy-mode', '{videoEncoder:"libx264"}'], ['--locales-path', '/x'], ['--locales-path='], ['--config-dir', '-5'], ['--config-dir', '1', '--config-dir', '1'],
  ['--keyboard-action', 'export', '{"a":1}', '[1,2]'], ['--keyboard-action=goToTimecodeDirect', '{"time":"12.23"}'], ['--keyboard-action', 'openFiles', '["a.mp4"]'], ['--keyboardAction', 'x'], ['--Keyboard-Action', 'x'], ['--keyboard_action', 'x'], ['--keyboard-action-', 'x'], ['--keyboard--action', 'x'], ['--keyboardAction=1'], ['--KEYBOARD-ACTION=1'], ['--no-keyboard-action'], ['--keyboard-action', ''], ['--keyboard-action', '12'], ['--http-api', '-5', '--keyboard-action', 'x'], ['--KEYBOARD-ACTION', 'x', '--keyboard-action', 'y'], ['--keyboard-action', 'export', '--keyboard-action', 'pause', 'a', 'b'],
  ['--', '--foo', 'a'], ['a', '--', 'b'], ['--', 'a', '--', 'b'], ['a', '--', '--', 'b'], ['--foo', '--', '1'], ['--foo=', '--', '1'], ['-x', '--', '5'], ['--', '-5'], ['--'], ['--', ''], ['-', '--', '-'], ['--disable-networking', '--', '--disable-networking'],
  ['-5'], ['5'], ['1.5'], ['0x10'], ['1e3'], ['-0'], ['-1.5'], ['5abc'], ['-0.0'], ['-.5'], ['-.'], ['-1e5'], ['-0x10'], ['- 5'], ['-5', '-5'], ['5', '5'], ['-5', '--', '-5'], ['-5', '-5abc'], ['１２'], ['1,5'], [''], ['a', ''], ['  '], ['-0.5', '0.5', '.5', '5.', '+5', '0b11', '1__0', '0o7', '1e', '1e+', '0x1p3', 'NaN', 'Infinity', '-Infinity', 'true', 'null', 'undefined'], ['-5.'], ['-.5abc'], ['-5.', '-.'], ['-0.5e2'], ['-5e-2'], ['-0x10'], ['- 5'], ['-5 '], [' -5'], ['-.5.5'], ['-1.2.3'],
  ['--foo', '5'], ['--foo', 'bar', '5'], ['--foo', '--bar'], ['--foo=1', '--foo=2'], ['--foo', 'a', '--foo', 'b'], ['--foo', 'a', 'b'], ['--foo', 'a', '--foo'], ['--no-foo', '--foo'], ['--foo', '--no-foo'], ['--foo', '1', '--foo', '1'], ['--foo=1', '--foo=1'], ['--foo', 'a', '--foo', '1'], ['--foo', '1', '--foo', 'a'], ['--foo', '2', '--foo', '2'], ['--foo', '2', '--foo', '1'], ['--foo', '1', '--foo', '1', '--foo', '1'], ['--foo', '01', '--foo', '1'], ['--foo', '0x1', '--foo', '0x1'], ['--foo', '1.0', '--foo', '1.0'], ['--foo', '1e400'], ['--foo', '99999999999999999999'], ['--foo', '1e-400'], ['--foo', '5e-324'], ['--foo', '2.2250738585072014e-308'], ['--foo', '1.7976931348623157e308'], ['--foo', '0x1', '--foo', 'x', '--foo', '0x1'], ['--foo', 'true', '--foo', '1'], ['--foo', 'true', '--foo', 'true'], ['--foo', '1', '--foo', 'true'], ['--foo', '1', '--foo', '[object Object]'], ['--foo', '1', '--foo', 'a', '--foo', '1'], ['--foo', '1', '--foo', 'a,b', '--foo', '1'],
  ['--no-splash'], ['--no-splash', '--no-splash'], ['--FOO=1'], ['--foo=', 'x'], ['--foo', '='], ['--foo', 'true'], ['--foo', 'null'], ['--foo', 'NaN'], ['--foo', 'Infinity'], ['--a', '--b', 'c'], ['--a.b=1'], ['--a.b', '2'], ['--a.b', '-5'], ['--a.b', '--x'], ['--a.b=5', '-a.b=6'], ['--a-b.c=1', '--a-b', 'd', '--a-b.e=2'], ['--a.b', 'c', '--a', 'd'], ['--a', 'd', '--a.b', 'c'], ['--a', 'd', '--a.b='], ['--x.y', 'z', '--x', 'w'], ['--a.b.c', 'd'], ['--a.b.c='], ['--_.x=1'], ['--_', 'y'], ['--__', 'y'], ['--__proto__', 'x'], ['--constructor.x=1'], ['--foo=', 'x', '--foo=', 'y'], ['--a.b=1', '--a.b=2'], ['--a.b=1', '--a.b', 'c', '--a.b=2'], ['--a.b=1', '--a.c', 'x', '--a.b', 'y'], ['--a.b=1', '--a.b.c', 'x'], ['--a=1', '--a.b', 'c'], ['--a=1', '--a.b', 'c', '--a', 'd'], ['--a.b', 'c', '--a', 'd', '--a.b', 'e'], ['--a.b.c', 'd', '--a.b', 'e', '--a.b.c.d', 'f'], ['--a-b', '1', '--aB', '2'], ['--aB', '2', '--a-b', '1'], ['--a.b=1', '--a-b.c', '2', '--aB', '3'], ['--a.b.c=1', '--a-b', '2'], ['--a-b.c.d=1', '--a-b.c', '2', '--a-b', '3'], ['--a.b.c=1', '--a.b', 'c', '--a-b.c', '2'],
  ['---foo'], ['----'], ['---=1'], ['----foo=1'], ['---foo=1'], ['-----'], ['---', 'x'], ['--=1'], ['--=', '1'], ['--=', 'x'], ['--=1', '--=2'], ['--=a', '--=b'], ['--=', '1', '--=', '2'], ['----foo', 'bar'], ['---foo=1', '---foo=2'], ['-----foo=1'],
  ['-x'], ['-x', 'y'], ['-xy'], ['-x5'], ['-x5.5'], ['-x-5'], ['-x=5'], ['-x=5', '-y', 'z'], ['-x', '-'], ['-x', '5'], ['-x', '-5'], ['-xyz=1'], ['-x1', 'y'], ['-x='], ['-xy='], ['-x=y=z'], ['-abc=5'], ['-a.b.c=5'], ['-a.b', '5'], ['-a.b', '-5'], ['-a.b', '--x'], ['-a.b=5', '-a.b=6'], ['-x', 'y', '-x', 'z'], ['-x', 'y', '-x'], ['-x=', '-x='], ['-x=1', '-x=1'], ['-x1', '-x1'], ['-x=', '--'], ['-x', '--', '5'], ['-x', '', ''], ['-x', '5', '-y'], ['-xy=5'], ['-x=', '5'], ['-x=', '-5'], ['-x=y', '5'], ['-x5', 'y'], ['-xyz', '5'], ['-x', '--', '--'], ['-abc-'], ['-a-b'], ['-ab-', 'c'], ['-a', '-', 'b'], ['-x-', '5'], ['-x-', '-5'], ['-x--'], ['-x=--'], ['-x-=5'], ['-x-', '-x-'], ['-x5', '-x5'], ['-x=5', '-x=5'], ['-x1y2'], ['-x1', 'y', '-x1'], ['-x=', '-y=', 'z'], ['-x.y=1'], ['-x.y', 'z'], ['-x.y', '--'], ['-x.y', '-5'], ['-x.y=5', '-x.y=6'], ['-x1', '-x1', '-x1'], ['-x.y.z=1'], ['-x=5', '-x=', '-x'], ['-x5', '-x5.5', '-x-5'], ['-x-5.5'], ['-x5-'], ['-x=5-'], ['-xa=5'], ['-xa', '5'], ['-xa5'], ['-xa-', '5'], ['-x"', 'y'], ["-x'", 'y'], ['-x%', '5'], ['-x ', '5'], ['-x+', '5'], ['-x.', '5'], ['-x:', '5'], ['-x=', '5', '-y=', '6'], ['-x=', '-5'], ['-x=', 'x', '-y=', 'y'], ['-x=', '='], ['-x=='], ['-x=a=b'], ['-x=1', '-y=2', '-z=3'], ['-x', '1', '-y', '2'],
];
const yargsCases = argvMatrix.map((argv) => {
  const parsed = yargsParser(argv, yargsOptions) as Record<string, unknown> & { _: (string | number)[] };
  // Derivations exactly as used by src/main/index.ts
  const httpApi = parsed['httpApi'];
  const derived = {
    files: parsed._.map(String),
    httpApiPort: httpApi == null ? null : typeof httpApi === 'number' ? httpApi : 8080,
    settingsJson: parsed['settingsJson'] ?? null,
    keyboardAction: parsed['keyboardAction'] || null,
    disableNetworking: Boolean(parsed['disableNetworking']),
    configDir: parsed['configDir'] ?? null,
    localesPath: parsed['localesPath'] ?? null,
    lossyModeRaw: parsed['lossyMode'] ?? null,
  };
  return { argv, parsed: withoutUndefined(parsed), derived: withoutUndefined(derived) };
});

// ---- 5. --keyboard-action argument parsing, file arg resolution, --lossy-mode ----
const lossyModeSchema = z.object({ videoEncoder: z.union([z.literal('libx264'), z.literal('libx265'), z.literal('libsvtav1')]) });
const lossyModeCases = ['{videoEncoder:"libx264"}', '{"videoEncoder":"libx265"}', "{videoEncoder:'libsvtav1'}", '{videoEncoder:"x264"}', '{}', '{videoEncoder:"libx264", extra: 1}', 'null', '[1]', 'nope', '', '{videoEncoder: undefined}'].map((input) => {
  try {
    const r = lossyModeSchema.safeParse(JSON5.parse(input));
    return { input, ok: r.success, value: r.success ? r.data : undefined };
  } catch (err) {
    return { input, ok: false, value: undefined, json5Error: (err as Error).message };
  }
});
const cliKeyboardArgsCases: { action: string, rawArgs: unknown[], cwd: string }[] = [
  { action: 'goToTimecodeDirect', rawArgs: ['{"time":"12.23"}'], cwd: '/w' },
  { action: 'goToTimecodeDirect', rawArgs: ["{time: '12.23'}"], cwd: '/w' },
  { action: 'openFiles', rawArgs: ['["a.mp4","b.mp4"]'], cwd: '/w' },
  { action: 'openFiles', rawArgs: [['/abs/a.mp4', 'rel/b.mp4', './c.mp4', '../d.mp4', 'e.mp4/', 'f.mp4/.', '', 'g h.mp4', 'ünï.mp4', 'C:\\x.mp4', '/x/../y//z.mp4']], cwd: '/w' },
  { action: 'openFiles', rawArgs: ['["a.mp4"]', 'extra'], cwd: '/w' },
  { action: 'openFiles', rawArgs: ['[1]'], cwd: '/w' },
  { action: 'openFiles', rawArgs: [5, 12, 1.5, 8081], cwd: '/w' },
  { action: 'openFiles', rawArgs: ['["a.mp4"]'], cwd: '/w' },
  { action: 'openFiles', rawArgs: ['["/abs/a.mp4", "rel/b.mp4", "../d.mp4", "e.mp4/", ""]'], cwd: '/w/sub' },
  { action: 'openFiles', rawArgs: ['["a.mp4", "a.mp4"]'], cwd: '/w' },
  ...['{"a":1}', '[1,2]', 'null', 'true', '5', '"str"', '{a: {b: [1,2]}}', '.5', '0x10', '1e3', '-0', '1e400', '{a:1,}', "{'a': 1,}", '// c\n{"a": 1}', '{a: 1} // c', String.raw`{"a": "x\nyé\x41\ud83d\ude00\'\"\\\t\b\f\v\0\n\r"}`, String.raw`{a: "line\
 continuation"}`, '{a: "raw\r\nnewline"}', '5abc', '', 'nope', '{bad', '[1,]', '{,}', '{a:}', '{}{}', 'undefined', 'NaN', 'Infinity', '-Infinity', '+Infinity', '.5', '5.', '.5e2', '0.5.1', '01', '0x1F', '0X1f', '0x', '1e', '1e+', '1_0', "'single'", '"double"', '["a",,]', '{a: "\\0"}', '{a: "\\u00e9"}', '{a: "\\x4"}', '{a: "\\u12"}', '{a: "\\u{110000}"}', '{a: "\\01"}', '{a: "\\ud800\\udc00"}'].map((raw) => ({ action: 'export', rawArgs: [raw], cwd: '/w' })),
  { action: 'export', rawArgs: ['{"a":1}', '[1,2]', 'null', 'true', '5'], cwd: '/w' },
  { action: 'export', rawArgs: ['{"a":1}', '{bad', '{"b":2}'], cwd: '/w' },
  { action: 'openFiles', rawArgs: ['["a.mp4"]', 'nope'], cwd: '/w' },
  { action: 'export', rawArgs: [], cwd: '/w' },
  { action: 'openFiles', rawArgs: ['["a.mp4"]', '["b.mp4"]'], cwd: '/w' },
  { action: 'openFiles', rawArgs: ['[]'], cwd: '/w' },
  { action: 'openFiles', rawArgs: ['[["a.mp4"]]'], cwd: '/w' },
  { action: 'openFiles', rawArgs: ['[["a.mp4"]]'], cwd: '/w' },
];
const cliKeyboardArgsResults = cliKeyboardArgsCases.map((c) => {
  try {
    return { ...c, ok: true, result: mainUtil.parseCliKeyboardActionArgs(c.action, c.rawArgs, c.cwd) };
  } catch (err) {
    return { ...c, ok: false, error: (err as Error).message };
  }
});
const resolveCliFileArgsCases = [
  { args: ['/abs/a.mp4', 'rel/b.mp4'], cwd: '/w' },
  { args: ['./c.mp4', '../d.mp4', 'e.mp4/', 'f.mp4/.', 'g.mp4/..', '', 'g h.mp4', 'ünï.mp4', 'C:\\x.mp4', '\\\\srv\\x', '/x/../y//z.mp4', '/..', '../..', '.', '..', 'a//b', 'a/./b/../c', '/'], cwd: '/w/sub' },
  { args: [], cwd: '/w' },
  { args: ['-5', 'a+b'], cwd: '/w' },
].map((c) => ({ ...c, result: mainUtil.resolveCliFileArgs(c.args, c.cwd) }));

// ---- 6. HTTP API: isRequestAllowed ----
const isRequestAllowedCases: { host?: string, origin?: string, port: number }[] = [];
for (const port of [8080, 80, 1, 65536]) {
  for (const host of [undefined, '', '127.0.0.1', '127.0.0.1:8080', '127.0.0.1:80', '127.0.0.1:8081', 'localhost', 'localhost:8080', 'LOCALHOST:8080', 'LocalHost:80', '[::1]', '[::1]:8080', '[::1]:80', '::1', '[::1]:8081', '127.0.0.1:8080 ', ' 127.0.0.1:8080', '127.0.0.1:08080', '0.0.0.0:8080', 'example.com', 'example.com:8080', 'evil.com:80', '127.0.0.1:8080,127.0.0.1', '[::1]:8080', '[0:0:0:0:0:0:0:1]:8080', 'localhost:8080:8080', '127.0.0.1:', ':8080', '127.0.0.1:8080\r\nx', '127.000.000.001:8080', '[::1]:080', '[::1]:8080', 'LOCALHOST:80', 'localhost:1', 'LOCALHOST:1']) {
    for (const origin of [undefined, '', 'null', 'http://localhost:8080', 'https://evil.com']) {
      isRequestAllowedCases.push({ host, origin, port });
    }
  }
}
const isRequestAllowedResults = isRequestAllowedCases.map((c) => ({ ...c, allowed: isRequestAllowed(c as never) }));

// ---- 7. HTTP API: live express app on a random port ----
type HttpReq = { method: string, path: string, headers?: Record<string, string>, body?: string };
const json = 'application/json';
const httpReqs: HttpReq[] = [
  { method: 'GET', path: '/' },
  { method: 'GET', path: '/', headers: { Origin: 'https://evil.com' } },
  { method: 'GET', path: '/', headers: { Origin: 'null' } },
  { method: 'GET', path: '/', headers: { Origin: '' } },
  { method: 'GET', path: '/', headers: { Host: 'evil.com' } },
  { method: 'GET', path: '/', headers: { Host: 'localhost' } },
  { method: 'GET', path: '/', headers: { Host: '[::1]' } },
  { method: 'GET', path: '/', headers: { Host: '127.0.0.1:80' } },
  { method: 'GET', path: '/', headers: { Host: '127.0.0.1:80', Origin: 'https://x.com' } },
  { method: 'GET', path: '/?x=1' },
  { method: 'GET', path: '/api' },
  { method: 'GET', path: '/api/' },
  { method: 'GET', path: '/api/action/export' },
  { method: 'GET', path: '/nope' },
  { method: 'POST', path: '/' },
  { method: 'POST', path: '/api/action/export' },
  { method: 'POST', path: '/api/action/export', headers: { 'Content-Type': json }, body: '{"a":1}' },
  { method: 'POST', path: '/api/action/goToTimecodeDirect', headers: { 'Content-Type': json }, body: '{"time":"09:11"}' },
  { method: 'POST', path: '/api/action/openFiles', headers: { 'Content-Type': json }, body: '["/path/to/file.mp4"]' },
  { method: 'POST', path: '/api/action/export', headers: { 'Content-Type': json }, body: 'null' },
  { method: 'POST', path: '/api/action/export', headers: { 'Content-Type': json }, body: '' },
  { method: 'POST', path: '/api/action/export', headers: { 'Content-Type': json }, body: '{bad json' },
  { method: 'POST', path: '/api/action/export', headers: { 'Content-Type': json }, body: '[1,2,"a",true,null,{"b":1}]' },
  { method: 'POST', path: '/api/action/export', headers: { 'Content-Type': 'text/plain' }, body: '{"a":1}' },
  { method: 'POST', path: '/api/action/export', headers: { 'Content-Type': 'application/x-www-form-urlencoded' }, body: 'a=1' },
  { method: 'POST', path: '/api/action/export', headers: { 'Content-Type': json }, body: '   ' },
  { method: 'POST', path: '/api/action/export', headers: { 'Content-Type': json }, body: '  \n\t {"a":1}  ' },
  { method: 'POST', path: '/api/action/export', headers: { 'Content-Type': 'application/vnd.api+json' }, body: '{"a":1}' },
  { method: 'POST', path: '/api/action/export', headers: { 'Content-Type': 'APPLICATION/JSON' }, body: '{"a":1}' },
  { method: 'POST', path: '/api/action/export', headers: { 'Content-Type': 'application/json; charset=utf-8' }, body: '{"a":"é"}' },
  { method: 'POST', path: '/api/action/export', headers: { 'Content-Type': 'application/json; charset=UTF-8' }, body: '{"a":"é"}' },
  { method: 'POST', path: '/api/action/export', headers: { 'Content-Type': 'application/json; charset=iso-8859-1' }, body: '{"a":1}' },
  { method: 'POST', path: '/api/action/export', headers: { 'Content-Type': 'application/json; charset=' }, body: '{"a":1}' },
  { method: 'POST', path: '/api/action/export', headers: { 'Content-Type': 'application/json; boundary=x' }, body: '{"a":1}' },
  { method: 'POST', path: '/api/action/export', headers: { 'Content-Type': ' application/json ' }, body: '{"a":1}' },
  { method: 'POST', path: '/api/action/export', headers: { 'Content-Type': 'application/hal+json' }, body: '{"a":1}' },
  { method: 'POST', path: '/api/action/export', headers: { 'Content-Type': 'text/json' }, body: '{"a":1}' },
  { method: 'POST', path: '/api/action/export', headers: { 'Content-Type': 'application/json', 'Content-Encoding': 'identity' }, body: '{"a":1}' },
  { method: 'POST', path: '/api/action/export', headers: { 'Content-Type': 'application/json', 'Content-Encoding': 'unknown' }, body: '{"a":1}' },
  { method: 'POST', path: '/api/action/importEdlFile', headers: { 'Content-Type': json }, body: '"csv"' },
  { method: 'POST', path: '/api/action/export', headers: { 'Content-Type': json, Origin: 'https://evil.com' }, body: '{"a":1}' },
  { method: 'POST', path: '/api/action/export', headers: { 'Content-Type': json, Host: 'evil.com:1234' }, body: '{"a":1}' },
  { method: 'POST', path: '/api/action/export', headers: { 'Content-Type': json, Host: 'localhost:80' }, body: '{"a":1}' },
  { method: 'POST', path: '/api/action/export', headers: { 'Content-Type': json, Host: '127.0.0.1' }, body: '{"a":1}' },
  { method: 'POST', path: '/api/action/export', headers: { 'Content-Type': json, Host: 'LOCALHOST:80' }, body: '{"a":1}' },
  { method: 'POST', path: '/api/action/export', headers: { 'Content-Type': json, Host: '[::1]:80' }, body: '{"a":1}' },
  { method: 'POST', path: '/api/action/export', headers: { 'Content-Type': json, Host: '[::1]' }, body: '{"a":1}' },
  { method: 'POST', path: '/api/action/export', headers: { 'Content-Type': json, Host: 'localhost' }, body: '{"a":1}' },
  { method: 'POST', path: '/api/action/export', headers: { 'Content-Type': json, Host: 'localhost:' }, body: '{"a":1}' },
  { method: 'PUT', path: '/api/action/export', headers: { 'Content-Type': json }, body: '{"a":1}' },
  { method: 'DELETE', path: '/api/action/export' },
  { method: 'PATCH', path: '/api/await-event/export-start' },
  { method: 'POST', path: '/api/action/' },
  { method: 'POST', path: '/api/action/a/b', headers: { 'Content-Type': json }, body: '{"a":1}' },
  { method: 'POST', path: '/api/action/a%2Fb', headers: { 'Content-Type': json }, body: '{"a":1}' },
  { method: 'POST', path: '/api/action/español', headers: { 'Content-Type': json }, body: '{"a":1}' },
  { method: 'POST', path: '/api/action/%E2%9C%93', headers: { 'Content-Type': json }, body: '{"a":1}' },
  { method: 'POST', path: '/api/action/with%20space', headers: { 'Content-Type': json }, body: '{"a":1}' },
  { method: 'POST', path: '/api/action/a+b', headers: { 'Content-Type': json }, body: '{"a":1}' },
  { method: 'POST', path: '/api/action/a%2Bb', headers: { 'Content-Type': json }, body: '{"a":1}' },
  { method: 'POST', path: '/api/action/a%00b', headers: { 'Content-Type': json }, body: '{"a":1}' },
  { method: 'POST', path: '/api/action/a%zz', headers: { 'Content-Type': json }, body: '{"a":1}' },
  { method: 'POST', path: '/api/action/%', headers: { 'Content-Type': json }, body: '{"a":1}' },
  { method: 'POST', path: '/api/action/export?x=1&y=%202', headers: { 'Content-Type': json }, body: '{"a":1}' },
  { method: 'POST', path: '/api/action/export/', headers: { 'Content-Type': json }, body: '{"a":1}' },
  { method: 'POST', path: '/api/action/export//', headers: { 'Content-Type': json }, body: '{"a":1}' },
  { method: 'POST', path: '/API/action/export', headers: { 'Content-Type': json }, body: '{"a":1}' },
  { method: 'POST', path: '/Api/Action/Export', headers: { 'Content-Type': json }, body: '{"a":1}' },
  { method: 'POST', path: '/api//action/export', headers: { 'Content-Type': json }, body: '{"a":1}' },
  { method: 'POST', path: '//api/action/export', headers: { 'Content-Type': json }, body: '{"a":1}' },
  { method: 'POST', path: '/api/action//export', headers: { 'Content-Type': json }, body: '{"a":1}' },
  { method: 'POST', path: '/api/action/./export', headers: { 'Content-Type': json }, body: '{"a":1}' },
  { method: 'POST', path: '/api/action/export', headers: { 'Content-Type': json, Host: '127.0.0.1:80' }, body: '{"a":1}' },
  { method: 'POST', path: '/api/action/export', headers: { 'Content-Type': `${json}, text/plain` }, body: '{"a":1}' },
  { method: 'POST', path: '/api/action/export', headers: { 'Content-Type': 'text/plain, application/json' }, body: '{"a":1}' },
  { method: 'POST', path: '/api/action/export', headers: { 'Content-Type': 'application/json; charset=utf-8; foo=bar' }, body: '{"a":1}' },
  { method: 'POST', path: '/api/action/export', headers: { 'Content-Type': 'application/json x' }, body: '{"a":1}' },
  { method: 'POST', path: '/api/action/export', headers: { 'Content-Type': 'application/x-json' }, body: '{"a":1}' },
  { method: 'POST', path: '/api/action/export', headers: { 'Content-Type': `${json.slice(0, 15)}` }, body: '{"a":1}' },
  { method: 'POST', path: '/api/await-event/export-start' },
  { method: 'POST', path: '/api/await-event/export-complete', headers: { 'Content-Type': json }, body: 'ignored' },
  { method: 'POST', path: '/api/await-event/unknown', headers: { 'Content-Type': json }, body: 'ignored' },
  { method: 'POST', path: '/api/await-event/export-start', headers: { Origin: 'https://evil.com' } },
  { method: 'POST', path: '/api/await-event/export-start', headers: { 'Content-Type': json }, body: '{bad' },
  { method: 'POST', path: '/api/await-event/export start' },
  { method: 'POST', path: '/api/await-event/' },
  { method: 'POST', path: '/api/await-event/a/b' },
  { method: 'HEAD', path: '/' },
  { method: 'HEAD', path: '/api/action/export' },
  { method: 'OPTIONS', path: '/' },
  { method: 'OPTIONS', path: '/api/action/export' },
  { method: 'OPTIONS', path: '/nope' },
];
type HttpCall = { status?: number, contentType: string | null, text: string, headers: Record<string, string>, fetchError?: string };
/** Raw HTTP/1.1 request over a TCP socket, so `Host` and unescaped path characters can be sent exactly. */
function httpCall(port: number, req: HttpReq): Promise<HttpCall> {
  const { promise, resolve, reject } = Promise.withResolvers<HttpCall>();
  const socket = net.connect({ host: '127.0.0.1', port });
  const chunks: Buffer[] = [];
  socket.on('connect', () => {
    const headers = { Host: `127.0.0.1:${port}`, Connection: 'close', ...req.headers };
    const lines = [`${req.method} ${req.path} HTTP/1.1`, ...Object.entries(headers).map(([k, v]) => `${k}: ${v}`)];
    const body = req.body ?? '';
    if (req.body != null) lines.push(`Content-Length: ${Buffer.byteLength(body)}`);
    socket.write(`${lines.join('\r\n')}\r\n\r\n${body}`);
  });
  socket.on('data', (c: Buffer) => { chunks.push(c); });
  socket.on('end', () => {
    const raw = Buffer.concat(chunks).toString('utf8');
    const sep = raw.indexOf('\r\n\r\n');
    const head = raw.slice(0, sep);
    const bodyText = raw.slice(sep + 4);
    const [statusLine, ...headerLines] = head.split('\r\n');
    const status = Number(statusLine.split(' ')[1]);
    const headers = Object.fromEntries(headerLines.map((l) => { const i = l.indexOf(':'); return [l.slice(0, i).toLowerCase(), l.slice(i + 1).trim()]; }));
    resolve({ status, contentType: headers['content-type'] ?? null, text: bodyText, headers });
  });
  socket.on('error', reject);
  return promise;
}
const httpResults: unknown[] = [];
{
  const actionCalls: unknown[] = [];
  const awaitCalls: { eventName: string, aborted: boolean }[] = [];
  const port = 18000 + Math.floor(Math.random() * 20000);
  const { startHttpServer } = startHttpServerFactory({
    port,
    onKeyboardAction: async (action: string, args: unknown[]) => { actionCalls.push([action, args]); },
    onAwaitAppEvent: async (eventName: string, signal: AbortSignal) => {
      const rec = { eventName, aborted: false };
      awaitCalls.push(rec);
      signal.addEventListener('abort', () => { rec.aborted = true; });
      await new Promise((r) => { setTimeout(r, 10); });
      if (signal.aborted) throw new Error('Aborted');
      return eventName === 'export-complete' ? { eventName: 'export-complete', paths: ['/a.mp4', '/b.mp4'] } : { eventName: 'export-start', path: '/src.mp4' };
    },
  });
  await startHttpServer();
  for (const req of httpReqs) {
    const res = await httpCall(port, req);
    let json: unknown;
    try { json = JSON.parse(res.text); } catch { /* not json */ }
    const htmlError = (res.contentType ?? '').startsWith('text/html') && res.status != null && res.status >= 400;
    httpResults.push({ req, port, ...res, json, text: htmlError ? null : res.text, htmlError, actionCalls: actionCalls.splice(0), awaitCalls: awaitCalls.splice(0) });
  }
  // client disconnects while waiting for an event: the waiter is aborted and never resolves
  const sock = net.connect({ host: '127.0.0.1', port });
  sock.on('connect', () => { sock.write(`POST /api/await-event/export-complete HTTP/1.1\r\nHost: 127.0.0.1:${port}\r\n\r\n`); });
  sock.on('error', () => undefined);
  await new Promise((res) => { setTimeout(res, 30); });
  sock.destroy();
  await new Promise((res) => { setTimeout(res, 30); });
  httpResults.push({ req: { method: 'POST', path: '/api/await-event/export-complete (client disconnects)' }, port, awaitCalls: awaitCalls.splice(0), actionCalls: actionCalls.splice(0) });
}

// ---- 8. Languages and links ----
const mapLangInputs = ['de-AT', 'de-CH', 'de-DE', 'de-LI', 'es-419', 'es-AR', 'es-ES', 'fr-CA', 'fr-FR', 'nb', 'no', 'zh', 'zh-CN', 'zh-TW', 'zh-HK', 'pt-BR', 'pt-PT', 'it-CH', 'it-IT', 'en', 'en-US', 'en-GB-oxendict', 'sv', 'de', 'es-MX', 'pt', 'it', 'nl', 'nn', 'pl', 'ru', 'uk', 'fil', 'mni-Mtei', 'bho', '', 'DE', 'nb_NO', 'zh_Hans'];
const langs = { langNames: Object.entries(langNames), mapLang: mapLangInputs.map((k) => [k, mapLang(k as never)]) };
const linkData = {
  appLinkTargets: Object.entries(appLinkTargets),
  getAppLinkUrl: Object.keys(appLinkTargets).map((name) => [name, getAppLinkUrl(name as never)]),
  websiteUrl,
  constants: {
    homepageUrl: constants.homepageUrl,
    getReleaseUrl: ['1.2.3', 'v1.2.3', ''].map((v) => constants.getReleaseUrl(v)),
    compareReleasesUrl: [['1.0.0', '1.1.0'], ['a', 'b']].map(([a, b]) => constants.compareReleasesUrl(a, b)),
    licensesUrl: constants.licensesUrl, thanksUrl: constants.thanksUrl, discussionsUrl: constants.discussionsUrl, discordUrl: constants.discordUrl,
    usageUrl: constants.usageUrl, faqUrl: constants.faqUrl, featureRequestUrl: constants.featureRequestUrl, publicBugReportUrl: constants.publicBugReportUrl, troubleshootingUrl: constants.troubleshootingUrl,
    exportedFileNameTemplateHelpUrl: constants.exportedFileNameTemplateHelpUrl, selectSegmentByExpressionHelpUrl: constants.selectSegmentByExpressionHelpUrl, editSegmentByExpressionHelpUrl: constants.editSegmentByExpressionHelpUrl, changeEnabledStreamsExpressionHelpUrl: constants.changeEnabledStreamsExpressionHelpUrl,
  },
  links: { githubUrl: links.githubUrl, supportEmail: links.supportEmail, discordInviteUrl: links.discordInviteUrl },
};

// ---- 9. Application menu templates per platform / store build / new version ----
type MenuItemRecorded = Record<string, unknown> & { click?: () => void, submenu?: MenuItemRecorded[] };
function recordMenu(template: MenuItemRecorded[]): unknown[] {
  return template.map((item) => {
    const { click, submenu, ...rest } = item;
    let action: unknown = null;
    if (typeof click === 'function') {
      fakes.calls.length = 0;
      click();
      action = fakes.calls.map((c) => [c.kind, ...c.args]);
    }
    return { ...rest, action, submenu: submenu ? recordMenu(submenu) : undefined };
  });
}
const realPlatform = process.platform;
const realWindowsStore = process.windowsStore;
const realMas = process.mas;
const realLocalAppData = process.env['LOCALAPPDATA'];
const menus = [];
for (const [platform, isStoreBuild, newVersion] of [
  ['darwin', false, undefined], ['darwin', true, undefined], ['win32', false, '1.2.3'], ['win32', true, undefined], ['linux', false, undefined], ['linux', false, '1.2.3'],
] as const) {
  const dir = mkTempDir();
  setUserDataDir(dir);
  fakes.app.getPath = (name: string) => dir;
  await configStore.init({ customConfigDir: undefined });
  Object.defineProperty(process, 'platform', { value: platform, configurable: true });
  (process as unknown as { windowsStore: boolean }).windowsStore = isStoreBuild && platform === 'win32';
  (process as unknown as { mas: boolean }).mas = isStoreBuild && platform === 'darwin';
  process.env['LOCALAPPDATA'] = platform === 'win32' ? path.join(dir, 'LocalAppData') : '';
  fakes.calls.length = 0;
  fakes.lastMenu.template = undefined;
  menu({ app: fakes.app as never, mainWindow: { webContents: { send: (channel: string, ...args: unknown[]) => { fakes.calls.push({ kind: 'send', args: [channel, ...args] }); } } } as never, newVersion, isStoreBuild, openExternal: (url: string) => { fakes.calls.push({ kind: 'openExternal', args: [url] }); } });
  assert(fakes.lastMenu.template);
  menus.push({ platform, isStoreBuild, newVersion: newVersion ?? null, items: JSON.parse(JSON.stringify(recordMenu(fakes.lastMenu.template as MenuItemRecorded[])).split(dir).join('<userData>').split(path.join(dir, 'LocalAppData')).join('<LOCALAPPDATA>')) });
}
Object.defineProperty(process, 'platform', { value: realPlatform, configurable: true });
(process as unknown as { windowsStore: boolean }).windowsStore = realWindowsStore;
(process as unknown as { mas: boolean }).mas = realMas;
process.env['LOCALAPPDATA'] = realLocalAppData;

// ---- 10. Keyboard helpers from the renderer (loaded per fake OS, so the platform flags must be re-read) ----
const layoutMaps: [string, [string, string][] | undefined][] = [['none', undefined], ['empty', []], ['norwegian', [['KeyA', 'Å'], ['Semicolon', 'ø'], ['BracketRight', '¨'], ['MetaLeft', 'ignored'], ['Space', 'mellomrom']]]];
const allKeyCodes = [...new Set([...(defaults.keyBindings as { keys: string }[]).flatMap((b) => b.keys.split('+')), 'MetaRight', 'ControlRight', 'ShiftRight', 'AltRight', 'NumpadMultiply', 'NumLock', 'Help', 'Insert', 'Delete', 'Home', 'End', 'CapsLock', 'Tab', 'NumpadAdd', 'Numpad1', 'KeyA', 'Digit0', 'F5', 'NumpadParenLeft', 'Unknown', '', 'a', 'Space', 'Escape'])];
const keyStrings = ['ControlLeft+ShiftLeft+KeyZ', 'ShiftLeft+Slash', 'MetaLeft+AltLeft+KeyC', 'KeyA+ShiftLeft', '', '+', 'ControlLeft+', '+KeyA', 'MetaRight+Semicolon+BracketRight', 'Space+Enter'];
const keyboardOs = [];
// Dynamic imports: `isMac`/`isWindows` are read from the fake main module at load time, so each OS needs a fresh module graph.
for (const [os, isMac, isWindows] of [['mac', true, false], ['win', false, true], ['linux', false, false]] as const) {
  fakeMain.isMac = isMac;
  fakeMain.isWindows = isWindows;
  fakeMain.isLinux = !isMac && !isWindows;
  vi.resetModules();
  const rendererUtil = await import('/Users/stan/Projects/learn/lossless-cut/src/renderer/src/util.ts');
  const { getModifierKeyNames, getModifier } = await import('/Users/stan/Projects/learn/lossless-cut/src/renderer/src/hooks/useTimelineScroll.ts');
  const { controlModifiers, shiftModifiers, altModifiers, metaModifiers, allModifiers } = rendererUtil;
  // useKeyboard.ts `modifierMatches` and the binding lookup in `handleKeyEvent` (not exported; copied verbatim)
  const modifierMatches = (modifiers: Set<string>, bindingKeys: Set<string>, pressed: boolean) => modifiers.isDisjointFrom(bindingKeys) !== pressed;
  const findMatching = (keyBindings: { keys: string, action: string }[], code: string, m: { ctrl: boolean, shift: boolean, alt: boolean, meta: boolean }) => {
    const keyBindingsByKeyCode = keyBindings.reduce<Record<string, typeof keyBindings>>((acc, kb) => {
      kb.keys.split('+').forEach((key) => {
        acc[key] ??= [];
        acc[key].push(kb);
      });
      return acc;
    }, {});
    const matching = (keyBindingsByKeyCode[code] ?? []).find((kb) => {
      const kbKeys = new Set(kb.keys.split('+'));
      return modifierMatches(controlModifiers, kbKeys, m.ctrl) && modifierMatches(shiftModifiers, kbKeys, m.shift) && modifierMatches(altModifiers, kbKeys, m.alt) && modifierMatches(metaModifiers, kbKeys, m.meta);
    });
    return matching ? matching.keys : null;
  };
  // KeyboardShortcuts.tsx `fixKeys` (not exported; copied verbatim)
  const fixKeys = (keys: string[]) => {
    const uniqed = uniq(keys) as string[];
    const nonModifierKeys = keys.filter((key) => !allModifiers.has(key));
    if (nonModifierKeys.length !== 1) return [];
    return orderBy(uniqed, [(key: string) => !shiftModifiers.has(key), (key: string) => !controlModifiers.has(key), (key: string) => !altModifiers.has(key), (key: string) => !metaModifiers.has(key), (key: string) => key]);
  };
  const bindings = defaults.keyBindings as { keys: string, action: string }[];
  const customBindings = [
    { keys: 'ControlRight+KeyQ', action: 'a' }, { keys: 'KeyQ+ShiftRight', action: 'b' }, { keys: 'KeyQ', action: 'c' }, { keys: 'ShiftLeft+ControlLeft+KeyQ', action: 'd' }, { keys: 'KeyQ', action: 'e' },
    { keys: 'KeyW+KeyW', action: 'f' }, { keys: 'MetaRight+KeyW', action: 'g' }, { keys: '', action: 'h' }, { keys: '+KeyE', action: 'i' }, { keys: 'AltLeft+ShiftLeft+MetaLeft+ControlRight+KeyE', action: 'j' }, { keys: 'ShiftLeft+KeyF', action: 'k' }, { keys: 'ControlLeft+ShiftLeft+KeyF', action: 'l' },
  ];
  const matchCases = [...bindings, ...customBindings].flatMap((b) => {
    const codes = b.keys === '' ? [''] : b.keys.split('+');
    return codes.flatMap((code) => [
      [code, { ctrl: false, shift: false, alt: false, meta: false }],
      [code, { ctrl: true, shift: false, alt: false, meta: false }],
      [code, { ctrl: false, shift: true, alt: false, meta: false }],
      [code, { ctrl: false, shift: false, alt: true, meta: false }],
      [code, { ctrl: false, shift: false, alt: false, meta: true }],
      [code, { ctrl: true, shift: true, alt: true, meta: true }],
    ]);
  });
  matchCases.push(['KeyQ', { ctrl: false, shift: false, alt: false, meta: false }], ['KeyW', { ctrl: false, shift: false, alt: false, meta: true }], ['KeyE', { ctrl: false, shift: false, alt: true, meta: false }], ['KeyF', { ctrl: true, shift: true, alt: false, meta: false }], ['KeyF', { ctrl: true, shift: false, alt: false, meta: false }], ['KeyC', { ctrl: true, shift: false, alt: true, meta: false }], ['KeyC', { ctrl: false, shift: false, alt: true, meta: true }], ['KeyZ', { ctrl: false, shift: false, alt: false, meta: true }], ['KeyZ', { ctrl: true, shift: false, alt: false, meta: false }], ['KeyZ', { ctrl: true, shift: true, alt: false, meta: false }], ['Unknown', { ctrl: false, shift: false, alt: false, meta: false }], ['', { ctrl: false, shift: false, alt: false, meta: false }]);
  keyboardOs.push({
    os,
    // the matching logic is platform independent, so it is only recorded once
    matching: os === 'mac' ? {
      defaults: matchCases.map(([code, m]) => ({ bindings: 'defaults', code, mods: m, matched: findMatching(bindings, code as string, m as never) })),
      custom: matchCases.map(([code, m]) => ({ code, mods: m, matched: findMatching(customBindings, code as string, m as never) })),
      empty: (['KeyQ', 'ShiftLeft'] as const).map((code) => ({ code, mods: { ctrl: false, shift: false, alt: false, meta: false }, matched: findMatching([], code, { ctrl: false, shift: false, alt: false, meta: false }) })),
    } : undefined,
    metaKeyName: rendererUtil.getMetaKeyName(),
    modifierKeyNames: getModifierKeyNames(),
    getModifier: ['ctrl', 'shift', 'alt', 'meta'].map((k) => [k, getModifier(k as never)]),
    displayNames: allKeyCodes.flatMap((code) => layoutMaps.map(([name, entries]) => [code, name, rendererUtil.getKeyDisplayName(code, entries && new Map(entries))])),
    formatKeybinding: keyStrings.flatMap((keys) => layoutMaps.map(([name, entries]) => [keys, name, rendererUtil.formatKeybinding(keys, entries && new Map(entries))])),
    splitKeyboardKeys: keyStrings.map((keys) => rendererUtil.splitKeyboardKeys(keys)),
    modifierSets: { shift: [...shiftModifiers], control: [...controlModifiers], alt: [...altModifiers], meta: [...metaModifiers], all: [...allModifiers] },
    // useActionTitle.ts: `Object.fromEntries(keyBindings.map(b => [b.action, b]))` → the last binding of an action wins
    actionTitle: keyboardActions.map((action) => { const b = [...bindings, ...customBindings].filter((x) => x.action === action).at(-1); const formatted = b && rendererUtil.formatKeybinding(b.keys, new Map(layoutMaps[2][1] ?? [])); return [action, formatted == null ? 'Title' : `Title (${formatted})`]; }),
    fixKeys: [
      ['ControlLeft', 'KeyZ'], ['KeyZ', 'ControlLeft'], ['KeyZ', 'ControlLeft', 'ControlRight', 'ShiftLeft', 'AltRight', 'MetaLeft'], ['KeyA', 'KeyB'], ['KeyA'], [], ['ShiftLeft'], ['ShiftLeft', 'ControlLeft', 'KeyA', 'ControlLeft'], ['KeyA', 'KeyA'], ['KeyA', 'ControlLeft', 'KeyA'], ['ControlLeft', 'ControlLeft'], ['MetaRight', 'KeyA', 'ShiftLeft'], ['AltLeft', 'ControlRight', 'ShiftRight', 'MetaLeft', 'KeyQ', 'AltRight'], ['Space', 'ShiftLeft'], ['Escape', 'Escape', 'KeyQ'], ['ControlLeft', 'AltLeft'], ['ControlLeft', 'AltLeft', 'ShiftRight'], ['KeyQ', 'Digit1', 'ShiftLeft'], ['ShiftLeft', 'KeyQ', 'Enter'], ['ControlLeft', 'ShiftLeft', 'AltLeft', 'MetaLeft', 'Escape'], ['ControlLeft', 'ArrowUp', 'ShiftLeft', 'ArrowDown'], ['NumpadAdd', 'ControlLeft'], ['a', 'ShiftLeft'], ['', 'ControlLeft'], ['ControlLeft', ''],
    ].map((keys) => ({ keys, fixed: fixKeys(keys) })),
  });
}
fakeMain.isMac = false;
fakeMain.isWindows = false;
fakeMain.isLinux = true;
vi.resetModules();

// ---- 11. Action table of the shortcuts dialog, extracted from KeyboardShortcuts.tsx ----
const shortcutsSource = readFileSync(path.join(LLC, 'src/renderer/src/components/KeyboardShortcuts.tsx'), 'utf8');
const categoryVarToKey = Object.fromEntries([...shortcutsSource.matchAll(/const (\w+Category) = t\('([^']+)'\)/g)].map((m) => [m[1], m[2]]));
const actionsSource = shortcutsSource.slice(shortcutsSource.indexOf('const actionsMap: ActionsMap = {'), shortcutsSource.indexOf('const extraLinesPerCategory'));
const actionsMap = [...actionsSource.matchAll(/^\s{6}(\w+): \{\n((?:.|\n)*?)\n\s+\},?/gm)].map((m) => {
  const body = m[2];
  const nameMatch = body.match(/^\s+name: (?:t\('((?:[^'\\]|\\.)*)'\)|'([^']*)'),?$/m);
  assert(nameMatch, m[1]);
  const categoryMatch = body.match(/^\s+category: (\w+Category),?$/m);
  const beforeMatch = body.match(/^\s+before: (.*)$/m);
  return { action: m[1], name: (nameMatch[1]?.replace(/\\'/g, "'") ?? nameMatch[2]) as string, category: categoryMatch ? categoryVarToKey[categoryMatch[1]] : null, before: beforeMatch ? (beforeMatch[1].includes('side="start"') ? 'start' : 'end') : null };
});
assert(actionsMap.length === 138, String(actionsMap.length));
assert(actionsMap.every((a) => keyboardActionSchema.safeParse(a.action).success));
const searchCases = ['', ' ', 'seek', '  ZOOM  ', 'playback', 'tracks', 'export', 'a', 'timeline', ' tracks ', 'Toggle tracks using current filter', 'eDit', 'xyz', 'Á', 'snap', 'jump & seek', 'output', 'batch', 'other', 'undefined', '-', 'toggle'];
type ActionEntry = { action: string, name: string, category: string | null };
const searchActions = (q: string) => {
  const searchQueryTrimmed = q.toLowerCase().trim();
  const isSearching = Boolean(searchQueryTrimmed);
  // Object.entries(actionsMap) keeps the table order; groupBy keeps first appearance
  const entriesSrc: [string, ActionEntry][] = actionsMap.map((a: ActionEntry) => [a.action, a]);
  const entries = entriesSrc.filter(([key, { name, category }]) => (!isSearching
    || key.toLocaleLowerCase().includes(searchQueryTrimmed)
    || name.toLowerCase().includes(searchQueryTrimmed)
    || category?.toLowerCase().includes(searchQueryTrimmed)));
  return Object.entries(entries.reduce<Record<string, string[]>>((acc, [action, e]) => { const c = e.category ?? 'undefined'; (acc[c] ??= []).push(action); return acc; }, {}));
};
const actionsTable = { actionsMap, search: searchCases.map((q) => ({ q, grouped: searchActions(q) })) };

// ---- 12. Settings dialog rows, extracted from Settings.tsx (row order, label key, visibility condition, setting key) ----
const settingsSource = readFileSync(path.join(LLC, 'src/renderer/src/components/Settings.tsx'), 'utf8');
const tableSource = settingsSource.slice(settingsSource.indexOf('<table className='), settingsSource.indexOf('</table>'));
const settingsRows: unknown[] = [];
{
  const ident = (re: RegExp, text: string) => { const m = text.match(re); return m && /^[A-Za-z]\w*$/.test(m[1]) ? m[1] : null; };
  let condition: string | null = null;
  const lines = tableSource.split('\n');
  for (let i = 0; i < lines.length; i++) {
    const line = lines[i];
    const cond = line.match(/\{((?:showAdvancedSettings|!\w+)(?: && (?:showAdvancedSettings|!\w+))*) && \($/);
    if (cond) condition = cond[1];
    if (/^\s*\)\}\s*$/.test(line)) condition = null;
    const header = line.match(/<Header title=\{t\('([^']+)'\)/);
    if (header) { settingsRows.push({ kind: 'header', label: header[1], condition }); continue; }

    const modifierRow = line.match(/<ModifierKeySetting text=\{t\('([^']+)'\)\} value=\{(\w+)\}/);

    if (modifierRow) { settingsRows.push({ kind: 'row', label: modifierRow[1], condition, key: modifierRow[2], tuner: null, switch: null, select: null }); continue; }
    if (line.includes('<Row>')) {
      const end = lines.findIndex((l, j) => j > i && l.includes('</Row>'));
      const rowText = lines.slice(i, end + 1).join('\n');
      const label = rowText.includes('App language') ? 'App language' : rowText.match(/t\('([^']+)'\)/)?.[1];
      settingsRows.push({
        kind: 'row', label, condition,
        key: ident(/<Switch checked=\{(\w+)\}/, rowText) ?? ident(/onTunerRequested\('(\w+)'\)/, rowText) ?? ident(/<Select value=\{(\w+)[ }]/, rowText) ?? ident(/<select[^>]* value=\{(\w+) /, rowText),
        tuner: ident(/onTunerRequested\('(\w+)'\)/, rowText),
        switch: ident(/<Switch checked=\{(\w+)\}/, rowText) ?? ident(/<Switch checked=\{!\w*\}/, rowText) ?? (rowText.includes("<Switch checked={!hideOsNotifications}") ? '!hideOsNotifications' : rowText.includes("<Switch checked={!hideNotifications}") ? '!hideNotifications' : rowText.includes("<Switch checked={invertTimelineScroll ?? false}") ? 'invertTimelineScroll ?? false' : rowText.includes("<Switch checked={ffmpegHwaccel === 'auto'}") ? "ffmpegHwaccel === 'auto'" : null),
        select: ident(/<Select value=\{(\w+)[ }]/, rowText) ?? ident(/<select[^>]* value=\{(\w+) /, rowText) ?? (rowText.includes('typeof treatOutputFileModifiedTimeAsStart') ? 'treatOutputFileModifiedTimeAsStart' : null),
      });
      i = end;
    }
  }
}
assert(settingsRows.filter((r) => (r as { kind: string }).kind === 'row').length === 46, JSON.stringify(settingsRows.filter((r) => (r as { kind: string }).kind === 'row').length));
assert(settingsRows.filter((r) => (r as { kind: string }).kind === 'header').length === 6);

writeFixture('config', {
  configKeys,
  defaults: withoutUndefined(defaults),
  defaultsWithUndefined: defaults,
  storeScenarios: storeResults,
  settingsJsonCases,
  configParseCases,
  keyBindingCases,
  openFilesArgsCases,
  keyboardActions,
  yargsCases,
  lossyModeCases,
  cliKeyboardArgsResults,
  resolveCliFileArgsCases,
  isRequestAllowedResults,
  httpResults,
  langs,
  links: linkData,
  menus,
  keyboard: keyboardOs,
  actionsTable,
  settingsRows,
});

test('gen-config writes its fixture', () => {
  expect(existsSync(path.resolve(__dirname, '../crates/snip-core/tests/fixtures/config.json'))).toBe(true);
});
