// Fixtures for timeline.rs, detect.rs, capture.rs (specs/player-timeline.md §1.4-§11, §15, §16).
import { describe, it, vi } from 'vitest';
import { PassThrough } from 'node:stream';
import { writeFixture, ffCalls, resetRecorder, setFfprobeReplies, LLC } from './setup';
// Static: vi.mock is hoisted, so these load with the fake execa/electron already in place.
import normalizeWheelDefault from '/Users/stan/Projects/learn/lossless-cut/src/renderer/src/hooks/normalizeWheel';
import { getTimelineWheelAction } from '/Users/stan/Projects/learn/lossless-cut/src/renderer/src/timelineWheel';
import { getPreviewRateFactor } from '/Users/stan/Projects/learn/lossless-cut/src/renderer/src/util/previewSync';
import { adjustRate } from '/Users/stan/Projects/learn/lossless-cut/src/renderer/src/util/rate-calculator';
import * as frames from '/Users/stan/Projects/learn/lossless-cut/src/renderer/src/util/frames';
import * as rFf from '/Users/stan/Projects/learn/lossless-cut/src/renderer/src/ffmpeg';
import * as mUtil from '/Users/stan/Projects/learn/lossless-cut/src/main/ffmpegUtil';
import { parseFfmpegProgressLine } from '/Users/stan/Projects/learn/lossless-cut/src/main/progress';
import * as mFf from '/Users/stan/Projects/learn/lossless-cut/src/main/ffmpeg';
import { calcShouldShowWaveform, calcShouldShowKeyframes, calculateTimelinePos, calculateTimelinePercent } from '/Users/stan/Projects/learn/lossless-cut/src/renderer/src/util';
import { ffmpegExtractWindow, zoomMax } from '/Users/stan/Projects/learn/lossless-cut/src/renderer/src/util/constants';

// Every execa call is recorded; the fake process resolves immediately (or on stderr end for the detect flows).
const execCalls: { file: string, args: string[] }[] = [];
let resolveOnStderrEnd = false;
let lastProcess: { stdout: PassThrough, stderr: PassThrough } | undefined;
vi.mock('execa', () => ({
  execa: (file: string, args: string[]) => {
    execCalls.push({ file, args });
    const stdout = new PassThrough();
    const stderr = new PassThrough();
    const stdin = new PassThrough();
    const res = { stdout, stderr, stdin, kill: vi.fn() };
    lastProcess = res;
    const { promise, resolve } = Promise.withResolvers<typeof res>();
    // execa resolves to a result whose stdout/stderr are buffers
    const result = { ...res, stdout: Buffer.alloc(0), stderr: Buffer.alloc(0) };
    if (resolveOnStderrEnd) stderr.on('end', () => setTimeout(resolve, 5, result)); else resolve(result);
    return Object.assign(promise, res);
  },
}));
// i18next has no resources here; make `t` return the English key (what the Rust side produces).
vi.mock('i18next', () => {
  const t = (key: string) => key;
  const i18n = { t, changeLanguage: async () => undefined, on() {}, off() {}, use: () => i18n, init: () => undefined, language: 'en', dir: () => 'ltr', createInstance: () => i18n };
  return { default: i18n, t };
});
// winston logs race with vitest teardown
vi.mock('/Users/stan/Projects/learn/lossless-cut/src/main/logger', () => ({ default: { info() {}, warn() {}, error() {} } }));
vi.mock('electron', () => ({
  app: { isPackaged: false, getVersion: () => '3.70.3' },
  clipboard: { write: async () => undefined },
  nativeImage: { createFromBuffer: () => ({ toPNG: () => new Uint8Array() }) },
  ClipboardItem: class {},
}));

const R = `${LLC}/src/renderer/src`;
const M = `${LLC}/src/main`;
const C = `${LLC}/src/common`;

// eslint-disable-next-line @typescript-eslint/no-explicit-any
type Any = any;
const run = async (fn: () => Promise<unknown>) => {
  try { return { ok: await fn() }; } catch (err) { return { err: err instanceof Error ? err.message : String(err) }; }
};
const decode = (v: unknown) => JSON.parse(JSON.stringify(v));

