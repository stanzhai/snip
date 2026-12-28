// Fake Electron bridge so LosslessCut's renderer modules can run under Node for fixture generation.
// `window.require` resolves real Node modules, but answers Electron-specific requests with recorders.
import { createRequire } from 'node:module';
import { mkdirSync, writeFileSync } from 'node:fs';
import path from 'node:path';

export const LLC = '/Users/stan/Projects/learn/lossless-cut';
const nodeRequire = createRequire(path.join(LLC, 'package.json'));

export type FfCall = { cmd: 'ffmpeg' | 'ffprobe'; args: string[]; stdin?: string };
export const ffCalls: FfCall[] = [];
/** Replies for `runFfprobe` in order; the last one is reused. */
export let ffprobeReplies: unknown[] = [];
export function setFfprobeReplies(replies: unknown[]) { ffprobeReplies = replies; }
let probeI = 0;

const empty = () => new Uint8Array();
export const ffmpegStubs = {
  runFfmpegWithProgress: async ({ ffmpegArgs }: { ffmpegArgs: string[] }) => { ffCalls.push({ cmd: 'ffmpeg', args: ffmpegArgs }); return { stdout: empty(), stderr: empty() }; },
  runFfmpeg: async (args: string[]) => { ffCalls.push({ cmd: 'ffmpeg', args }); return { stdout: empty(), stderr: empty() }; },
  runFfmpegConcat: async ({ ffmpegArgs, concatTxt }: { ffmpegArgs: string[]; concatTxt: string }) => { ffCalls.push({ cmd: 'ffmpeg', args: ffmpegArgs, stdin: concatTxt }); return { stdout: empty(), stderr: empty() }; },
  runFfprobe: async (args: string[]) => {
    ffCalls.push({ cmd: 'ffprobe', args });
    const r = ffprobeReplies[Math.min(probeI, ffprobeReplies.length - 1)];
    probeI += 1;
    return r;
  },
  getDuration: async () => undefined,
  readFileFfprobeMeta: async () => ({ streams: [], format: {}, chapters: [] }),
  findKeyframeNearTime: async () => undefined,
  abortFfmpegs: async () => undefined,
  getFfCommandLine: () => '',
};

/** The fake `main/index.js`: flip `isMac`/`isWindows`/`isDev` before (re-)importing a module to simulate another OS. */
export const fakeMain = { ffmpeg: ffmpegStubs, isMac: false, isWindows: false, isLinux: true, isDev: false, lossyMode: undefined, appName: 'LosslessCut' };
const fakeRemote = { require: () => fakeMain, app: { getVersion: () => '3.70.3', getAppPath: () => LLC } };
const fakeElectron = { ipcRenderer: { invoke: async () => undefined, on() {}, off() {} } };
/** `window.electron`, the preload bridge. Override `pathExists` per test. */
export const mainApi = { pathExists: async (_path: string): Promise<boolean> => false };

export function resetRecorder() { ffCalls.length = 0; probeI = 0; }

export function writeFixture(name: string, data: unknown) {
  const out = path.resolve(__dirname, '../crates/snip-core/tests/fixtures', `${name}.json`);
  mkdirSync(path.dirname(out), { recursive: true });
  writeFileSync(out, `${JSON.stringify(data, null, 1)}\n`);
}

(globalThis as unknown as { window: unknown }).window = {
  require: (name: string) => {
    if (name === '@electron/remote') return fakeRemote;
    if (name === 'electron') return fakeElectron;
    return nodeRequire(name);
  },
  electron: mainApi,
  process: { mas: false, windowsStore: false },
};
