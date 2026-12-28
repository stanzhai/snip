// Differential fixtures for the export pipeline: runs LosslessCut's own TypeScript (the real
// `useFfmpegOperations` hook over the fake Electron bridge, and the pure helpers) and records every
// ffmpeg argv it produces; `crates/snip-core/tests/export.rs` replays the same inputs in Rust.
//
// The LLC modules are loaded with `await import()` after `vi.resetModules()` on purpose: `isMac` and
// the ffmpeg stubs are read at module load time, so every case needs a fresh module graph.
import { mkdtemp, mkdir, readFile, readdir, rm, stat, utimes, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import path from 'node:path';
import type { FfmpegOperations } from '/Users/stan/Projects/learn/lossless-cut/src/renderer/src/hooks/useFfmpegOperations.ts';
import { afterEach, beforeEach, describe, it, vi } from 'vitest';

import { LLC, fakeMain, ffCalls, ffmpegStubs, mainApi, resetRecorder, writeFixture } from './setup';

vi.mock('react', () => ({ useCallback: (fn: unknown) => fn }));
vi.mock('electron', () => ({
  app: { isPackaged: false, getPath: () => '.', getName: () => 'x', getAppPath: () => LLC, getVersion: () => '1' },
  clipboard: {},
  ClipboardItem: class {},
  nativeImage: {},
}));
vi.mock('/Users/stan/Projects/learn/lossless-cut/src/main/logger.js', () => ({ default: { info() {}, warn() {}, error() {} } }));

const R = `${LLC}/src/renderer/src`;

/** The hook's parameter object (LosslessCut does not export it). */
interface HookParams {
  filePath: string | undefined;
  treatInputFileModifiedTimeAsStart: boolean;
  treatOutputFileModifiedTimeAsStart: boolean | null | undefined;
  isEncoding: boolean;
  lossyMode: { videoEncoder: 'libx264' | 'libx265' | 'libsvtav1' } | undefined;
  enableOverwriteOutput: boolean;
  outputPlaybackRate: number;
  cutFromAdjustmentFrames: number;
  cutToAdjustmentFrames: number;
  appendLastCommandsLog: (a: string) => void;
  encCustomBitrate: number | undefined;
  appendFfmpegCommandLog: (args: string[]) => void;
  ffmpegHwaccel: string;
}

// ───────────────────────── per-case state read by the stubs ─────────────────────────

/** Scripted ffprobe answers for one case (see the `runFfprobe` stub below). */
interface ProbeScript {
  startTime: string;
  /** packet replies, consumed in read order */
  packets: unknown[][];
  /** readFileFfprobeMeta replies, consumed in read order */
  metas: unknown[];
}
let probe: ProbeScript = { startTime: '0', packets: [], metas: [] };
let existing: string[] = [];
let lastCommands: string[] = [];
let chaptersWrites: { path: string; content: string }[] = [];
let tmp = '';
let getDurationReply: number | undefined = undefined;
let getFfCommandLine: (cmd: string, args: readonly string[]) => string = () => '';

const reply = (json: unknown) => ({ stdout: Buffer.from(JSON.stringify(json)), stderr: Buffer.from('') });
/** The ffmetadata file an ffmpeg command reads exists while the command runs: capture its content. */
const captureChaptersFile = async (args: string[]) => {
  const i = args.indexOf('ffmetadata');
  if (i >= 0 && args[i + 1] === '-i') chaptersWrites.push({ path: args[i + 2]!, content: await readFile(args[i + 2]!, 'utf8') });
};
ffmpegStubs.runFfprobe = async (args: string[]) => {
  ffCalls.push({ cmd: 'ffprobe', args });
  if (args.includes('format=start_time')) return reply({ format: { start_time: probe.startTime } });
  if (args.includes('-show_packets')) return reply({ packets: probe.packets.shift() ?? [] });
  if (args.includes('-show_chapters')) return reply(probe.metas.shift() ?? { format: {}, streams: [], chapters: [] });
  return reply({});
};
ffmpegStubs.runFfmpegWithProgress = async ({ ffmpegArgs }: { ffmpegArgs: string[] }) => {
  ffCalls.push({ cmd: 'ffmpeg', args: ffmpegArgs });
  await captureChaptersFile(ffmpegArgs);
  return { stdout: new Uint8Array(), stderr: new Uint8Array() };
};
ffmpegStubs.runFfmpeg = async (args: string[]) => {
  ffCalls.push({ cmd: 'ffmpeg', args });
  return { stdout: new Uint8Array(), stderr: new Uint8Array() };
};
ffmpegStubs.runFfmpegConcat = async ({ ffmpegArgs, concatTxt }: { ffmpegArgs: string[]; concatTxt: string }) => {
  ffCalls.push({ cmd: 'ffmpeg', args: ffmpegArgs, stdin: concatTxt });
  await captureChaptersFile(ffmpegArgs);
  return { stdout: new Uint8Array(), stderr: new Uint8Array() };
};
ffmpegStubs.getDuration = async () => getDurationReply;
mainApi.pathExists = async (p: string) => existing.includes(p);

async function loadHook(isMac = false): Promise<(p: HookParams) => FfmpegOperations> {
  fakeMain.isMac = isMac;
  vi.resetModules();
  // fresh module graph on purpose: isMac and the stubs are read at module load time
  const mod = await import(`${R}/hooks/useFfmpegOperations.ts`);
  return mod.default as unknown as (p: HookParams) => FfmpegOperations;
}
async function loadUtil(isMac: boolean) {
  fakeMain.isMac = isMac;
  vi.resetModules();
  return import(`${R}/util.ts`);
}

beforeEach(async () => {
  tmp = await mkdtemp(path.join(tmpdir(), 'llc-export-'));
  for (const d of ['out', 'custom', 'in']) await mkdir(path.join(tmp, d));
  await writeFile(path.join(tmp, 'in', 'video.mp4'), Buffer.alloc(4000, 1));
  for (const m of ['log', 'warn', 'error', 'time', 'timeEnd'] as const) vi.spyOn(console, m).mockImplementation(() => undefined);
});
afterEach(async () => {
  vi.restoreAllMocks();
  await rm(tmp, { recursive: true, force: true });
});

const IN = () => path.join(tmp, 'in', 'video.mp4');
const OUT = () => path.join(tmp, 'out');
const NOW = 1700000000000;
const baseHook = (extra: Partial<HookParams> = {}): HookParams => ({
  filePath: IN(), treatInputFileModifiedTimeAsStart: true, treatOutputFileModifiedTimeAsStart: null, isEncoding: false, lossyMode: undefined, enableOverwriteOutput: true,
  outputPlaybackRate: 1, cutFromAdjustmentFrames: 0, cutToAdjustmentFrames: 0, appendLastCommandsLog: (cmd: string) => lastCommands.push(cmd), encCustomBitrate: undefined,
  appendFfmpegCommandLog: (args: string[]) => lastCommands.push(getFfCommandLine('ffmpeg', args)), ffmpegHwaccel: 'none', ...extra,
});
const resetCase = async (existingPaths: string[], now: number) => {
  existing = existingPaths;
  lastCommands = [];
  chaptersWrites = [];
  resetRecorder();
  for (const p of existingPaths) await writeFile(p, '').catch(() => undefined);
  const nowSpy = vi.spyOn(Date, 'now').mockReturnValue(now);
  return () => nowSpy.mockRestore();
};
const errorInfo = (err: unknown) => ({ errorName: err instanceof Error ? err.name : typeof err, errorMessage: err instanceof Error ? err.message : String(err) });

// ───────────────────────── shared data (JSON in the Rust structs' shape) ─────────────────────────

type Json = Record<string, unknown>;
const video = (index: number, extra: Json = {}): Json => ({
  index, codec_name: 'h264', codec_long_name: 'H.264', profile: 'High', codec_type: 'video', codec_tag_string: 'avc1', codec_tag: '0x31637661',
  width: 1920, height: 1080, pix_fmt: 'yuv420p', has_b_frames: 2, bit_rate: '5000000', avg_frame_rate: '30000/1001', r_frame_rate: '30000/1001',
  time_base: '1/15360', start_pts: 0, start_time: '0.000000', duration_ts: 157286, duration: '10.000000', nb_frames: '300',
  disposition: { default: 1, dub: 0, original: 0, comment: 0, lyrics: 0, karaoke: 0, forced: 0, hearing_impaired: 0, visual_impaired: 0, clean_effects: 0, attached_pic: 0, timed_thumbnails: 0 },
  tags: { language: 'und', handler_name: 'VideoHandler', vendor_id: '[0][0][0][0]' }, ...extra,
});
const audio = (index: number, extra: Json = {}): Json => ({
  index, codec_name: 'aac', codec_type: 'audio', codec_tag_string: 'mp4a', codec_tag: '0x6134706d', sample_fmt: 'fltp', sample_rate: '48000', channels: 2,
  channel_layout: 'stereo', bits_per_sample: 0, bit_rate: '128000', time_base: '1/48000', start_pts: 0, start_time: '0.000000', duration_ts: 480000, duration: '10.000000',
  disposition: { default: 1, dub: 0, original: 0, comment: 0, lyrics: 0, karaoke: 0, forced: 0, hearing_impaired: 0, visual_impaired: 0, clean_effects: 0, attached_pic: 0 },
  tags: { language: 'eng', handler_name: 'SoundHandler' }, ...extra,
});
const thumbnail = (index: number): Json => video(index, { codec_name: 'mjpeg', codec_tag_string: 'mp4v', codec_tag: '0x6d703476', pix_fmt: 'yuvj420p', has_b_frames: 0, bit_rate: '12000', avg_frame_rate: '0/0', disposition: { default: 0, attached_pic: 1 }, tags: {} });
const subtitle = (index: number, extra: Json = {}): Json => ({ index, codec_name: 'subrip', codec_type: 'subtitle', codec_tag_string: 'tx3g', codec_tag: '0x74783367', time_base: '1/1000', disposition: { default: 0 }, tags: { language: 'eng' }, ...extra });
const data = (index: number, extra: Json = {}): Json => ({ index, codec_name: 'bin_data', codec_tag_string: 'gpmd', codec_tag: '0x64706d64', codec_type: 'data', time_base: '1/1000', disposition: {}, tags: {}, ...extra });
const attachment = (index: number, extra: Json = {}): Json => ({ index, codec_name: 'ttf', codec_tag_string: 'ttf', codec_tag: '0x74746666', codec_type: 'attachment', time_base: '1/1000', disposition: {}, tags: { filename: 'font.ttf' }, ...extra });
const mp4Format = (extra: Json = {}): Json => ({ filename: 'x', nb_streams: 2, nb_programs: 0, format_name: 'mov,mp4,m4a,3gp,3g2,mj2', format_long_name: 'x', start_time: '0.000000', duration: '10.000000', size: '4000', bit_rate: '5128000', probe_score: 100, tags: { major_brand: 'isom' }, ...extra });

type StreamEntry = { path: string; streamIds: number[] };
type Meta = { streams: Json[]; format: Json; chapters: Json[] };
type AllMeta = Record<string, Meta>;
type ParamsEntry = { path: string; paramsByStream: [number, Json][]; metadata: Json; offset?: number };
type Chap = { start: number; end: number; name?: string };

const meta = (streams: Json[], format: Json = mp4Format(), chapters: Json[] = []): Meta => ({ streams, format, chapters });
const metaJson = (m: AllMeta) => Object.fromEntries(Object.entries(m).map(([p, v]) => [p, { streams: v.streams, format: v.format, chapters: v.chapters }]));
const paramsJson = (entries: ParamsEntry[]) => entries.map((v) => [v.path, { paramsByStream: v.paramsByStream, metadata: v.metadata, ...(v.offset !== undefined ? { offset: v.offset } : {}) }]);
// the TS Maps hold the same JSON-shaped values (streams are plain objects to the hook)
const toParams = (entries: ParamsEntry[]) => new Map(entries.map((v) => [v.path, { paramsByStream: new Map(v.paramsByStream), metadata: v.metadata, offset: v.offset }]));
const EXT = () => path.join(tmp, 'in', 'ext audio\'s.mka');
const COVER = () => path.join(tmp, 'in', 'cover.png');
const V0 = video(0);
const A1 = audio(1);
const S2 = subtitle(2);
const T3 = thumbnail(3);
const D4 = data(4);
const mainMeta = (streams: Json[] = [V0, A1, S2], format?: Json): AllMeta => ({ [IN()]: meta(streams, format) });
const mainCfs = (streamIds = [0, 1, 2]): StreamEntry[] => [{ path: IN(), streamIds }];
const twoInputs = (extStreams: Json[] = [audio(0)]): { copyFileStreams: StreamEntry[]; allFilesMeta: AllMeta } => ({
  copyFileStreams: [{ path: IN(), streamIds: [0, 1] }, { path: EXT(), streamIds: extStreams.map((s) => s.index as number) }],
  allFilesMeta: { ...mainMeta([V0, A1]), [EXT()]: meta(extStreams, mp4Format({ format_name: 'matroska,webm' })) },
});

/** The frames around a cut: keyframes plus non-keyframes, as ffprobe packets (reported out of order). */
const packets = (keyframeTimes: number[], startTime: string) => {
  const list: { pts_time: string; flags: string }[] = [];
  for (const t of keyframeTimes) {
    list.push({ pts_time: String(t + Number(startTime)), flags: 'K__' }, { pts_time: String(t + Number(startTime) + 0.033), flags: '_C_' }, { pts_time: String(t + Number(startTime) + 0.066), flags: '_C_' });
  }
  return list.reverse();
};
const keyframeTimes = (pk: { flags: string; pts_time?: string }[], startTime: number) =>
  pk.map((p) => ({ keyframe: p.flags.startsWith('K'), time: Number.parseFloat(p.pts_time ?? '') - startTime })).filter((f) => !Number.isNaN(f.time)).sort((a, b) => a.time - b.time).filter((f) => f.keyframe).map((f) => f.time);

// ───────────────────────── cutMultiple (lossless and encoding) ─────────────────────────

/** Keyframes read for one segment (scripted per window; see `runCut` for the read order). */
interface SegmentScript {
  k10?: number[];
  k60?: number[];
  b10?: number[];
  b60?: number[];
  /** `readFileFfprobeMeta` of the lossless / encoded part */
  lossless?: Json[];
  encoded?: Json[];
}
interface CutCase {
  name: string;
  hook?: Partial<HookParams>;
  params?: Partial<Record<string, unknown>>;
  segments?: { start: number; end: number; originalIndex: number; name?: string }[];
  cutFileNames?: string[];
  copyFileStreams?: StreamEntry[];
  allFilesMeta?: AllMeta;
  paramsByFile?: ParamsEntry[];
  chapters?: Chap[];
  existing?: string[];
  now?: number;
  /** ffprobe `format=start_time` of the file */
  startTime?: string;
  /** one per segment; a single object applies to the first segment only */
  scripts?: Partial<SegmentScript>[];
}

/**
 * Builds the ffprobe replies in the order `cutMultiple` consumes them for one segment, mirroring its
 * decisions (skip → no reads; `needsSmartCut` reads ±5 s then ±30 s; the encode part reads the keyframe
 * before the cut the same way, after the skip check of its own out path). Recorded alongside so the
 * Rust replay feeds the same keyframes to its pure decisions.
 */
function segmentProbes(c: CutCase, hook: HookParams, existing: string[], seg: { start: number; end: number }, index: number, script: Partial<SegmentScript>, packetsQueue: unknown[][], metasQueue: unknown[], outDir: string, customOutDir: string | undefined, cutFileName: string, outFormat: string | undefined) {
  const st = c.startTime ?? '0';
  const kf = (times: number[]) => keyframeTimes(packets(times, st), Number(st));
  const probes = { keyframes10: kf(script.k10 ?? []), keyframes60: kf(script.k60 ?? []), before10: kf(script.b10 ?? []), before60: kf(script.b60 ?? []), losslessPartStreams: script.lossless ?? [], encodedPartStreams: script.encoded ?? [] };
  const finalOutPath = path.join(outDir, cutFileName);
  const pk = (times: number[]) => packetsQueue.push(packets(times, st));
  const encodeReads = (outPath: string, concat: boolean) => {
    if (concat) metasQueue.push({ format: mp4Format({ duration: '2.000000' }), streams: script.lossless ?? [], chapters: [] }, { format: mp4Format({ duration: '0.500000' }), streams: script.encoded ?? [], chapters: [] });
    if (!hook.enableOverwriteOutput && existing.includes(outPath)) return; // cutEncodeSmartPartWrapper skip (the parts are still probed)
    pk(script.b10 ?? []);
    if (!probes.before10.some((t) => t <= seg.start)) pk(script.b60 ?? []);
  };
  if (!hook.isEncoding || (!hook.enableOverwriteOutput && existing.includes(finalOutPath))) return probes;
  const ext = `.${outFormat === 'mkv' ? 'mkv' : 'mp4'}`;
  const encodeOutPath = path.join(customOutDir ?? path.dirname(IN()), `video-smartcut-segment-encode-${index}${ext}`);
  if (hook.lossyMode) {
    encodeReads(finalOutPath, false);
    return probes;
  }
  if (seg.start <= 0) return probes;
  pk(script.k10 ?? []);
  const exact = probes.keyframes10.some((t) => Math.abs(t - seg.start) < 0.000001);
  const next = probes.keyframes10.find((t) => t >= seg.start) ?? (pk(script.k60 ?? []), probes.keyframes60.find((t) => t >= seg.start));
  const needs = !exact;
  const fps = c.params?.detectedFps as number | undefined;
  if (needs && (!fps || Number.isNaN(fps))) return probes; // UserFacingError before anything else
  if (!needs) return probes;
  if (next! > seg.end) {
    encodeReads(finalOutPath, false);
    return probes;
  }
  encodeReads(encodeOutPath, true);
  return probes;
}

async function runCut(c: CutCase): Promise<Json> {
  const segments = c.segments ?? [{ start: 10, end: 20, originalIndex: 0 }];
  const cutFileNames = c.cutFileNames ?? (segments.length > 0 ? segments.map((_, i) => `seg${i}.mp4`) : ['seg0.mp4']);
  const copyFileStreams = c.copyFileStreams ?? mainCfs();
  const allFilesMeta = c.allFilesMeta ?? mainMeta();
  const paramsByFile = c.paramsByFile ?? [];
  const outputDir = (c.params?.outputDir as string) ?? OUT();
  const customOutDir = c.params?.customOutDir as string | undefined;
  // `cutMultiple` requires a format for a plain lossless cut (invariant); `null` in a case records the failure
  const outFormat = c.params?.outFormat === null ? undefined : ((c.params?.outFormat as string | undefined) ?? 'mp4');
  const existing = c.existing ?? [];
  const hook = baseHook(c.hook);
  const restore = await resetCase(existing, c.now ?? NOW);
  const packetsQueue: unknown[][] = [];
  const metasQueue: unknown[] = [];
  const perSegment = (c.scripts ?? []).map((script, i) => segmentProbes(c, hook, existing, segments[i]!, i, script, packetsQueue, metasQueue, outputDir, customOutDir, cutFileNames[i]!, outFormat));
  probe = { startTime: c.startTime ?? '0', packets: packetsQueue, metas: metasQueue };
  // the hook's parameter types are precise (ffprobe and Map types); the scripted values are JSON-shaped
  const cutParams = {
    outputDir,
    customOutDir,
    segments,
    cutFileNames,
    fileDuration: c.params?.fileDuration as number | undefined,
    rotation: c.params?.rotation as number | undefined,
    detectedFps: c.params?.detectedFps as number | undefined,
    onProgress: () => undefined,
    keyframeCut: (c.params?.keyframeCut as boolean) ?? true,
    copyFileStreams: copyFileStreams.map((v) => ({ path: v.path, streamIds: v.streamIds })),
    allFilesMeta,
    outFormat,
    shortestFlag: (c.params?.shortestFlag as boolean) ?? false,
    ffmpegExperimental: (c.params?.ffmpegExperimental as boolean) ?? false,
    preserveMetadata: (c.params?.preserveMetadata as 'default' | 'nonglobal' | 'none') ?? 'default',
    preserveMetadataOnMerge: (c.params?.preserveMetadataOnMerge as boolean) ?? false,
    preserveMovData: (c.params?.preserveMovData as boolean) ?? false,
    preserveChapters: (c.params?.preserveChapters as boolean) ?? true,
    movFastStart: (c.params?.movFastStart as boolean) ?? true,
    avoidNegativeTs: c.params?.avoidNegativeTs as 'make_zero' | 'auto' | 'make_non_negative' | 'disabled' | undefined,
    paramsByFile: toParams(paramsByFile),
    chapters: c.chapters,
  };
  const out: Json = {
    name: c.name,
    hook: {
      filePath: hook.filePath, isEncoding: hook.isEncoding, lossyMode: hook.lossyMode ?? null, enableOverwriteOutput: hook.enableOverwriteOutput, outputPlaybackRate: hook.outputPlaybackRate,
      cutFromAdjustmentFrames: hook.cutFromAdjustmentFrames, cutToAdjustmentFrames: hook.cutToAdjustmentFrames, encCustomBitrate: hook.encCustomBitrate ?? null,
    },
    params: {
      ...cutParams, customOutDir: cutParams.customOutDir ?? null, fileDuration: cutParams.fileDuration ?? null, rotation: cutParams.rotation ?? null, detectedFps: cutParams.detectedFps ?? null,
      outFormat: cutParams.outFormat ?? null, avoidNegativeTs: cutParams.avoidNegativeTs ?? null, copyFileStreams: copyFileStreams.map((v) => ({ path: v.path, stream_ids: v.streamIds })),
      allFilesMeta: metaJson(allFilesMeta), paramsByFile: paramsJson(paramsByFile), chapters: c.chapters ?? null,
    },
    existing, now: c.now ?? NOW, fileSize: (await stat(IN())).size, cwd: process.cwd(),
    probes: perSegment.length > 0 ? perSegment : segments.map(() => ({ keyframes10: [], keyframes60: [], before10: [], before60: [], losslessPartStreams: [], encodedPartStreams: [] })),
  };
  try {
    Object.assign(out, { result: await (await loadHook())(hook).cutMultiple(cutParams as never) });
  } catch (err) {
    Object.assign(out, errorInfo(err));
  }
  restore();
  Object.assign(out, { calls: [...ffCalls], lastCommands: [...lastCommands], chaptersWrites: [...chaptersWrites] });
  return out;
}

const extParams = (p: Partial<ParamsEntry>, extra: ParamsEntry[] = []): ParamsEntry[] => [{ path: EXT(), paramsByStream: [], metadata: {}, ...p }, ...extra];
const coverInputs = (disposition?: string): { copyFileStreams: StreamEntry[]; allFilesMeta: AllMeta; paramsByFile: ParamsEntry[] } => ({
  copyFileStreams: [{ path: IN(), streamIds: [0, 1] }, { path: COVER(), streamIds: [0] }],
  allFilesMeta: { ...mainMeta([V0, A1]), [COVER()]: meta([video(0, { codec_name: 'png', codec_tag_string: 'png', codec_tag: '0x706e6720', has_b_frames: 0 })]) },
  paramsByFile: disposition ? [{ path: COVER(), paramsByStream: [[0, { disposition }]], metadata: {} }] : [],
});

/** Built per run: the paths depend on the temp dir. */
const losslessCases = (): CutCase[] => [
  { name: 'whole file defaults', segments: [], cutFileNames: ['whole.mp4'] },
  { name: 'single segment 0..duration', segments: [{ start: 0, end: 10, originalIndex: 0 }] },
  { name: 'keyframe cut 10-20 make_zero', params: { avoidNegativeTs: 'make_zero' } },
  { name: 'normal cut 10-20', params: { keyframeCut: false } },
  { name: 'avoidNegativeTs auto', params: { avoidNegativeTs: 'auto' } },
  { name: 'avoidNegativeTs make_non_negative', params: { avoidNegativeTs: 'make_non_negative' } },
  { name: 'avoidNegativeTs disabled', params: { avoidNegativeTs: 'disabled' } },
  { name: 'cutting start only', segments: [{ start: 3.5, end: 10, originalIndex: 0 }] },
  { name: 'cutting end only', segments: [{ start: 0, end: 7.25, originalIndex: 0 }] },
  { name: 'fileDuration undefined cutting end', segments: [{ start: 0, end: 10, originalIndex: 0 }], params: { fileDuration: undefined } },
  { name: 'fileDuration zero', segments: [{ start: 0, end: 0, originalIndex: 0 }], params: { fileDuration: 0 } },
  { name: 'fileDuration negative inverted segment', segments: [{ start: 2, end: 1, originalIndex: 0 }], params: { fileDuration: -1 } },
  { name: 'frame adjustments', hook: { cutFromAdjustmentFrames: 2, cutToAdjustmentFrames: -1 }, params: { detectedFps: 25 } },
  { name: 'negative adjustments short segment', hook: { cutFromAdjustmentFrames: 10, cutToAdjustmentFrames: -10 }, segments: [{ start: 1, end: 1.1, originalIndex: 0 }] },
  { name: 'preserveMetadata nonglobal', params: { preserveMetadata: 'nonglobal' } },
  { name: 'preserveMetadata none', params: { preserveMetadata: 'none' } },
  { name: 'preserveChapters false', params: { preserveChapters: false } },
  { name: 'preserveChapters false with chapters file', params: { preserveChapters: false }, chapters: [{ start: 0, end: 4, name: 'Intro' }, { start: 4, end: 9.9967, name: '' }] },
  { name: 'chapters with names', chapters: [{ start: 0, end: 1000.4999, name: 'A = b; c #d' }, { start: 1000.5, end: 2000, name: 'ünï' }, { start: -1.5, end: 0, name: 'neg' }] },
  { name: 'now variant for chapters', chapters: [{ start: 1, end: 2 }], now: 1234567890123 },
  { name: 'rotation 90', params: { rotation: 90 } },
  { name: 'rotation 180', params: { rotation: 180 } },
  { name: 'rotation 270', params: { rotation: 270 } },
  { name: 'rotation 0', params: { rotation: 0 } },
  { name: 'rotation -90 from tag', params: { rotation: -90 } },
  { name: 'playback rate 2', hook: { outputPlaybackRate: 2 } },
  { name: 'playback rate 0.5', hook: { outputPlaybackRate: 0.5 } },
  { name: 'playback rate 1.5', hook: { outputPlaybackRate: 1.5 } },
  { name: 'playback rate 1e7', hook: { outputPlaybackRate: 1e7 } },
  { name: 'playback rate 23.976023976023978', hook: { outputPlaybackRate: 23.976023976023978 } },
  { name: 'shortestFlag + experimental', params: { shortestFlag: true, ffmpegExperimental: true } },
  ...['mp4', 'mkv', 'webm', 'mov', 'mpegts', 'avi', 'flac', 'matroska', 'ipod', '3gp', 'psp', 'ismv', 'f4v', '3g2', 'srt', 'wav', 'mp3'].map((outFormat) => ({ name: `outFormat ${outFormat}`, params: { outFormat } })),
  { name: 'mov flags off', params: { outFormat: 'mp4', movFastStart: false } },
  { name: 'mov flags preserveMovData', params: { outFormat: 'mp4', preserveMovData: true } },
  { name: 'mov flags both off', params: { outFormat: 'ipod', preserveMovData: false, movFastStart: false } },
  { name: 'matroska source with B-frames', allFilesMeta: mainMeta([V0, A1], mp4Format({ format_name: 'matroska,webm' })), copyFileStreams: mainCfs([0, 1]), params: { outFormat: 'mkv' } },
  { name: 'webm in format list', allFilesMeta: mainMeta([V0, A1], mp4Format({ format_name: 'webm,matroska' })), copyFileStreams: mainCfs([0, 1]), params: { outFormat: 'mkv' } },
  { name: 'matroska without B-frames', allFilesMeta: mainMeta([V0, { ...A1, has_b_frames: 0 }], mp4Format({ format_name: 'matroska,webm' })), copyFileStreams: mainCfs([0, 1]), params: { outFormat: 'mkv' } },
  { name: 'matroska b-frames normal cut', allFilesMeta: mainMeta([V0, A1], mp4Format({ format_name: 'matroska,webm' })), copyFileStreams: mainCfs([0, 1]), params: { outFormat: 'mkv', keyframeCut: false } },
  { name: 'matroska b-frames cutting end only', allFilesMeta: mainMeta([V0, A1], mp4Format({ format_name: 'matroska,webm' })), copyFileStreams: mainCfs([0, 1]), segments: [{ start: 0, end: 5, originalIndex: 0 }], params: { outFormat: 'mkv' } },
  { name: 'matroska b-frames multi-input', ...twoInputs(), params: { outFormat: 'mkv' } },
  { name: 'thumbnail copied avoid make_zero -> auto', allFilesMeta: mainMeta([V0, A1, T3]), copyFileStreams: mainCfs([0, 1, 3]) },
  { name: 'thumbnail copied make_non_negative -> auto', allFilesMeta: mainMeta([V0, A1, T3]), copyFileStreams: mainCfs([0, 1, 3]), params: { avoidNegativeTs: 'make_non_negative' } },
  { name: 'thumbnail copied disabled stays', allFilesMeta: mainMeta([V0, A1, T3]), copyFileStreams: mainCfs([0, 1, 3]), params: { avoidNegativeTs: 'disabled' } },
  { name: 'thumbnail copied normal cut no auto', allFilesMeta: mainMeta([V0, A1, T3]), copyFileStreams: mainCfs([0, 1, 3]), params: { keyframeCut: false } },
  { name: 'audio only normal cut -> copyinkf', allFilesMeta: mainMeta([V0, A1]), copyFileStreams: mainCfs([1]), params: { keyframeCut: false } },
  { name: 'audio + thumbnail normal cut -> copyinkf', allFilesMeta: mainMeta([V0, A1, T3]), copyFileStreams: mainCfs([1, 3]), params: { keyframeCut: false } },
  { name: 'audio only keyframe cut no copyinkf', allFilesMeta: mainMeta([V0, A1]), copyFileStreams: mainCfs([1]) },
  { name: 'video normal cut no copyinkf', params: { keyframeCut: false } },
  { name: 'audio only normal cut from 0 no copyinkf', allFilesMeta: mainMeta([V0, A1]), copyFileStreams: mainCfs([1]), segments: [{ start: 0, end: 5, originalIndex: 0 }], params: { keyframeCut: false } },
  { name: 'external file with offset', ...twoInputs([audio(0, { codec_name: 'ac3' })]), paramsByFile: extParams({ offset: 1.5 }) },
  { name: 'external file offset zero omitted', ...twoInputs(), paramsByFile: extParams({ offset: 0 }) },
  { name: 'external file negative offset', ...twoInputs(), paramsByFile: extParams({ offset: -2.25 }) },
  { name: 'external file normal cut', ...twoInputs(), params: { keyframeCut: false } },
  { name: 'cover art attached_pic input', ...coverInputs('attached_pic') },
  { name: 'cover art without disposition is cut', ...coverInputs() },
  { name: 'two streams not cover art rule', ...twoInputs([audio(0), audio(1)]), paramsByFile: extParams({ paramsByStream: [[0, { disposition: 'attached_pic' }]] }) },
  { name: 'external file disposition delete tag and offset', ...twoInputs(), paramsByFile: extParams({ paramsByStream: [[0, { disposition: 'llc_disposition_remove', tag: 'ac-3' }]], metadata: { title: 'ext' }, offset: 0.5 }, [{ path: IN(), paramsByStream: [[0, { disposition: 'forced' }]], metadata: {} }]) },
  { name: 'stream params disposition', paramsByFile: [{ path: IN(), paramsByStream: [[0, { disposition: 'llc_disposition_remove' }], [1, { disposition: 'comment' }], [2, { disposition: 'dub' }]], metadata: {} }] },
  { name: 'stream params bsfs', allFilesMeta: mainMeta([video(0), video(1, { codec_name: 'hevc', codec_tag_string: 'hvc1', codec_tag: '0x68766331' }), audio(2), audio(3, { codec_name: 'hevc' })]), copyFileStreams: mainCfs([0, 1, 2, 3]), paramsByFile: [{ path: IN(), paramsByStream: [[0, { bsfH264Mp4toannexb: true }], [1, { bsfHevcMp4toannexb: true, bsfHevcAudInsert: true }], [2, { bsfH264Mp4toannexb: true, bsfHevcAudInsert: true }], [3, { bsfHevcAudInsert: true }]], metadata: {} }] },
  { name: 'stream params crop and aspect', allFilesMeta: mainMeta([video(0), video(1, { codec_name: 'hevc' }), video(2, { codec_name: 'mpeg4' }), audio(3)]), copyFileStreams: mainCfs([0, 1, 2, 3]), paramsByFile: [{ path: IN(), paramsByStream: [[0, { crop: { left: 8, right: 8, top: 0, bottom: 4 } }], [1, { crop: { left: 0, right: 0, top: 0, bottom: 0 }, aspectRatio: { num: 4, den: 3 } }], [2, { crop: { left: 1, right: 0, top: 0, bottom: 0 }, aspectRatio: { num: 0, den: 3 } }], [3, { crop: { left: 2, right: 0, top: 0, bottom: 0 }, aspectRatio: { num: 16, den: 9 } }]], metadata: {} }] },
  { name: 'stream params crop+aspect+bsf together', allFilesMeta: mainMeta([video(0)]), copyFileStreams: mainCfs([0]), paramsByFile: [{ path: IN(), paramsByStream: [[0, { bsfH264Mp4toannexb: true, crop: { left: 1, right: 2, top: 3, bottom: 4 }, aspectRatio: { num: 1, den: 1 } }]], metadata: {} }] },
  { name: 'stream params tag and metadata', allFilesMeta: mainMeta([video(0), audio(1)]), copyFileStreams: mainCfs([0, 1]), paramsByFile: [{ path: IN(), paramsByStream: [[0, { tag: 'hvc1', metadata: { language: 'nor', title: 'A=B', empty: '' } }], [1, { tag: '0x31637668' }]], metadata: { title: 'My = movie', comment: '', '1': 'one', b: 'two', '0': 'zero' } }] },
  { name: 'params for disabled stream and removed file', allFilesMeta: mainMeta([video(0), audio(1)]), copyFileStreams: mainCfs([0]), paramsByFile: [{ path: IN(), paramsByStream: [[1, { disposition: 'forced' }]], metadata: { a: '1' } }, { path: '/removed/file.mp4', paramsByStream: [[0, { disposition: 'forced' }]], metadata: { b: '2' } }] },
  { name: 'file metadata only', paramsByFile: [{ path: IN(), paramsByStream: [], metadata: { title: 'T', encoder: '' } }] },
  { name: 'params by file order', ...twoInputs(), paramsByFile: extParams({ paramsByStream: [[0, { tag: 'mp4a' }]], metadata: { x: 'ext' } }, [{ path: IN(), paramsByStream: [[1, { tag: 'aac' }]], metadata: { y: 'main' } }]) },
  { name: 'codec cases mp4', allFilesMeta: mainMeta([video(0), audio(1, { codec_name: 'pcm_bluray' }), audio(2, { codec_name: 'pcm_dvd' }), subtitle(3, { codec_name: 'dvb_subtitle' }), subtitle(4, { codec_name: 'mov_text' }), subtitle(5), data(6), attachment(7)]), copyFileStreams: mainCfs([0, 1, 2, 3, 4, 5, 6, 7]), params: { outFormat: 'mp4' } },
  { name: 'codec cases mpegts', allFilesMeta: mainMeta([video(0), audio(1, { codec_name: 'pcm_bluray' }), audio(2, { codec_name: 'pcm_dvd' }), subtitle(3, { codec_name: 'dvb_subtitle' }), subtitle(4, { codec_name: 'mov_text' }), subtitle(5, { codec_name: 'webvtt' })]), copyFileStreams: mainCfs([0, 1, 2, 3, 4, 5]), params: { outFormat: 'mpegts' } },
  { name: 'codec cases matroska', allFilesMeta: mainMeta([video(0), audio(1, { codec_name: 'pcm_dvd' }), audio(2, { codec_name: 'pcm_s16le', sample_rate: '44100' }), subtitle(3, { codec_name: 'mov_text' }), subtitle(4, { codec_name: 'dvb_subtitle' })]), copyFileStreams: mainCfs([0, 1, 2, 3, 4]), params: { outFormat: 'matroska' } },
  { name: 'codec cases mov pcm_dvd', allFilesMeta: mainMeta([audio(0, { codec_name: 'pcm_dvd' })]), copyFileStreams: mainCfs([0]), params: { outFormat: 'mov' } },
  { name: 'codec cases mkv pcm_dvd', allFilesMeta: mainMeta([audio(0, { codec_name: 'pcm_dvd' })]), copyFileStreams: mainCfs([0]), params: { outFormat: 'mkv' } },
  { name: 'codec cases dv', allFilesMeta: mainMeta([video(0, { codec_name: 'dvvideo' }), audio(1, { codec_name: 'pcm_s16le', sample_rate: '44100' }), audio(2, { codec_name: 'pcm_s16le', sample_rate: '48000' }), audio(3, { codec_name: 'pcm_s24le', sample_rate: '44100' })]), copyFileStreams: mainCfs([0, 1, 2, 3]), params: { outFormat: 'dv' } },
  { name: 'codec cases webm', allFilesMeta: mainMeta([video(0, { codec_name: 'vp9' }), subtitle(1, { codec_name: 'subrip' }), subtitle(2, { codec_name: 'webvtt' }), audio(3, { codec_name: 'opus' })]), copyFileStreams: mainCfs([0, 1, 2, 3]), params: { outFormat: 'webm' } },
  { name: 'codec cases srt', allFilesMeta: mainMeta([subtitle(0), subtitle(1, { codec_name: 'ass' }), subtitle(2, { codec_name: 'mov_text' }), audio(3)]), copyFileStreams: mainCfs([0, 1, 2, 3]), params: { outFormat: 'srt' } },
  { name: 'codec cases ass', allFilesMeta: mainMeta([subtitle(0), subtitle(1, { codec_name: 'webvtt' })]), copyFileStreams: mainCfs([0, 1]), params: { outFormat: 'ass' } },
  { name: 'codec cases webvtt', allFilesMeta: mainMeta([subtitle(0), subtitle(1, { codec_name: 'subrip' })]), copyFileStreams: mainCfs([0, 1]), params: { outFormat: 'webvtt' } },
  { name: 'flac whole file needFlac false', allFilesMeta: mainMeta([audio(0, { codec_name: 'flac', codec_tag_string: 'fLaC' })], mp4Format({ format_name: 'flac' })), copyFileStreams: mainCfs([0]), segments: [], params: { outFormat: 'flac' } },
  { name: 'flac cut needFlac true', allFilesMeta: mainMeta([audio(0, { codec_name: 'flac' }), audio(1, { codec_name: 'aac' })], mp4Format({ format_name: 'flac' })), copyFileStreams: mainCfs([0, 1]), params: { outFormat: 'flac' } },
  { name: 'flac cut other audio codec', allFilesMeta: mainMeta([audio(0, { codec_name: 'vorbis' })]), copyFileStreams: mainCfs([0]), params: { outFormat: 'flac' } },
  { name: 'codec no name', allFilesMeta: mainMeta([{ index: 0, codec_type: 'audio' }, { index: 1, codec_type: 'subtitle' }, { index: 2, codec_type: 'video' }]), copyFileStreams: mainCfs([0, 1, 2]), params: { outFormat: 'mp4' } },
  { name: 'custom out dir', params: { customOutDir: '{TMP}/custom', outputDir: '{TMP}/custom' } },
  { name: 'deep out dir', cutFileNames: ['deep/er/seg0.mp4'] },
  { name: 'unicode out name', cutFileNames: ['ség 号-\'".mp4'] },
  { name: 'multiple segments', segments: [{ start: 1, end: 2, originalIndex: 0, name: 'a' }, { start: 5, end: 8, originalIndex: 1 }, { start: 0, end: 10, originalIndex: 2 }], cutFileNames: ['a.mp4', 'b.mp4', 'c.mp4'], params: { keyframeCut: false } },
  { name: 'skipped existing file no overwrite', hook: { enableOverwriteOutput: false }, existing: ['{TMP}/out/seg0.mp4'] },
  { name: 'existing file with overwrite', existing: ['{TMP}/out/seg0.mp4'] },
  { name: 'empty streamIds entry filtered', allFilesMeta: mainMeta([V0, A1]), copyFileStreams: [{ path: IN(), streamIds: [] }, { path: IN(), streamIds: [1] }], paramsByFile: [{ path: IN(), paramsByStream: [[1, { disposition: 'forced' }]], metadata: {} }] },
  { name: 'all entries empty throws', copyFileStreams: [{ path: IN(), streamIds: [] }] },
  { name: 'unknown stream invariant', copyFileStreams: mainCfs([0, 99]) },
  { name: 'no out format throws', params: { outFormat: null } },
  { name: 'whole file no names', segments: [], params: { outFormat: null } },
];

const smartVideo = (extra: Json = {}) => video(0, { time_base: '1/90000', bit_rate: '8000000', has_b_frames: 3, ...extra });
const smartMeta = (videoExtra: Json = {}): AllMeta => ({ [IN()]: meta([smartVideo(videoExtra), audio(1), subtitle(2), thumbnail(3), data(4)]) });
const smartCfs = (streamIds = [0, 1, 2, 3, 4]): StreamEntry[] => [{ path: IN(), streamIds }];
const parts = { lossless: [video(0, { time_base: '1/15360' }), audio(1), subtitle(2), thumbnail(3), data(4)], encoded: [video(0, { time_base: '1/15360' }), audio(1), subtitle(2), thumbnail(3), data(4)] };
const smart = (c: CutCase): CutCase => ({ ...c, hook: { isEncoding: true, ...c.hook }, params: { outFormat: 'mp4', detectedFps: 25, ...c.params } });
const S = (s: Partial<SegmentScript>) => [s];

/** Built per run: the paths depend on the temp dir. */
const smartCases = (): CutCase[] => [
  smart({ name: 'exact keyframe lossless only', segments: [{ start: 5, end: 9, originalIndex: 0 }], copyFileStreams: smartCfs(), allFilesMeta: smartMeta(), scripts: S({ k10: [0, 5, 7], b10: [5] }) }),
  smart({ name: 'between keyframes encode and concat', segments: [{ start: 5.5, end: 9, originalIndex: 0 }], copyFileStreams: smartCfs(), allFilesMeta: smartMeta(), scripts: S({ k10: [5, 7], b10: [5], ...parts }) }),
  smart({ name: 'encoded part missing stream', segments: [{ start: 5.5, end: 9, originalIndex: 0 }], copyFileStreams: smartCfs(), allFilesMeta: smartMeta(), scripts: S({ k10: [5, 7], b10: [5], lossless: parts.lossless, encoded: parts.encoded.slice(0, 2) }) }),
  smart({ name: 'encoded part different type', segments: [{ start: 5.5, end: 9, originalIndex: 0 }], copyFileStreams: smartCfs(), allFilesMeta: smartMeta(), scripts: S({ k10: [5, 7], b10: [5], lossless: parts.lossless, encoded: parts.encoded.map((s, i) => (i === 1 ? audio(1, { codec_name: 'mp3' }) : s)) }) }),
  smart({ name: 'whole part between keyframes', segments: [{ start: 5.5, end: 6, originalIndex: 0 }], copyFileStreams: smartCfs(), allFilesMeta: smartMeta(), scripts: S({ k10: [5, 7], b10: [5] }) }),
  smart({ name: 'next keyframe in wide window', segments: [{ start: 5.5, end: 9, originalIndex: 0 }], copyFileStreams: smartCfs(), allFilesMeta: smartMeta(), scripts: S({ k10: [5], k60: [5, 7.5], b10: [5], ...parts }) }),
  smart({ name: 'seek keyframe in wide window', segments: [{ start: 5.5, end: 9, originalIndex: 0 }], copyFileStreams: smartCfs(), allFilesMeta: smartMeta(), scripts: S({ k10: [5, 7], b10: [], b60: [2], ...parts }) }),
  smart({ name: 'no seek keyframe', segments: [{ start: 5.5, end: 9, originalIndex: 0 }], copyFileStreams: smartCfs(), allFilesMeta: smartMeta(), scripts: S({ k10: [5, 7], b10: [], b60: [], ...parts }) }),
  smart({ name: 'from 0 lossless only', segments: [{ start: 0, end: 9, originalIndex: 0 }], copyFileStreams: smartCfs(), allFilesMeta: smartMeta(), scripts: S({ k10: [0, 5, 7], b10: [5] }) }),
  smart({ name: 'no keyframe error', segments: [{ start: 5.5, end: 9, originalIndex: 0 }], copyFileStreams: smartCfs(), allFilesMeta: smartMeta(), scripts: S({ k10: [5], k60: [1, 5], b10: [5] }) }),
  smart({ name: 'fps unknown error', segments: [{ start: 5.5, end: 9, originalIndex: 0 }], copyFileStreams: smartCfs(), allFilesMeta: smartMeta(), params: { detectedFps: undefined }, scripts: S({ k10: [5, 7], b10: [5], ...parts }) }),
  smart({ name: 'fps zero error', segments: [{ start: 5.5, end: 9, originalIndex: 0 }], copyFileStreams: smartCfs(), allFilesMeta: smartMeta(), params: { detectedFps: 0 }, scripts: S({ k10: [5, 7], b10: [5], ...parts }) }),
  smart({ name: 'no bitrate estimated from size', segments: [{ start: 5.5, end: 9, originalIndex: 0 }], copyFileStreams: smartCfs(), allFilesMeta: smartMeta({ bit_rate: undefined }), params: { fileDuration: 10 }, scripts: S({ k10: [5, 7], b10: [5], ...parts }) }),
  smart({ name: 'no bitrate no duration error', segments: [{ start: 5.5, end: 9, originalIndex: 0 }], copyFileStreams: smartCfs(), allFilesMeta: smartMeta({ bit_rate: undefined }), params: { fileDuration: undefined }, scripts: S({ k10: [5, 7], b10: [5], ...parts }) }),
  smart({ name: 'two video streams error', copyFileStreams: smartCfs(), allFilesMeta: smartMeta(), segments: [{ start: 5.5, end: 9, originalIndex: 0 }], scripts: S({ k10: [5, 7], b10: [5], ...parts }) }),
  smart({ name: 'only non-video error', copyFileStreams: smartCfs([1, 2, 3]), allFilesMeta: smartMeta(), segments: [{ start: 5.5, end: 9, originalIndex: 0 }], scripts: S({ k10: [5, 7], b10: [5] }) }),
  smart({ name: 'no timebase error', copyFileStreams: smartCfs(), allFilesMeta: smartMeta({ time_base: undefined }), segments: [{ start: 5.5, end: 9, originalIndex: 0 }], scripts: S({ k10: [5, 7], b10: [5], ...parts }) }),
  smart({ name: 'no timebase whole part error', copyFileStreams: smartCfs(), allFilesMeta: smartMeta({ time_base: undefined }), segments: [{ start: 5.5, end: 6, originalIndex: 0 }], scripts: S({ k10: [5, 7], b10: [5] }) }),
  smart({ name: 'chapters and metadata on merge', segments: [{ start: 5.5, end: 9, originalIndex: 0 }], copyFileStreams: smartCfs(), allFilesMeta: smartMeta(), params: { preserveMetadataOnMerge: true, outFormat: 'mkv', movFastStart: false }, chapters: [{ start: 5.5, end: 9, name: 'Seg' }, { start: 9, end: 10 }], scripts: S({ k10: [5, 7], b10: [5], ...parts }) }),
  smart({ name: 'av1 with params and rotation', segments: [{ start: 5.5, end: 9, originalIndex: 0 }], copyFileStreams: smartCfs(), allFilesMeta: smartMeta({ codec_name: 'av1' }), params: { rotation: 90, ffmpegExperimental: true, preserveMetadata: 'none', preserveChapters: false }, paramsByFile: [{ path: IN(), paramsByStream: [[1, { disposition: 'forced', tag: 'mp4a' }], [0, { metadata: { title: 'v' } }]], metadata: { a: 'b' } }], hook: { outputPlaybackRate: 2, cutFromAdjustmentFrames: 1 }, scripts: S({ k10: [5, 7], b10: [5], ...parts }) }),
  smart({ name: 'multiple segments', segments: [{ start: 5.5, end: 9, originalIndex: 0 }, { start: 20, end: 22, originalIndex: 1 }, { start: 0, end: 3, originalIndex: 2 }], cutFileNames: ['a.mp4', 'b.mp4', 'c.mp4'], copyFileStreams: smartCfs(), allFilesMeta: smartMeta(), params: { fileDuration: 30 }, scripts: [{ k10: [5, 7], b10: [5], ...parts }, { k10: [5, 7], k60: [20, 21], b10: [5], b60: [20], ...parts }, {}] }),
  smart({ name: 'custom out dir and skipped encode path', segments: [{ start: 5.5, end: 9, originalIndex: 0 }], copyFileStreams: smartCfs(), allFilesMeta: smartMeta(), params: { customOutDir: '{TMP}/custom', outputDir: '{TMP}/custom' }, hook: { enableOverwriteOutput: false }, existing: ['{TMP}/custom/video-smartcut-segment-encode-0.mp4'], scripts: S({ k10: [5, 7], b10: [5], ...parts }) }),
  smart({ name: 'existing final skipped', segments: [{ start: 5.5, end: 9, originalIndex: 0 }], copyFileStreams: smartCfs(), allFilesMeta: smartMeta(), hook: { enableOverwriteOutput: false }, existing: ['{TMP}/out/seg0.mp4'], scripts: S({ k10: [5, 7], b10: [5], ...parts }) }),
  smart({ name: 'outFormat mov', segments: [{ start: 5.5, end: 9, originalIndex: 0 }], copyFileStreams: smartCfs(), allFilesMeta: smartMeta(), cutFileNames: ['seg0.mov'], params: { outFormat: 'mov' }, scripts: S({ k10: [5, 7], b10: [5], ...parts }) }),
  smart({ name: 'startTime offset', startTime: '1.5', segments: [{ start: 5.5, end: 9, originalIndex: 0 }], copyFileStreams: smartCfs(), allFilesMeta: smartMeta(), scripts: S({ k10: [5, 7], b10: [5], ...parts }) }),
  smart({ name: 'lossy libx264', hook: { lossyMode: { videoEncoder: 'libx264' } }, segments: [{ start: 5.5, end: 9, originalIndex: 0 }], copyFileStreams: smartCfs(), allFilesMeta: smartMeta(), scripts: S({ b10: [5] }) }),
  smart({ name: 'lossy libsvtav1 custom bitrate', hook: { lossyMode: { videoEncoder: 'libsvtav1' }, encCustomBitrate: 10000 }, segments: [{ start: 5.5, end: 9, originalIndex: 0 }], copyFileStreams: smartCfs(), allFilesMeta: smartMeta({ codec_name: 'hevc', has_b_frames: 0 }), scripts: S({}) }),
  smart({ name: 'lossy libx265 from 0', hook: { lossyMode: { videoEncoder: 'libx265' } }, segments: [{ start: 0, end: 9, originalIndex: 0 }], copyFileStreams: smartCfs(), allFilesMeta: smartMeta(), scripts: S({ b10: [0] }) }),
  smart({ name: 'lossy existing final skipped', hook: { lossyMode: { videoEncoder: 'libx264' }, enableOverwriteOutput: false }, segments: [{ start: 5.5, end: 9, originalIndex: 0 }], copyFileStreams: smartCfs(), allFilesMeta: smartMeta(), existing: ['{TMP}/out/seg0.mp4'], scripts: S({}) }),
];
/** `{TMP}` placeholders are filled per run (the temp dir is only known at runtime). */
const fill = (o: unknown, t: string): unknown => JSON.parse(JSON.stringify(o).replaceAll('{TMP}', t)) as unknown;

// ───────────────────────── concat ─────────────────────────

interface ConcatCase {
  name: string;
  hook?: Partial<HookParams>;
  paths: string[];
  outDir?: string;
  outPath: string;
  metadataFromPath: string;
  includeAllStreams: boolean;
  streams: Json[];
  outFormat?: string;
  ffmpegExperimental?: boolean;
  preserveMovData?: boolean;
  movFastStart?: boolean;
  chapters?: Chap[];
  preserveMetadataOnMerge?: boolean;
  videoTimebase?: number;
  existing?: string[];
  now?: number;
  /** concatCutSegments: per-segment probe replies and chapter names */
  chapterNames?: (string | undefined)[];
  metas?: Meta[];
}

async function runConcat(c: ConcatCase, mode: 'concatFiles' | 'concatCutSegments'): Promise<Json> {
  const customOutDir = path.join(tmp, 'custom');
  const restore = await resetCase(c.existing ?? [], c.now ?? NOW);
  probe = { startTime: '0', packets: [], metas: [...(c.metas ?? []), ...(c.metas ? [c.metas[0]!] : [])] };
  const hook = baseHook(c.hook);
  const concatParams = {
    paths: c.paths, outDir: c.outDir, outPath: c.outPath, metadataFromPath: c.metadataFromPath, includeAllStreams: c.includeAllStreams, streams: c.streams, outFormat: c.outFormat,
    ffmpegExperimental: c.ffmpegExperimental ?? false, onProgress: () => undefined, preserveMovData: c.preserveMovData ?? false, movFastStart: c.movFastStart ?? true,
    chapters: c.chapters, preserveMetadataOnMerge: c.preserveMetadataOnMerge ?? false, videoTimebase: c.videoTimebase,
  };
  const out: Json = {
    name: c.name, mode, filePath: hook.filePath, hook: { enableOverwriteOutput: hook.enableOverwriteOutput },
    params: { ...concatParams, outFormat: c.outFormat ?? null, chapters: c.chapters ?? null, videoTimebase: c.videoTimebase ?? null, outDir: c.outDir ?? null },
    chapterNames: c.chapterNames ?? null, metas: c.metas ?? null, customOutDir,
    existing: c.existing ?? [], now: c.now ?? NOW, cwd: process.cwd(),
  };
  const ops = (await loadHook())(hook);
  // precise Map/ffprobe types on the hook; the scripted values are JSON-shaped
  Object.assign(out, { result: mode === 'concatFiles' ? await ops.concatFiles(concatParams as never) : await ops.concatCutSegments({
    customOutDir, outFormat: c.outFormat, segmentPaths: c.paths, ffmpegExperimental: c.ffmpegExperimental ?? false, onProgress: () => undefined, preserveMovData: c.preserveMovData ?? false,
    movFastStart: c.movFastStart ?? true, chapterNames: c.chapterNames, preserveMetadataOnMerge: c.preserveMetadataOnMerge ?? false, mergedOutFilePath: c.outPath,
  } as never) });
  restore();
  Object.assign(out, { calls: [...ffCalls], lastCommands: [...lastCommands], chaptersWrites: [...chaptersWrites] });
  return out;
}

const segA = '{TMP}/out/seg a.mp4';
const segB = '{TMP}/out/ség,日.mp4';
const merged = '{TMP}/out/merged.mp4';
const concatStreams = [video(0), audio(1), audio(2, { codec_name: 'ac3', disposition: { default: 0, comment: 1 } }), subtitle(3, { codec_name: 'mov_text' }), video(4, { codec_name: 'mjpeg', disposition: { attached_pic: 1 } })];

/** Built per run: the paths depend on the temp dir. */
const concatCases = (): ConcatCase[] => [
  { name: 'default streams only', paths: [segA, segB], outPath: merged, metadataFromPath: segA, includeAllStreams: false, streams: concatStreams, outFormat: 'mp4' },
  { name: 'all streams', paths: [segA, segB], outPath: merged, metadataFromPath: segA, includeAllStreams: true, streams: concatStreams, outFormat: 'mp4' },
  { name: 'preserve metadata on merge', paths: [segA, segB], outPath: merged, metadataFromPath: segA, includeAllStreams: false, streams: concatStreams, outFormat: 'mp4', preserveMetadataOnMerge: true },
  { name: 'chapters', paths: [segA, segB], outPath: merged, outDir: '{TMP}/out', metadataFromPath: segA, includeAllStreams: true, streams: concatStreams, outFormat: 'mkv', chapters: [{ start: 0, end: 3, name: 'First' }, { start: 3, end: 6.5 }] },
  { name: 'chapters + metadata', paths: [segA, segB], outPath: merged, outDir: '{TMP}/out', metadataFromPath: segA, includeAllStreams: false, streams: concatStreams, outFormat: 'mov', chapters: [{ start: 0, end: 3, name: '' }], preserveMetadataOnMerge: true, videoTimebase: 90000, ffmpegExperimental: true },
  { name: 'no out format', paths: [segA, segB], outPath: merged, metadataFromPath: segA, includeAllStreams: true, streams: concatStreams },
  { name: 'webm flags', paths: [segA], outPath: merged, metadataFromPath: segA, includeAllStreams: true, streams: concatStreams, outFormat: 'webm', movFastStart: false },
  { name: 'mov flags', paths: [segA], outPath: merged, metadataFromPath: segA, includeAllStreams: true, streams: [subtitle(0, { codec_name: 'subrip' }), audio(1, { codec_name: 'flac' })], outFormat: 'mov', preserveMovData: true, movFastStart: false },
  { name: 'audio only streams', paths: [segA], outPath: merged, metadataFromPath: segA, includeAllStreams: false, streams: [audio(0), audio(1)], outFormat: 'mp4' },
  { name: 'quoted relative paths', paths: ["rel/it's a.mp4", 'rel/ünï "q".mp4', '/abs/../x.mp4'], outPath: merged, metadataFromPath: segA, includeAllStreams: true, streams: concatStreams, outFormat: 'mp4' },
  { name: 'skipped existing', paths: [segA], outPath: merged, metadataFromPath: segA, includeAllStreams: true, streams: concatStreams, outFormat: 'mp4', hook: { enableOverwriteOutput: false }, existing: [merged] },
];

/** Built per run: the paths depend on the temp dir. */
const concatCutCases = (): ConcatCase[] => [
  { name: 'two segments with names', paths: [segA, segB], outPath: merged, metadataFromPath: segA, includeAllStreams: true, streams: [], outFormat: 'mp4', chapterNames: ['Part one', undefined], metas: [meta([], mp4Format({ duration: '3.250000' })), meta([], mp4Format({ duration: '4.5' }))] },
  { name: 'no chapter names', paths: [segA], outPath: merged, metadataFromPath: segA, includeAllStreams: true, streams: [], outFormat: 'mkv', metas: [meta(concatStreams, mp4Format({ duration: '3.250000' }))] },
  { name: 'metadata on merge', paths: [segA, segB], outPath: merged, metadataFromPath: segA, includeAllStreams: true, streams: [], outFormat: 'mp4', chapterNames: ['a', 'b'], metas: [meta(concatStreams.slice(0, 2), mp4Format({ duration: '2' })), meta([], mp4Format({ duration: '2' }))], preserveMetadataOnMerge: true },
  { name: 'no out format', paths: [segA], outPath: merged, metadataFromPath: segA, includeAllStreams: true, streams: [], chapterNames: ['x'], metas: [meta([], mp4Format({ duration: '1' }))] },
  { name: 'skipped existing', paths: [segA], outPath: merged, metadataFromPath: segA, includeAllStreams: true, streams: [], outFormat: 'mp4', chapterNames: ['x'], metas: [meta([], mp4Format({ duration: '1' }))], hook: { enableOverwriteOutput: false }, existing: [merged] },
];

// ───────────────────────── extraction, html5ify, misc ─────────────────────────

async function runMisc(name: string, fn: (ops: FfmpegOperations) => Promise<unknown>, hookExtra: Partial<HookParams> = {}, isMac = false, options: { existing?: string[]; metas?: unknown[] } = {}): Promise<Json> {
  const hook = baseHook(hookExtra);
  const restore = await resetCase(options.existing ?? [], NOW);
  probe = { startTime: '0', packets: [], metas: options.metas ?? [] };
  let result: unknown;
  let error: Record<string, string> | undefined;
  try {
    result = await fn((await loadHook(isMac))(hook));
  } catch (err) {
    error = errorInfo(err);
  }
  restore();
  return { name, isMac, filePath: hook.filePath, hook: { enableOverwriteOutput: hook.enableOverwriteOutput, ffmpegHwaccel: hook.ffmpegHwaccel }, existing: options.existing ?? [], calls: [...ffCalls], lastCommands: [...lastCommands], result, error };
}

const durationJson = () => (getDurationReply === undefined ? null : Number.isNaN(getDurationReply) ? 'NaN' : getDurationReply);

describe('export', () => {
  it('generates', async () => {
    // LosslessCut initializes i18next before anything calls `t()`; without resources `t(key)` then returns the key
    const i18n = (await import('i18next')).default;
    await i18n.init({ lng: 'en', fallbackLng: false, resources: {} });
    // fresh module graph on purpose (stub installation above happens after the static imports)
    const streamsMod = await import(`${R}/util/streams.ts`);
    const progressMod = await import(`${LLC}/src/main/progress.ts`);
    const mainFfmpeg = await import(`${LLC}/src/main/ffmpeg.ts`);
    const outFormats = (await import(`${R}/outFormats.ts`)).default as Record<string, string>;
    getFfCommandLine = mainFfmpeg.getFfCommandLine;
    // the hook logs concat commands through its own `getFfCommandLine` (destructured from the stub at import)
    ffmpegStubs.getFfCommandLine = mainFfmpeg.getFfCommandLine;
    const fillAll = (o: unknown) => fill(o, tmp);

    const cutMultiple = [];
    for (const c of losslessCases()) cutMultiple.push(fillAll(await runCut(fill(c, tmp) as CutCase)));
    const smartCut = [];
    for (const c of smartCases()) smartCut.push(fillAll(await runCut(fill(c, tmp) as CutCase)));

    const concatFiles = [];
    for (const c of concatCases()) concatFiles.push(fillAll(await runConcat(fill(c, tmp) as ConcatCase, 'concatFiles')));
    const concatCutSegments = [];
    for (const c of concatCutCases()) concatCutSegments.push(fillAll(await runConcat(fill(c, tmp) as ConcatCase, 'concatCutSegments')));

    const extractStreams = [];
    const extractAll: Json[] = [
      video(0), audio(1, { codec_name: 'mp3' }), audio(2, { codec_name: 'opus' }), audio(3, { codec_name: 'vorbis' }), audio(4, { codec_name: 'eac3' }), audio(5, { codec_name: 'm4a' }), audio(6, { codec_name: 'aac' }),
      subtitle(7), subtitle(8, { codec_name: 'mov_text' }), subtitle(9, { codec_name: 'dvb_subtitle' }), video(10, { codec_name: 'hevc' }), video(11, { codec_name: 'jpeg', codec_tag_string: 'jpeg', codec_tag: '0x6a706567' }), video(12, { codec_name: 'png', codec_tag_string: 'png' }),
      video(13, { codec_name: 'vp9' }), data(14), attachment(15), attachment(16, { codec_name: undefined, tags: { filename: 'cover.JPG' } }), attachment(17, { codec_name: undefined, tags: { filename: 'weird.tt:f' } }),
      attachment(18, { codec_name: undefined }), attachment(19, { codec_name: undefined, tags: { filename: '.hidden' } }), attachment(20, { codec_name: 'otrf', tags: {} }), { index: 21, codec_type: 'xyz' },
      { index: 22, codec_name: 'srt', codec_type: 'subtitle' }, { index: 23, codec_type: 'audio' },
    ];
    const extract = (customOutDir: string | undefined, streams: Json[]) => async (ops: FfmpegOperations) => ops.extractStreams({ customOutDir, streams: streams as never[] });
    const firstOut = '{TMP}/in/video-stream-0-video-h264.mp4';
    for (const [name, customOutDir, streams, hookExtra, existing] of [
      ['all codecs overwrite', undefined, extractAll, {}, []],
      ['first exists no overwrite', undefined, extractAll, { enableOverwriteOutput: false }, [firstOut]],
      ['first exists overwrite on', undefined, extractAll, {}, [firstOut]],
      ['attachment exists no overwrite', undefined, extractAll, { enableOverwriteOutput: false }, ['{TMP}/in/video-stream-15-attachment-ttf.ttf']],
      ['custom out dir', '{TMP}/custom', [attachment(0), video(1), video(2, { codec_name: 'png' })], {}, []],
      ['only unknown types', undefined, [{ index: 0, codec_type: 'zzz' }, { index: 1, codec_type: 'unknown' }], {}, []],
    ] as const) {
      const r = await runMisc(name, extract(customOutDir === undefined ? undefined : fill(customOutDir, tmp), streams), hookExtra, false, { existing: fill(existing, tmp) as string[] });
      Object.assign(r, { streams, customOutDir: customOutDir ?? null });
      extractStreams.push(fillAll(r));
    }

    const fixOut = path.join(OUT(), 'x-reformatted.webm');
    const fixInvalidDuration = [fillAll(await runMisc('fix', (ops) => ops.fixInvalidDuration({ filePath: IN(), outPath: fixOut, onProgress: () => undefined })))];
    Object.assign(fixInvalidDuration[0]!, { filePath: IN(), outPath: fixOut });
    const decimate = [];
    for (const [name, n, fps, fileName] of [['defaults', 1, 20, 'x-decimated.mp4'], ['nth', 30, 29.97002997, 'y.mp4'], ['fractional', 2.5, 1000.5, 'z.mp4']] as const) {
      const outPath = path.join(OUT(), fileName);
      const d = fillAll(await runMisc(name, (ops) => ops.decimate({ filePath: IN(), outPath, n, fps })));
      decimate.push(Object.assign(d, { filePath: IN(), outPath, n, fps }));
    }

    const html5ify = [];
    const modes = ['fastest', 'fast-audio-remux', 'fast-audio', 'fast', 'slow', 'slow-audio', 'slowest'] as const;
    const metaOk = meta([video(0), audio(1, { channel_layout: '4 channels (UNSD+UNSD+UNSD+UNSD)', channels: 4 }), audio(2, { channel_layout: '2 channels (BL+BR)', channels: 4 })]);
    const metaDiff = meta([video(0), audio(1, { channel_layout: '4 channels (UNSD+UNSD+UNSD+UNSD)', channels: 4 }), audio(2, { channels: 2 })]);
    const metaPlain = meta([video(0), audio(1), audio(2)]);
    const metaNoAudio = meta([video(0)]);
    const html5 = (customOutDir: string | undefined, speed: string, hasAudio: boolean, hasVideo: boolean) => async (ops: FfmpegOperations) =>
      ops.html5ify({ customOutDir, filePath: IN(), speed: speed as never, hasAudio, hasVideo, onProgress: () => undefined });
    for (const isMac of [false, true]) {
      for (const speed of modes) {
        for (const [hasAudio, hasVideo] of [[true, true], [true, false], [false, true], [false, false]]) {
          const hwaccel = speed === 'slow' || speed === 'slowest' ? 'videotoolbox' : 'none';
          const r = await runMisc(`${speed} a=${hasAudio} v=${hasVideo}`, html5(undefined, speed, hasAudio, hasVideo), { ffmpegHwaccel: hwaccel }, isMac, { metas: [metaOk] });
          Object.assign(r, { speed, hasAudio, hasVideo, probeMeta: metaOk, probeFailed: false, customOutDir: null, duration: durationJson() });
          html5ify.push(fillAll(r));
        }
      }
    }
    for (const [name, probeMeta, isMac, speed, customOutDir] of [
      ['different channel counts', metaDiff, true, 'fast-audio', undefined], ['plain layouts', metaPlain, false, 'slowest', undefined], ['no audio streams', metaNoAudio, true, 'slow-audio', undefined],
      ['probe fails', null, true, 'slowest', undefined], ['fastest custom out dir', metaOk, false, 'fastest', '{TMP}/custom'], ['custom out dir', metaPlain, true, 'slow', '{TMP}/custom'],
    ] as const) {
      const r = await runMisc(name, html5(customOutDir === undefined ? undefined : fill(customOutDir, tmp), speed, true, true), {}, isMac, { metas: [probeMeta ?? { garbage: true }] });
      Object.assign(r, { speed, hasAudio: true, hasVideo: true, probeMeta: probeMeta ?? null, probeFailed: probeMeta === null, customOutDir: customOutDir ?? null, duration: durationJson() });
      html5ify.push(fillAll(r));
    }

    const html5ifyDummy = [];
    for (const [name, duration, customOutDir] of [['known duration', 12.5, undefined], ['unknown duration', undefined, undefined], ['NaN duration', Number.NaN, undefined]] as const) {
      getDurationReply = duration;
      const outPath = path.join(customOutDir ?? OUT(), 'dummy.mkv');
      const r = await runMisc(name, (ops) => ops.html5ifyDummy({ filePath: IN(), outPath, onProgress: () => undefined }), {}, false, {});
      Object.assign(r, { outPath, duration: durationJson() });
      html5ifyDummy.push(fillAll(r));
    }
    getDurationReply = undefined;

    // ───────────────────────── pure functions ─────────────────────────
    const allCodecs: Json[] = [
      video(0), video(1, { codec_name: 'hevc' }), video(2, { codec_name: 'mpeg4' }), thumbnail(3), audio(4), audio(5, { codec_name: 'pcm_bluray' }), audio(6, { codec_name: 'pcm_dvd' }), audio(7, { codec_name: 'pcm_s16le', sample_rate: '44100' }), audio(8, { codec_name: 'pcm_s16le', sample_rate: '48000' }),
      audio(9, { codec_name: 'flac' }), subtitle(10, { codec_name: 'subrip' }), subtitle(11, { codec_name: 'mov_text' }), subtitle(12, { codec_name: 'dvb_subtitle' }), subtitle(13, { codec_name: 'webvtt' }), subtitle(14, { codec_name: 'ass' }), subtitle(15, { codec_name: 'hdmv_pgs_subtitle' }),
      data(16), attachment(17), { index: 18, codec_type: 'video', codec_name: 'vp9', disposition: { default: 0, forced: 1, comment: 1 } }, { index: 19, codec_type: 'audio', disposition: {} },
    ];
    const mapStreams = [];
    for (const outFormat of [undefined, 'mp4', 'mov', 'ipod', 'ismv', 'mkv', 'matroska', 'webm', 'srt', 'ass', 'webvtt', 'mpegts', 'dv', 'flac', 'avi']) {
      for (const needFlac of [undefined, true, false]) {
        for (const manuallyCopyDisposition of [false, true]) {
          const allFilesMeta = { [IN()]: { streams: allCodecs } };
          const copyFileStreams = [{ path: IN(), streamIds: allCodecs.map((s) => s.index as number) }];
          const getVideoArgs = manuallyCopyDisposition ? ({ streamIndex, outputIndex }: { streamIndex: number; outputIndex: number }) => (streamIndex === 1 ? [`-c:${outputIndex}`, 'libx265', `-b:${outputIndex}`, '1234567'] : undefined) : undefined;
          mapStreams.push({ outFormat: outFormat ?? null, needFlac: needFlac ?? null, manuallyCopyDisposition, allFilesMeta, copyFileStreams: copyFileStreams.map((v) => ({ path: v.path, stream_ids: v.streamIds })), args: streamsMod.getMapStreamsArgs({ outFormat, allFilesMeta, copyFileStreams, manuallyCopyDisposition, getVideoArgs, needFlac }) });
        }
      }
    }
    for (const startIndex of [0, 3]) {
      const allFilesMeta = { [IN()]: { streams: allCodecs.slice(0, 3) }, [EXT()]: { streams: [audio(0)] } };
      const copyFileStreams = [{ path: IN(), streamIds: [2, 0] }, { path: EXT(), streamIds: [0] }];
      mapStreams.push({ outFormat: 'mp4', needFlac: null, manuallyCopyDisposition: false, startIndex, allFilesMeta, copyFileStreams: copyFileStreams.map((v) => ({ path: v.path, stream_ids: v.streamIds })), args: streamsMod.getMapStreamsArgs({ startIndex, outFormat: 'mp4', allFilesMeta, copyFileStreams }) });
    }

    const utilMac = await loadUtil(true);
    const utilOther = await loadUtil(false);
    fakeMain.isMac = false;
    vi.resetModules();
    const ffmpegMod = await import(`${R}/ffmpeg.ts`);
    const smartcutMod = await import(`${R}/smartcut.ts`);
    const mimeReplies: (string | null)[] = [null, 'video/x-matroska', 'video/webm', 'video/quicktime', 'video/3gpp2', 'video/3gpp', 'audio/x-m4a', 'audio/mp4', 'image/avif', 'image/heif', 'image/heif-sequence', 'image/heic', 'image/heic-sequence', 'video/x-m4v', 'video/mp4', 'image/x-canon-cr3', 'application/octet-stream'];
    const defaultOutFormat = [];
    for (const format_name of [undefined, '', 'avi', 'mov,mp4,m4a,3gp,3g2,mj2', 'matroska,webm', 'aac', 'mov , mp4', 'webm,matroska', 'mp4,mov', 'avi,mpeg', ',mov,mp4', 'ismv,mp4', 'mov,', '  ,  ']) {
      const sniffs = /^(mov|matroska|webm)$/.test((format_name ?? '').split(',').map((s) => s.trim()).filter(Boolean)[0] ?? '') && (format_name ?? '').split(',').map((s) => s.trim()).filter(Boolean).length > 1;
      for (const mime of sniffs ? mimeReplies : [null]) {
        mainApi.fileTypeFromFile = async () => (mime == null ? null : { ext: 'x', mime });
        const format = await ffmpegMod.getDefaultOutFormat({ filePath: '/x/y.mp4', fileMeta: { format: { format_name } as never } });
        defaultOutFormat.push({ format_name: format_name ?? null, mime, format: format ?? null });
      }
    }

    const pcm = (name: string) => audio(1, { codec_name: name });
    const recommended = ([
      [[video(0)], 'mp4'], [[video(0), pcm('pcm_s16le')], 'mp4'], [[pcm('adpcm_4xm')], 'mp4'], [[pcm('pcm_s16le')], 'mov'], [[pcm('flac')], 'mkv'], [[], undefined], [[pcm('pcm_vidc')], 'mp4'], [[{ index: 0, codec_type: 'audio' }], 'mp4'],
    ] as const).map(([streams, sourceFormat]) => ({ streams, sourceFormat: sourceFormat ?? null, result: ffmpegMod.mapRecommendedDefaultFormat({ streams: streams as never[], sourceFormat }) }));

    const iphoneTag = { 'com.apple.quicktime.make': 'Apple', 'com.apple.quicktime.model': 'iPhone 15 Pro' };
    const hevcV = video(0, { codec_name: 'hevc' });
    const iphoneHevc = ([
      [mp4Format({ tags: iphoneTag }), [hevcV]], [mp4Format({ tags: iphoneTag }), [video(0)]], [mp4Format({ tags: { 'com.apple.quicktime.make': 'Apple', 'com.apple.quicktime.model': 'iPad' } }), [hevcV]],
      [mp4Format({ tags: { 'com.apple.quicktime.model': 'iPhone 9' } }), [hevcV]], [mp4Format({ tags: { 'com.apple.quicktime.make': 'Apple' } }), [hevcV]], [mp4Format(), [hevcV]], [mp4Format({ tags: iphoneTag }), []],
    ] as const).map(([format, streams]) => ({ format, streams, result: ffmpegMod.isIphoneHevc(format as never, streams as never[]) }));
    const avc1 = { codec_tag: '0x31637661', codec_tag_string: 'avc1', pix_fmt: 'yuv422p10le' };
    const problematicAvc1 = ([
      ['mp4', [video(0, avc1)]], ['mov', [video(0, avc1)]], ['ipod', [video(0, avc1)]], ['mkv', [video(0, avc1)]], ['3gp', [video(0, avc1)]], [undefined, [video(0, avc1)]], ['mp4', [video(0, { ...avc1, pix_fmt: 'yuv420p' })]],
      ['mp4', [video(0, { ...avc1, codec_tag_string: 'avc3' })]], ['mp4', [video(0), video(1, avc1)]], ['mp4', []],
    ] as const).map(([outFormat, streams]) => ({ outFormat: outFormat ?? null, streams, result: ffmpegMod.isProblematicAvc1(outFormat, streams as never[]) }));

    const extensions = [];
    for (const isCustomFormatSelected of [undefined, false, true]) {
      for (const [outFormat, filePath] of [['mp4', '/a/b.MP4'], ['mov', '/a/b.mp4'], ['mov', '/a/b.MOV'], ['mov', '/a/b.mov'], ['mkv', '/a/b.mkv'], ['ipod', '/a/b.m4a'], ['ipod', '/a/b.aac'], ['matroska', '/a/b.webm'], ['mpegts', '/a/b.ts'], ['adts', '/a/b.m4a'], ['avi', '/a/b'], ['avi', '/a/.hidden'], ['avi', 'a.b/c.tar.gz'], ['avi', 'a.b/c'], ['avi', 'c:\\x\\y.MKV']] as const) {
        extensions.push({ isCustomFormatSelected: isCustomFormatSelected ?? null, outFormat, filePath, result: utilOther.getOutFileExtension({ isCustomFormatSelected, outFormat, filePath }), extensionForFormat: utilOther.getExtensionForFormat(outFormat) });
      }
    }

    const htmlDir = path.join(tmp, 'html');
    await mkdir(htmlDir);
    for (const e of ['b-html5ified-dummy.mkv', 'b-html5ified-slow-audio.mka', 'b-html5ified-slow.mkv', 'b-html5ified-x.mkv', 'b-html5ified-fast-audio-remux.mkv', 'other-html5ified-slowest.mp4', 'b-html5ified-fastest.mkv', 'c.mp4', 'b-html5ified-slowest.mp4']) await writeFile(path.join(htmlDir, e), '');
    const dirEntries = await readdir(htmlDir);
    const emptyDir = path.join(tmp, 'empty');
    await mkdir(emptyDir);
    const htmlDir2 = path.join(tmp, 'html2');
    await mkdir(htmlDir2);
    const entries2 = ['a-html5ified-dummy.mkv', 'a-html5ified-slow.mp4', 'a-html5ified-b-html5ified-fast.mkv', 'a-html5ified-.mkv', 'a-html5ified-dummy.old.mkv', 'a-html5ified-slow.mkv.bak'];
    for (const e of entries2) await writeFile(path.join(htmlDir2, e), '');
    const dirEntries2 = await readdir(htmlDir2);
    const findExisting = [];
    for (const [dir, entries, customOutDir, fp, u] of [
      [htmlDir, dirEntries, undefined, path.join(htmlDir, 'b.mp4'), utilMac],
      [htmlDir, await readdir(path.join(tmp, 'custom')), path.join(tmp, 'custom'), path.join(htmlDir, 'b.mp4'), utilOther],
      [emptyDir, [], undefined, path.join(emptyDir, 'b.mp4'), utilOther],
      [htmlDir2, dirEntries2, undefined, path.join(htmlDir2, 'a.mp4'), utilOther],
    ] as const) {
      findExisting.push({ dirEntries: entries, customOutDir: customOutDir ?? null, fp, isMac: u.isMac, result: (await u.findExistingHtml5FriendlyFile(fp, customOutDir)) ?? null });
    }

    const cwd = process.cwd();
    const pathsPure = [];
    /** Node's `join(undefined)` throws for some empty inputs: recorded instead of a value. */
    const attempt = (fn: () => unknown) => {
      try {
        return { result: fn() ?? null, error: null };
      } catch (err) {
        return { result: null, error: (err as Error).message };
      }
    };
    for (const u of [utilMac, utilOther]) {
      for (const [customOutDir, filePath] of [[undefined, '/a/b/c.mp4'], ['/o', '/a/b/c.mp4'], ['/o', undefined], [undefined, undefined], ['/o', ''], [undefined, ''], ['/o', 'b.mp4'], [undefined, 'b.mp4'], ['/o', '/a/b.tar.gz'], [undefined, '/a/b/'], ['/o', 'C:\\x\\y.mp4']] as const) {
        pathsPure.push({
          isMac: u.isMac, customOutDir: customOutDir ?? null, filePath: filePath ?? null,
          fileDir: attempt(() => u.getFileDir(filePath)), outDir: attempt(() => u.getOutDir(customOutDir, filePath)), outPath: attempt(() => u.getOutPath({ customOutDir, filePath, fileName: 'n x.mp4' })),
          suffixedFileName: attempt(() => u.getSuffixedFileName(filePath, 'suf-1')), suffixedOutPath: attempt(() => u.getSuffixedOutPath({ customOutDir, filePath, nameSuffix: 'suf-1' })),
          html5ified: Object.fromEntries(['fast-audio-remux', 'fast-audio', 'fast', 'slow', 'slow-audio', 'slowest'].map((m) => [m, attempt(() => u.getHtml5ifiedPath(customOutDir, filePath ?? '', m as never))])),
          resolveAbs: attempt(() => u.resolvePathIfNeeded('/x//y/../z')), resolveRel: attempt(() => u.resolvePathIfNeeded('r/s/../t.mp4')),
        });
      }
    }

    const progress = [];
    for (const line of [
      'frame=  123 fps= 45 q=-1.0 size=    1024kB time=00:00:12.34 bitrate= 678.9kbits/s speed=1.2x    ',
      'frame=    1 fps=0.0 q=-1.0 Lsize=      12 kB time=00:00:00.50 speed=0.123x    ',
      'size=  233422kB time=01:45:50.68 bitrate= 301.1kbits/s speed= 353x    ',
      'frame=  1 fps=0 q=-1.0 size=     1kB time=-00:00:06.46 speed=1x    ',
      'frame=  1 fps=0 q=-1.0 size= 1kB time=N/A speed=1x    ',
      'frame=  1 fps=0 q=-1.0 size= 1kB time=00:00:01 speed=1x    ',
      'frame=  1 fps=0 q=-1.0 size= 1kB time=00:00:99.99 speed=1x    ',
      'frame=  1 fps=0 q=-1.0 size= 1kB time=1:00:00.00 speed=1x    ',
      'Lsize=    1024kB time=00:01:00.00 bitrate=  0.1kbits/s speed=   1x',
      '[Parsed_blackdetect_0 @ 0x5581e0c2e540] black_start:1.5 black_end:2 black_duration:0.5',
      '', 'Press [q] to stop', 'frame= 1 fps=0 q=-1.0 size= 1kB time=00:00:01.00', 'x= 1 time=00:00:01.00 y=2', 'size=1kB time=00:00:01.00\tbitrate=1',
    ]) {
      for (const duration of [undefined, 0, -5, 10, 3661, 0.5]) {
        const customLines: string[] = [];
        let result: unknown;
        let error: string | undefined;
        try {
          result = progressMod.parseFfmpegProgressLine({ line, duration, customMatcher: (l) => customLines.push(l) });
        } catch (err) {
          error = (err as Error).message;
        }
        progress.push({ line, duration: duration ?? null, result: result ?? null, error: error ?? null, customLines });
      }
    }

    const commandLines = [];
    for (const args of [[], ['-hide_banner'], ['-hide_banner', '-i', '/a b/c.mp4', "it's.mp4", 'plain.mp4', '', 'café.mp4', '日本語.mp4', 'a#b[c].mp4', '-map', '0:0', 'a$b`c.mp4', 'x/y\\z.mp4', '"quoted".mp4', 'tab\there.mp4', 'new\nline.mp4', 'ümlaut.mp4', '0x31637661', 'a=b.mp4', 'ünï~.mp4', 'it\'s "q" $x.mp4'],
      ['a b', 'c"d', 'e&f', 'g|h', 'j^k', 'l<m', 'n>o', 'ünï'], ['ünï']]) {
      commandLines.push({ cmd: 'ffmpeg', args, posix: getFfCommandLine('ffmpeg', args) });
    }
    commandLines.push({ cmd: 'ffprobe', args: ['-of', 'json', '-show_chapters', '-show_format', '-show_entries', 'stream', '-i', '/p/a b.mp4', '-hide_banner'], posix: getFfCommandLine('ffprobe', ['-of', 'json', '-show_chapters', '-show_format', '-show_entries', 'stream', '-i', '/p/a b.mp4', '-hide_banner']) });

    // timestamps: real files, real utimes
    const inPath = IN();
    const outPath = path.join(OUT(), 'ts.mp4');
    await writeFile(outPath, 'x');
    const inAtime = 1600000000.25;
    const inMtime = 1600000001.75;
    await utimes(inPath, inAtime, inMtime);
    const timestamps = [];
    for (const [treatIn, treatOut] of [[true, true], [true, false], [false, true], [false, false], [true, null], [false, undefined]] as const) {
      for (const [cutFrom, cutTo, duration] of [[undefined, undefined, undefined], [10, 20, 50], [10, undefined, 50], [undefined, 20, 50], [10, 20, undefined], [-1.5, 2.5, 0], [0, 0, 0]] as const) {
        let error: string | undefined;
        try {
          await utilOther.transferTimestamps({ inPath, outPath, cutFrom, cutTo, duration, treatInputFileModifiedTimeAsStart: treatIn, treatOutputFileModifiedTimeAsStart: treatOut });
        } catch (err) {
          error = (err as Error).message;
        }
        const after = await stat(outPath);
        timestamps.push({ inAtime, inMtime, cutFrom: cutFrom ?? null, cutTo: cutTo ?? null, duration: duration ?? null, treatIn, treatOut: treatOut ?? null, atime: after.atimeMs / 1000, mtime: after.mtimeMs / 1000, error: error ?? null });
      }
    }
    await utimes(outPath, 1, 1);
    await utilOther.transferTimestamps({ inPath, outPath, duration: 5, treatInputFileModifiedTimeAsStart: true, treatOutputFileModifiedTimeAsStart: null });
    const untouched = await stat(outPath);

    // smartcut.ts directly, with scripted packet reads
    const needsSmartCutCases = [];
    for (const s of [
      { desiredCutFrom: 5, k10: [0, 5, 7], k60: [] }, { desiredCutFrom: 5.0000004, k10: [5], k60: [] }, { desiredCutFrom: 5.5, k10: [5, 7], k60: [] }, { desiredCutFrom: 5.5, k10: [5], k60: [7.5] },
      { desiredCutFrom: 5.5, k10: [5], k60: [5] }, { desiredCutFrom: 5.5, k10: [], k60: [] }, { desiredCutFrom: 5.5, k10: [], k60: [7, 6] }, { desiredCutFrom: 5.5, k10: [0, 1], k60: [1, 2, 3] },
    ] as const) {
      const pk10 = packets(s.k10, '0.5');
      const pk60 = packets(s.k60, '0.5');
      probe = { startTime: '0.5', packets: [pk10, pk60], metas: [] };
      let result: unknown;
      let error: string | undefined;
      try {
        result = await smartcutMod.needsSmartCut({ path: inPath, desiredCutFrom: s.desiredCutFrom, videoStream: { index: 0 } });
      } catch (err) {
        error = (err as Error).message;
      }
      needsSmartCutCases.push({ desiredCutFrom: s.desiredCutFrom, keyframes10: keyframeTimes(pk10, 0.5), keyframes60: keyframeTimes(pk60, 0.5), result: result ?? null, error: error ?? null });
    }
    const codecParamsCases = [];
    for (const [fileDuration, streams] of [
      [10, [video(0), audio(1)]], [10, [video(0, { bit_rate: undefined }), audio(1)]], [undefined, [video(0, { bit_rate: undefined })]], [10, [video(0), video(1)]], [10, [audio(0)]], [10, [video(0, { bit_rate: 'abc' })]],
      [10, [{ index: 0, codec_type: 'video' }]], [10, [thumbnail(0), video(1, { codec_name: 'av1', time_base: 'x' })]], [10, [video(0, { codec_name: 'av1', bit_rate: '1234567.9', time_base: '1/15360' })]],
    ] as const) {
      let result: unknown;
      let error: string | undefined;
      try {
        result = await smartcutMod.getCodecParams({ path: inPath, fileDuration, streams: streams as never[] });
      } catch (err) {
        error = (err as Error).message;
      }
      const r = result as { videoCodec: string; videoBitrate: number; videoTimebase: number | undefined } | undefined;
      codecParamsCases.push({ fileDuration: fileDuration ?? null, streams, fileSize: (await stat(inPath)).size, result: r ? { videoCodec: r.videoCodec, videoBitrate: r.videoBitrate, videoTimebase: r.videoTimebase ?? null } : null, error: error ?? null });
    }
    const chaptersCases = [];
    for (const c of [
      { chapterNames: ['Part one', undefined], useFileChapters: false, metas: [meta([], mp4Format({ duration: '3.250000' })), meta([], mp4Format({ duration: '4.5' }))] },
      { chapterNames: undefined, useFileChapters: false, metas: [meta([], mp4Format({ duration: '1' }))] },
      { chapterNames: ['seg a', 'ség'], useFileChapters: true, metas: [meta([], mp4Format({ duration: '10' }), [{ id: 0, time_base: '1/1000', start: 0, start_time: '0.5', end: 5000, end_time: '5', tags: { title: 'A' } }]), meta([video(0)], mp4Format({ duration: 'N/A' }))] },
      { chapterNames: ['seg a'], useFileChapters: true, metas: [meta([], mp4Format({ duration: '1' }), [{ id: 0, time_base: '1/1000', start: 0, end: 1000, tags: { title: 'A' } }])] },
      { chapterNames: ['a', 'b', 'c'], useFileChapters: false, metas: [meta([], mp4Format({ duration: '2' })), meta([], mp4Format({ duration: 'N/A' })), meta([], mp4Format({}))] },
      { chapterNames: ['a'], useFileChapters: true, metas: [meta([], mp4Format({ duration: '2' }), [{ id: 0, time_base: '1/1000', start: 0, start_time: '0.25', end: 1000, end_time: '1.5', tags: {} }, { id: 1, time_base: '1/1000', start: 0, start_time: '2', end: 1000, end_time: '3.5', tags: { title: 'B' } }])] },
    ]) {
      probe = { startTime: '0', packets: [], metas: c.metas.map((m) => ({ format: m.format, streams: m.streams, chapters: m.chapters })) };
      const paths = c.metas.map((_, i) => `/p/seg${i}.mp4`);
      let chapters: unknown;
      let error: string | undefined;
      try {
        chapters = await ffmpegMod.createChaptersFromSegments({ paths, defaultChapterNames: c.chapterNames, useFileChapters: c.useFileChapters });
      } catch (err) {
        error = (err as Error).message;
      }
      chaptersCases.push({ chapterNames: c.chapterNames ?? null, useFileChapters: c.useFileChapters, metas: c.metas, chapters: chapters ?? null, error: error ?? null });
    }

    const disposition = { default: 0, dub: 0, comment: 1, forced: 1 };
    writeFixture('export', {
      pure: {
        mapStreams,
        outFormats: { table: outFormats, lookups: ['ipod', 'mp4', 'nonexistent', 'mkvtimestamp_v2'].map((f) => [f, outFormats[f] ?? null]) },
        defaultOutFormat, recommended, iphoneHevc, problematicAvc1, extensions, findExisting, paths: pathsPure, resolve: [{ inPath: '/abs/../x', cwd, result: utilOther.resolvePathIfNeeded('/abs/../x') }, { inPath: 'rel/x.mp4', cwd, result: utilOther.resolvePathIfNeeded('rel/x.mp4') }],
        commandLines, progress, timestamps, timestampsDisabled: { atimeMs: untouched.atimeMs, mtimeMs: untouched.mtimeMs },
        needsSmartCut: needsSmartCutCases, codecParams: codecParamsCases, chapters: chaptersCases,
        activeDisposition: [{ disposition, result: streamsMod.getActiveDisposition(disposition) ?? null }, { disposition: {}, result: streamsMod.getActiveDisposition({}) ?? null }, { disposition: { attached_pic: 1, default: 1 }, result: streamsMod.getActiveDisposition({ attached_pic: 1, default: 1 }) ?? null }, { disposition: null, result: streamsMod.getActiveDisposition(undefined) ?? null }],
        movMatroska: [undefined, 'mp4', 'mov', 'ipod', 'ismv', '3gp', 'matroska', 'webm', 'mkv'].map((f) => ({ format: f ?? null, mov: streamsMod.isMov(f), matroska: streamsMod.isMatroska(f) })),
      },
      cutMultiple, smartCut, concatFiles, concatCutSegments, extractStreams, fixInvalidDuration, decimate, html5ify, html5ifyDummy,
    });
  }, 240_000);
});