describe('media', () => {
  it('generates', async () => {
    const normalizeWheel = normalizeWheelDefault as (e: Any) => Any;
    const wheel: unknown[] = [];
    const ev = (e: Record<string, unknown>) => ({ input: e, out: normalizeWheel(e) });
    for (const deltaMode of [0, 1, 2]) {
      for (const [deltaX, deltaY] of [[0, 100], [100, 0], [-3.5, 2.25], [0, 0], [-0.5, 0.5], [40, -120]]) {
        wheel.push(ev({ deltaX, deltaY, deltaMode }));
        wheel.push(ev({ deltaX, deltaY, deltaMode, detail: 3, wheelDelta: -240 }));
      }
    }
    wheel.push(ev({ detail: 3 }));
    wheel.push(ev({ wheelDelta: -120 }));
    wheel.push(ev({ wheelDeltaY: 120, wheelDeltaX: -60 }));
    wheel.push(ev({ detail: 2, axis: 1, HORIZONTAL_AXIS: 1 }));
    wheel.push(ev({ deltaY: 3, axis: 1, HORIZONTAL_AXIS: 1 }));
    wheel.push(ev({ deltaY: 0, deltaX: 0, deltaMode: 1, wheelDelta: 0 }));
    wheel.push(ev({ deltaY: -0.2, deltaX: 5 }));
    wheel.push(ev({ deltaY: 2, deltaMode: 2 }));
    wheel.push(ev({}));

    const wheelActions: unknown[] = [];
    const mods = [{}, { ctrlKey: true }, { shiftKey: true }, { altKey: true }, { metaKey: true }, { ctrlKey: true, shiftKey: true }, { altKey: true, shiftKey: true }];
    const zoomKeys = ['ctrl', 'shift', 'alt', 'meta'] as const;
    for (const modifiers of mods) for (const [pixelX, pixelY] of [[0, 100], [50, 0], [-4, 2], [0, 0]]) for (const isPinch of [false, true])
      for (const invertTimelineScroll of [false, true, undefined]) for (const mouseWheelZoomModifierKey of zoomKeys.slice(0, 2)) for (const wheelSensitivity of [0.2, 1])
        wheelActions.push({ input: { pixelX, pixelY, modifiers, isPinch, wheelSensitivity, mouseWheelZoomModifierKey, mouseWheelFrameSeekModifierKey: 'alt', mouseWheelKeyframeSeekModifierKey: 'shift', invertTimelineScroll }, out: getTimelineWheelAction({ pixelX, pixelY, modifiers, isPinch, wheelSensitivity, mouseWheelZoomModifierKey, mouseWheelFrameSeekModifierKey: 'alt', mouseWheelKeyframeSeekModifierKey: 'shift', invertTimelineScroll }) });
    // zoom modifier equal to seek modifiers
    for (const mouseWheelZoomModifierKey of zoomKeys) for (const [pixelX, pixelY] of [[0, 0], [10, 0], [0, 10]])
      wheelActions.push({ input: { pixelX, pixelY, modifiers: { shiftKey: true, altKey: true, ctrlKey: true, metaKey: true }, isPinch: false, wheelSensitivity: 0.2, mouseWheelZoomModifierKey, mouseWheelFrameSeekModifierKey: 'alt', mouseWheelKeyframeSeekModifierKey: 'shift' }, out: getTimelineWheelAction({ pixelX, pixelY, modifiers: { shiftKey: true, altKey: true, ctrlKey: true, metaKey: true }, isPinch: false, wheelSensitivity: 0.2, mouseWheelZoomModifierKey, mouseWheelFrameSeekModifierKey: 'alt', mouseWheelKeyframeSeekModifierKey: 'shift' }) });

    const previewRate: unknown[] = [];
    for (const diff of [0, 0.029, 0.03, 0.05, -0.05, 0.1, 0.1001, 0.3, 0.31, -0.1, -0.11, -0.3, -0.31, 2, -2])
      for (const currentFactor of [0.75, 1, 1.05, 1.5]) for (const masterRate of [undefined, 0.5, 1, 2, 4])
        previewRate.push({ input: { diff, currentFactor, masterRate }, out: getPreviewRateFactor(diff, currentFactor, masterRate) });

    // Replicated from App.tsx / useVideo.ts (inline, not exported): zoomRel, comfortZoom, shortStep, seekRelAccelerated, volume steps.
    const clamp = (v: number, lo: number, hi: number) => Math.min(Math.max(v, lo), hi);
    const jsRound = (v: number) => { const r = Math.round(v); return r === 0 ? 0 : r; }; // Math.round(-0.4) is -0 → JSON "0"
    const seek: unknown[] = [];
    for (const z0 of [1, 1.5, 10, 16383, 16384]) for (const rel of [1, -1, 0.5, -2.5]) {
      const z = clamp(z0 + rel * (1 + z0 / 10), 1, zoomMax);
      seek.push({ kind: 'zoomRel', input: { z: z0, rel }, out: z, floored: Math.floor(z) });
    }
    for (const fileDuration of [undefined, NaN, 0, -1, 50, 100, 5000]) {
      const valid = fileDuration != null && Number.isFinite(fileDuration) && fileDuration > 0;
      seek.push({ kind: 'comfortZoom', input: { fileDuration }, out: valid ? Math.max(fileDuration! / 100, 1) : null, toggle: valid ? 1 : null });
    }
    for (const fps of [undefined, 0, NaN, 23.976, 30, 59.94]) for (const t of [0, 0.011, 1.0034, 10.9999, -0.02]) for (const dir of [1, -1])
      seek.push({ kind: 'shortStep', input: { t, fps, dir }, out: (Math.round(t * (fps || 30)) + dir) / (fps || 30) });
    for (const acc0 of [1, 1.03, 2]) for (const amount of [1, -10, 60]) for (const accFactor of [1.03, 1, 2]) {
      const delta = acc0 * amount; const acc = acc0 * accFactor;
      seek.push({ kind: 'seekRelAccelerated', input: { acc: acc0, amount, accFactor }, out: { delta, acc } });
    }
    for (const v of [0, 0.3, 0.93, 0.96, 1, 0.07, -0.1, 1.5]) seek.push({ kind: 'volume', input: { v }, out: { up: Math.min(1, v + 0.07), down: Math.max(0, v - 0.07) } });
    for (const zoomedDuration of [undefined, NaN, 0, 479, 479.9, 480, 1000]) seek.push({ kind: 'shouldShow', input: { zoomedDuration }, out: { wf: calcShouldShowWaveform(zoomedDuration), kf: calcShouldShowKeyframes(zoomedDuration) } });
    for (const [t, d] of [[undefined, 100], [50, 100], [200, 100], [-1, 100], [5, 0], [5, undefined], [5, NaN], [0, undefined]]) seek.push({ kind: 'timelinePos', input: { t, d }, out: [calculateTimelinePos(t, d), calculateTimelinePercent(t, d)] });
    seek.push({ kind: 'constants', out: { ffmpegExtractWindow, zoomMax } });

    // ---- pure keyframe/frames helpers
    const pk: unknown[] = [];
    for (const s of [undefined, '', '0', '1.5', '-0.25', 'abc', '1e3', ' 2.5 ']) pk.push({ fn: 'parseStartTime', input: s, out: frames.parseStartTime(s) });
    for (const from of [undefined, 0, 5.5, -1]) for (const to of [undefined, 10, 5.5]) for (const startTime of [0, 1.2345678, -0.5])
      pk.push({ fn: 'getReadIntervalsArgs', input: { from, to, startTime }, out: frames.getReadIntervalsArgs({ from, to, startTime }) });
    const packetSets = [
      undefined, [],
      [{ flags: 'K__', pts_time: '1.5' }, { flags: '___', pts_time: '2' }, { flags: 'K', pts_time: '0.25' }],
      [{ flags: 'K__', pts_time: 'NaN' }, { flags: '' }, { flags: 'K', pts_time: undefined }, { flags: '___', pts_time: '' }],
      [{ flags: 'k', pts_time: '1' }, { flags: 'K_', pts_time: '-3' }, { flags: 'K_', pts_time: '1e2' }],
    ];
    for (const packets of packetSets) for (const startTime of [0, 1.5, -0.5]) pk.push({ fn: 'parseFfprobePackets', input: { packets, startTime }, out: frames.parseFfprobePackets({ packets, startTime }) });

    const F = (time: number, keyframe = true) => ({ time, keyframe, createdAt: '2020-01-01T00:00:00.000Z' });
    const frameSets = [[], [F(0), F(1), F(2, false), F(3)], [F(1), F(2), F(2)], [F(5)], [F(0, false), F(1, false), F(4), F(8)], [F(-1), F(0.5), F(0.75), F(1.5), F(2)]];
    for (const fr of frameSets) for (const t of [-1, 0, 0.5, 1, 1.0000005, 2, 3, 9]) {
      pk.push({ fn: 'findKeyframeAtExactTime', input: { fr, t }, out: rFf.findKeyframeAtExactTime(fr, t) });
      pk.push({ fn: 'findNextKeyframe', input: { fr, t }, out: rFf.findNextKeyframe(fr, t) });
      for (const direction of [1, -1, 0]) pk.push({ fn: 'findNearestKeyFrameTime', input: { fr, t, direction }, out: rFf.findNearestKeyFrameTime({ frames: fr, time: t, direction }) });
      for (const nextMode of [true, false]) pk.push({ fn: 'getSafeCutTime', input: { fr, t, nextMode }, out: await run(() => rFf.getSafeCutTime(fr, t, nextMode)) });
    }
    for (const times of [[], [1], [1, 2], [1, 2, 3.5], [3, 1, 2], [0]]) for (const includeLast of [true, false]) pk.push({ fn: 'mapTimesToSegments', input: { times, includeLast }, out: mFf.mapTimesToSegments(times, includeLast) });
    for (const cutFrom of [-1, 0, 0.001, 5]) pk.push({ fn: 'isCuttingStart', input: cutFrom, out: rFf.isCuttingStart(cutFrom) });
    for (const [cutTo, fileDuration] of [[5, 10], [10, 10], [11, 10], [5, undefined], [5, NaN], [5, 0]]) pk.push({ fn: 'isCuttingEnd', input: { cutTo, fileDuration }, out: rFf.isCuttingEnd(cutTo, fileDuration) });

    // readFramesAroundTime through the fake bridge: records ffprobe argv (+ reply) and the sorted frames.
    const readFramesCases: unknown[] = [];
    const reply = (obj: unknown) => ({ stdout: new TextEncoder().encode(JSON.stringify(obj)) });
    const packetsReply = (packets: unknown) => reply({ packets });
    for (const aroundTime of [0, 5, 30]) for (const window of [60, 10, 0]) for (const [from, to] of [[undefined, undefined], [1, 2]] as [number | undefined, number | undefined][]) {
      // a fresh file path per case → start_time is probed first, then the packets reply (last reply is reused)
      const filePath = `/p/f-${readFramesCases.length}.mp4`;
      resetRecorder(); setFfprobeReplies([reply({ format: { start_time: '1.5' } }), packetsReply([{ flags: 'K_', pts_time: '2' }, { flags: '__', pts_time: '1.75' }, { flags: 'K_', pts_time: 'bad' }])]);
      const out = await run(async () => (from != null ? rFf.readFrames({ filePath, from, to, streamIndex: 1 }) : rFf.readFramesAroundTime({ filePath, streamIndex: 1, aroundTime: aroundTime!, window: window! })));
      readFramesCases.push({ input: { aroundTime, window, from, to }, calls: ffCalls.map((c) => ({ cmd: c.cmd, args: c.args })), out: 'ok' in out ? (out.ok as Any[]).map(({ time, keyframe }: Any) => ({ time, keyframe })) : out });
    }
    // findKeyframeNearTime: first reply has no keyframe → retry with window 60
    for (const mode of ['nearest', 'before', 'after'] as const) for (const t of [0, 1.2, 2, 3]) {
      const filePath = `/p/k-${mode}-${t}.mp4`;
      resetRecorder(); setFfprobeReplies([reply({ format: { start_time: '0' } }), packetsReply([]), packetsReply([{ flags: '__', pts_time: String(t - 1) }, { flags: 'K_', pts_time: '1' }, { flags: 'K_', pts_time: '2' }])]);
      const out = await run(() => rFf.findKeyframeNearTime({ filePath, streamIndex: 0, time: t, mode }));
      readFramesCases.push({ fn: 'findKeyframeNearTime', input: { t, mode }, calls: ffCalls.map((c) => ({ cmd: c.cmd, args: c.args })), out });
    }

    // ---- main/ffmpeg.ts argv via fake execa
    const ff: unknown[] = [];
    const execd = () => { const r = execCalls.splice(0).map(({ args }) => args); return r; };
    const hwaccels = ['none', 'auto', 'videotoolbox', 'vaapi'] as const;
    for (const filePath of ['/in/a b.mp4']) for (const start of [undefined, 60, 0]) for (const duration of [undefined, 59.5]) for (const resample of [undefined, 10000, 44100]) for (const streamIndex of [0, 2]) {
      execd(); await mFf.renderWaveformPng({ filePath, start, duration, resample, color: '#ffffff', streamIndex, timeout: 5000 });
      ff.push({ fn: 'renderWaveformPng', input: { filePath, start, duration, resample, streamIndex }, calls: execd() });
    }
    for (const ffmpegHwaccel of hwaccels) for (const streamId of [undefined, 0, 2]) for (const from of [0, 10.5]) for (const minChange of ['0.3', 0.4, '0.1'])
      {
        execd();
        const { ffmpegArgs } = await mFf.detectSceneChanges({ filePath: '/in/f.mp4', streamId, minChange, onProgress: () => undefined, onSegmentDetected: () => undefined, from, to: from + 20, ffmpegHwaccel });
        ff.push({ fn: 'detectSceneChangesArgs', input: { streamId, minChange, from, to: from + 20, ffmpegHwaccel }, out: ffmpegArgs });
      }

    // detection flows: feed lines through the real parsers
    const blackOpts = { black_min_duration: '2.0', picture_black_ratio_th: '0.98', pixel_black_th: '0.10' };
    const silenceOpts = { noise: '-60dB', duration: '2.0' };
    const detectLines = {
      scene: ['frame:1    pts:12345   pts_time:0.5', 'junk', 'frame:2 pts:2 pts_time:2.25', 'frame:3 pts:3 pts_time:2.25', 'frame:4 pts:4 pts_time:1', 'frame:5 pts:5 pts_time:NaN', 'frame:6 pts:6 pts_time:7.5', 'frame:7 pts:7 pts_time:8'],
      black: ['[Parsed_blackdetect_0 @ 0x5581e0c2e540] black_start:1.5 black_end:3.25 black_duration:1.75', '[Parsed_blackdetect_1 @ 00000244af592040] black_start:5 black_end:6 black_duration:1', 'x[Parsed_blackdetect_0 @ 0x1] black_start:1 black_end:2 black_duration:1', '[Parsed_blackdetect_0 @ 0x55] black_start:-1 black_end:0 black_duration:1', '[Parsed_blackdetect_0 @ 0x55] black_start:4 black_end:4 black_duration:0', '[Parsed_blackdetect_0 @ 0x55] black_start:3 black_end:2 black_duration:1', '[Parsed_blackdetect_0 @ 0x55] black_start:7 black_end:9.5 black_duration:2.5'],
      silence: ['[Parsed_silencedetect_0 @ 0x5581] silence_end: 1.5| silence_duration: 0.25', '[Parsed_silencedetect_0 @ 0x5581] silence_end: 2 silence_duration: 4', '[Parsed_silencedetect_0 @ 0x5581] silence_end: 6 silence_duration: 1', '[Parsed_silencedetect_0 @ 0x5581] silence_end: 6.5 silence_duration: 1', '[Parsed_silencedetect_0 @ 0x5581] silence_end: 8| silence_duration: 1', 'not a match'],
    };
    const detect: unknown[] = [];
    const flush = (stderr: PassThrough, lines: string[]) => { for (const l of lines) stderr.write(`${l}\n`); stderr.end(); };
    resolveOnStderrEnd = true;
    for (const boundingMode of [true, false]) for (const from of [0, 10]) for (const streamId of [undefined, 1]) {
      const segments: unknown[] = [];
      execd();
      const progress: unknown[] = [];
      const proc = mFf.blackDetect({ filePath: '/in/f.mp4', streamId, filterOptions: blackOpts, boundingMode, onProgress: (v) => progress.push(v), onSegmentDetected: (s) => segments.push(s), from, to: from + 100, ffmpegHwaccel: 'none' });
      flush(lastProcess!.stderr, [...detectLines.black, 'frame=  1 fps=0.0 q=-0.0 size=1kB time=00:00:50.00 ']);
      await proc;
      detect.push({ fn: 'blackDetect', input: { streamId, boundingMode, from }, calls: execd(), segments, progress });
    }
    for (const boundingMode of [true, false]) for (const from of [0, 10]) for (const streamId of [undefined, 1]) {
      const segments: unknown[] = [];
      const progress: unknown[] = [];
      execd();
      const proc = mFf.silenceDetect({ filePath: '/in/f.mp4', streamId, filterOptions: silenceOpts, boundingMode, onProgress: (v) => progress.push(v), onSegmentDetected: (s) => segments.push(s), from, to: from + 100, ffmpegHwaccel: 'none' });
      flush(lastProcess!.stderr, [...detectLines.silence, 'frame=  100 fps=0.0 q=-0.0 Lsize=N/A time=00:00:05.50 speed=1x', 'size=    1kB time=-00:00:01.00 ', 'size=    1kB time=bad ']);
      await proc;
      detect.push({ fn: 'silenceDetect', input: { streamId, boundingMode, from }, calls: execd(), segments, progress });
    }
    for (const streamId of [undefined, 2]) for (const from of [0, 10]) {
      const segments: unknown[] = [];
      execd();
      const proc = mFf.detectSceneChanges({ filePath: '/in/f.mp4', streamId, minChange: '0.3', onProgress: () => undefined, onSegmentDetected: (s) => segments.push(s), from, to: from + 20, ffmpegHwaccel: 'none' });
      // stdout: must end so the readline flushes before the process resolves
      lastProcess!.stdout.write(detectLines.scene.join('\n'));
      lastProcess!.stdout.end(); lastProcess!.stderr.end();
      await proc;
      detect.push({ fn: 'detectSceneChanges', input: { streamId, from }, calls: execd(), segments });
    }
    resolveOnStderrEnd = false;

    // line parsers directly
    for (const line of [...detectLines.black, ...detectLines.silence, '', '[Parsed_blackdetect_0 @ 0x1] black_start:1.5 black_end:3.25 black_duration:1.75', '[Parsed_silencedetect_12 @ 0X1F] silence_end: 3.5 | silence_duration: 0.5', '[Parsed_silencedetect_0 @ 0x1] silence_start: 1 silence_end: 3.5 | silence_duration: 2.5'])
      detect.push({ fn: 'parseLines', input: line, out: { black: mUtil.parseBlackDetectLine(line), silence: mUtil.parseSilenceDetectLine(line) } });
    for (const q of [0, 0.5, 1, -1, 2, 0.95, 0.333]) detect.push({ fn: 'getFfmpegJpegQuality', input: q, out: mUtil.getFfmpegJpegQuality(q) });
    for (const line of ['frame=  100 fps=0.0 q=-0.0 size=    10kB time=00:00:05.50 speed=1x', 'frame=  100 fps=0.0 q=-0.0 Lsize=    10kB time=00:01:05.50 speed=1x', 'size=  233422kB time=01:45:50.68 bitrate= 301.1kbits/s', 'size=  233422kB time=-00:00:06.46 bitrate=', 'frame= 1 fps=1 q=2 size=1kB time=bad ', 'junk', 'frame=  1 fps=0.0 q=-0.0 size=    1kB time=00:00:02.50 '])
      for (const duration of [undefined, 0, -1, 5]) {
        const matched: string[] = [];
        const out = await run(() => parseFfmpegProgressLine({ line, customMatcher: (l) => matched.push(l), duration }));
        detect.push({ fn: 'parseFfmpegProgressLine', input: { line, duration }, out, matched });
      }

    // ---- capture
    for (const captureFormat of ['jpeg', 'png', 'webp'] as const) for (const quality of [0, 0.5, 0.95, 1, -1, 2]) {
      execd(); const args = await mFf.captureFrameToFile({ timestamp: 12.3456789, videoPath: '/in/f.mp4', outPath: '/out/f-12.jpg', quality, captureFormat });
      ff.push({ fn: 'captureFrameToFile', input: { timestamp: 12.3456789, videoPath: '/in/f.mp4', outPath: '/out/f-12.jpg', quality, captureFormat }, out: args });
      execd(); await mFf.captureFrameToClipboard({ timestamp: 0, videoPath: '/in/f.mp4', quality });
      ff.push({ fn: 'captureFrameToClipboard', input: { timestamp: 0, videoPath: '/in/f.mp4', quality }, calls: execd() });
    }
    for (const captureFormat of ['jpeg', 'png', 'webp'] as const) for (const to of [undefined, 10, 10.5, 5]) for (const filter of [undefined, 'thumbnail=30', 'select=not(mod(n\\,30))', 'select=gt(scene\\,0.4)']) for (const framePts of [undefined, true, false]) {
      execd();
      const progress: unknown[] = [];
      const out = await run(() => mFf.captureFrames({ from: 5.5, to, videoPath: '/in/f.mp4', outPathTemplate: '/out/f-%03d.jpg', quality: 0.95, filter, framePts, onProgress: (p) => progress.push(p), captureFormat }));
      ff.push({ fn: 'captureFrames', input: { from: 5.5, to, videoPath: '/in/f.mp4', outPathTemplate: '/out/f-%03d.jpg', quality: 0.95, filter, framePts, captureFormat }, out, progress, calls: execd() });
    }

    // extract-frames filter (replicated from dialogs/extractFrames.tsx, a swal dialog)
    const filters: unknown[] = [];
    const extractFilter = (captureChoice: string, value: string | number | undefined, fps: number, segmentsNumFrames: number) => {
      let filter: string | undefined; let estimatedMaxNumFiles = segmentsNumFrames;
      if (value == null) return undefined;
      if (captureChoice === 'thumbnailFilter') {
        const intervalFrames = Math.round(parseFloat(String(value)) * fps);
        if (Number.isNaN(intervalFrames) || intervalFrames < 1 || intervalFrames > 1000) return undefined;
        filter = `thumbnail=${intervalFrames}`; estimatedMaxNumFiles = Math.round(segmentsNumFrames / intervalFrames);
      }
      if (captureChoice === 'selectNthSec' || captureChoice === 'selectNthFrame') {
        let nthFrame: number;
        if (captureChoice === 'selectNthFrame') { const v = parseInt(String(value), 10); if (Number.isNaN(v) || v < 1) return undefined; nthFrame = v; }
        else { const v = Math.round(parseFloat(String(value)) * fps); if (Number.isNaN(v) || v < 1) return undefined; nthFrame = v; }
        filter = `select=not(mod(n\\,${nthFrame}))`; estimatedMaxNumFiles = Math.round(segmentsNumFrames / nthFrame);
      }
      if (captureChoice === 'selectScene') {
        const v = parseFloat(String(value)); if (Number.isNaN(v) || v <= 0 || v >= 1) return undefined;
        filter = `select=gt(scene\\,${v})`;
      }
      estimatedMaxNumFiles += 1;
      return { filter, estimatedMaxNumFiles };
    };
    for (const [choice, value] of [['thumbnailFilter', '5'], ['thumbnailFilter', '0.1'], ['thumbnailFilter', 'x'], ['thumbnailFilter', '1000000'], ['thumbnailFilter', '-2'], ['thumbnailFilter', undefined], ['selectNthSec', '0.333'], ['selectNthSec', '0'], ['selectNthSec', '2'], ['selectNthFrame', '30'], ['selectNthFrame', '0'], ['selectNthFrame', '2.7'], ['selectNthFrame', 'x'], ['selectScene', '0.4'], ['selectScene', '1'], ['selectScene', '0'], ['selectScene', '-1'], ['selectScene', 'abc'], ['everyFrame', undefined]])
      for (const [fps, framesN] of [[30, 3000], [23.976, 7192], [29.97, 1]]) filters.push({ input: { choice, value, fps, segmentsNumFrames: framesN }, out: extractFilter(choice, value, fps, framesN) });

    // ---- compat player process
    const mediaSource: unknown[] = [];
    const audio = (index: number, channels?: number, channelLayout?: string) => ({ index, channels, channelLayout });
    const streamSets = [[], [audio(1, 2, 'stereo')], [audio(1, 6, '5.1')], [audio(1, 4, '4 channels (UNSD+UNSD+UNSD+UNSD)')], [audio(1, 2, '2 channels (BL+BR)')], [audio(1, 0, '2 channels (BL+BR)')], [audio(1, undefined, '2 channels (BL+BR)')], [audio(1), audio(2, 2, 'stereo')], [audio(1, 2, '2 channels (FL+FR)'), audio(2, 5, '5 channels (FL+FR+FC+BL+BR)'), audio(3)], [audio(2, undefined)]];
    for (const videoStreamIndex of [undefined, 0, 1]) for (const audioStreams of streamSets) for (const quality of [{}, { size: 800, fps: 30 }, { size: 420, fps: 15 }, { size: undefined, fps: 30 }, { size: 800, fps: undefined }]) for (const rotate of [undefined, 90]) for (const forceColorspace of [undefined, true]) for (const ffmpegHwaccel of ['none', 'auto']) {
      execd();
      const proc = mFf.createMediaSourceProcess({ path: '/in/f.mp4', videoStreamIndex, audioStreams, seekTo: 12.5, ...quality, rotate, forceColorspace, ffmpegHwaccel });
      proc.kill();
      mediaSource.push({ input: { path: '/in/f.mp4', videoStreamIndex, audioStreams, seekTo: 12.5, ...quality, rotate, forceColorspace, ffmpegHwaccel }, calls: execd() });
    }
    execd(); await mFf.downloadMediaUrl('https://example.com/x.m3u8?a=1&b=2', '/out/x.mp4');
    ff.push({ fn: 'downloadMediaUrl', input: { url: 'https://example.com/x.m3u8?a=1&b=2', outPath: '/out/x.mp4' }, calls: execd() });

    // ---- renderer ffmpeg via bridge: thumbnails, startup check
    const renderer: unknown[] = [];
    resetRecorder();
    const thumbs: unknown[] = [];
    await rFf.renderThumbnails({ filePath: '/in/f.mp4', from: 10, duration: 25.5, onThumbnail: (t: Any) => thumbs.push(t.time), signal: new AbortController().signal });
    renderer.push({ fn: 'renderThumbnails', input: { filePath: '/in/f.mp4', from: 10, duration: 25.5 }, calls: ffCalls.map((c) => ({ cmd: c.cmd, args: c.args })), times: thumbs });
    // runFfmpegStartupCheck needs checkFfExists, which the bridge stubs lack; its argv is pinned in Rust (spec §16).

    writeFixture('media', {
      normalizeWheel: wheel, wheelActions, previewRate, seek, progressHelpers: pk, readFrames: readFramesCases, detect,
      ffmpeg: ff.map((c) => ({ ...c, out: 'ok' in (c as Any) && typeof (c as Any).out === 'object' ? (c as Any).out : (c as Any).out })), filters, mediaSource, renderer,
    });
  });
});
