// Fixtures for tracks.rs and metadata.rs (specs/streams-metadata.md §2.4–§7, §9, §12, §14, §15).
// `useStreamsMeta` runs for real against a fake React (hooks as plain slots); the pure functions that
// LosslessCut keeps inside components (StreamsSelector.tsx, TagEditor.tsx, GpsMap.tsx, App.tsx track
// parts) are copied verbatim below — they are not exported.
import { describe, it, vi } from 'vitest';
import { readFileSync } from 'node:fs';
import { writeFixture, LLC } from './setup';

const R = `${LLC}/src/renderer/src`;

// fake React: useState slots indexed by call order, so the hook can be "rendered" like React does
const slots: unknown[] = [];
let slot = 0;
vi.mock('react', () => ({
  useState: (init: unknown) => {
    const i = slot++;
    if (!(i in slots)) slots[i] = typeof init === 'function' ? (init as () => unknown)() : init;
    return [slots[i], (v: unknown) => { slots[i] = typeof v === 'function' ? (v as (a: unknown) => unknown)(slots[i]) : v; }];
  },
  useMemo: (fn: () => unknown) => fn(),
  useCallback: (fn: unknown) => fn,
}));
vi.mock('react-i18next', () => ({ useTranslation: () => ({ t: (k: string) => k, i18n: { language: 'en' } }), Trans: () => null }));
// vi.mock is hoisted above `R`, hence the literal paths
vi.mock('/Users/stan/Projects/learn/lossless-cut/src/renderer/src/worker/eval', () => ({ default: async (code: string, context: Record<string, unknown>) => Function(`with (this) { return (${code}); }`).call(context) }));
// i18next with no resources returns the key, interpolated
vi.mock('/Users/stan/Projects/learn/lossless-cut/src/renderer/src/i18n', () => ({ default: { t: (k: string, params?: Record<string, unknown>) => k.replace(/\{\{(\w+)\}\}/g, (_, n: string) => String(params?.[n] ?? '')) } }));
vi.mock('/Users/stan/Projects/learn/lossless-cut/src/renderer/src/components/Action', () => ({ default: () => null }));
vi.mock('/Users/stan/Projects/learn/lossless-cut/src/renderer/src/components/ExpressionDialog', () => ({ default: () => null }));
vi.mock('/Users/stan/Projects/learn/lossless-cut/src/renderer/src/mainApi', () => ({ default: { openExternal: () => undefined } }));

// eslint-disable-next-line @typescript-eslint/no-explicit-any
type Any = any;
type Stream = Record<string, unknown>;
type Tags = Record<string, string>;
type StreamParams = { metadata?: Tags, disposition?: string, bsfH264Mp4toannexb?: boolean, bsfHevcMp4toannexb?: boolean, bsfHevcAudInsert?: boolean, tag?: string, crop?: unknown, aspectRatio?: unknown };
type FileParams = { metadata?: Tags, paramsByStream?: Map<number, StreamParams>, offset?: number };
type Params = Map<string, FileParams>;
type FilesMeta = Record<string, { streams: Stream[], format: { tags?: Tags, duration?: string }, chapters: unknown[] }>;

import useStreamsMeta from '/Users/stan/Projects/learn/lossless-cut/src/renderer/src/hooks/useStreamsMeta';
import { shouldCopyStreamByDefault, isStreamThumbnail, isGpsStream, willPlayerProperlyHandleVideo, isAudioDefinitelyNotSupported, getActiveDisposition, attachedPicDisposition, hasStreamEdits, hasFileEdits } from '/Users/stan/Projects/learn/lossless-cut/src/renderer/src/util/streams';
import { getStreamFps } from '/Users/stan/Projects/learn/lossless-cut/src/renderer/src/ffmpeg';
import * as meta from '/Users/stan/Projects/learn/lossless-cut/src/renderer/src/util/metadata';
import { parseSrt, parseSrtToSegments, parseDjiGps1, parseDjiGps2 } from '/Users/stan/Projects/learn/lossless-cut/src/renderer/src/edlFormats';
import { dispositionOptions, contentDispositionOptionsSchema, deleteDispositionValue } from '/Users/stan/Projects/learn/lossless-cut/src/renderer/src/types';

const decode = (v: unknown) => JSON.parse(JSON.stringify(v ?? null));
const run = (fn: () => unknown) => { try { return { ok: decode(fn()) }; } catch (err) { return { err: err instanceof Error ? err.message : String(err) }; } };
const entries = <T,>(m?: Tags) => (m == null ? [] : Object.entries(m));

// ---------- StreamsSelector.tsx (verbatim, pure part) ----------
const unchangedDispositionValue = 'llc_disposition_unchanged';
function resetParamsDraft(fileParams: FileParams, streamId?: number) {
  if (streamId == null) {
    fileParams.metadata = {};
    delete fileParams.offset;
    return;
  }
  const disposition = fileParams.paramsByStream?.get(streamId)?.disposition;
  if (disposition != null) fileParams.paramsByStream!.set(streamId, { metadata: {}, disposition });
  else fileParams.paramsByStream!.delete(streamId);
}
const getStreamParams = ({ paramsByFile, filePath, streamId }: { paramsByFile: Params, filePath: string, streamId: number }) => paramsByFile.get(filePath)?.paramsByStream?.get(streamId);
function getStreamEffectiveDisposition(paramsByFile: Params, fileId: string, stream: Stream) {
  const customDisposition = getStreamParams({ paramsByFile, filePath: fileId, streamId: stream.index as number })?.disposition;
  const existingDispositionsObj = stream.disposition || {};
  if (customDisposition) return customDisposition;
  return getActiveDisposition(existingDispositionsObj as never);
}
function getCopyFromSource({ key, getLabel, existing, custom }: { key: string, getLabel: (metadata: Tags) => string, existing: Tags | undefined, custom: Tags | undefined }) {
  const metadata = meta.getCopyableMetadata(meta.getEffectiveMetadata(existing, custom));
  return Object.keys(metadata).length > 0 ? { key, label: getLabel(metadata), metadata } : undefined;
}
// App.tsx updateStreamParams / EditFileDialog.updateFileParams, without immer
function updateStreamParams(paramsByFile: Params, fileId: string, streamId: number, setter: (a: StreamParams) => void) {
  if (!paramsByFile.has(fileId)) paramsByFile.set(fileId, { metadata: {}, paramsByStream: new Map() });
  const fileMap = paramsByFile.get(fileId)!;
  if (!fileMap.paramsByStream!.has(streamId)) fileMap.paramsByStream!.set(streamId, { metadata: {} });
  setter(fileMap.paramsByStream!.get(streamId)!);
}
function updateFileParams(paramsByFile: Params, fileId: string, setter: (a: FileParams) => void) {
  let params = paramsByFile.get(fileId);
  if (params == null) {
    params = { metadata: {}, paramsByStream: new Map() };
    paramsByFile.set(fileId, params);
  }
  setter(params);
}
function setStreamMetadata(paramsByFile: Params, editingFile: string, streamId: number, keyValues: Tags) {
  updateStreamParams(paramsByFile, editingFile, streamId, (params) => {
    params.metadata ??= {};
    for (const [tag, value] of Object.entries(keyValues)) params.metadata[tag] = tag === 'language' ? value.toLowerCase() : value;
  });
}
function setFileMetadata(paramsByFile: Params, editingFile: string, keyValues: Tags) {
  updateFileParams(paramsByFile, editingFile, (params) => { params.metadata = { ...params.metadata, ...keyValues }; });
}
function resetFileTag(paramsByFile: Params, editingFile: string, key: string) {
  updateFileParams(paramsByFile, editingFile, (params) => { const { [key]: deleted, ...rest } = params.metadata ?? {}; params.metadata = rest; });
}
function resetStreamTag(paramsByFile: Params, editingFile: string, streamId: number, key: string) {
  updateStreamParams(paramsByFile, editingFile, streamId, (params) => {
    if (params.metadata == null) return;
    const { [key]: deleted, ...rest } = params.metadata;
    params.metadata = rest;
  });
}
function otherStreamsOfSameType(allFilesMeta: FilesMeta, paramsByFile: Params, editingFile: string, editingStreamId: number) {
  const streams = allFilesMeta[editingFile]?.streams;
  const editingStream = streams?.find((s) => s.index === editingStreamId);
  if (editingStream == null) return [];
  const isCoverArt = (stream: Stream) => getStreamEffectiveDisposition(paramsByFile, editingFile, stream) === attachedPicDisposition;
  return streams!.filter((s) => s.index !== editingStreamId && s.codec_type === editingStream.codec_type && isCoverArt(s) === isCoverArt(editingStream));
}
function fileCopyFromSources(allFilesMeta: FilesMeta, editingFile: string, paramsByFile: Params) {
  return Object.entries(allFilesMeta).flatMap(([path, { format: otherFormat }]) =>
    (path !== editingFile && getCopyFromSource({ key: path, getLabel: () => path.split(/[\\/]/).pop() ?? path, existing: otherFormat.tags, custom: paramsByFile.get(path)?.metadata })) || []);
}
function streamCopyFromSources(allFilesMeta: FilesMeta, editingFile: string, editingStreamId: number, paramsByFile: Params) {
  const multipleFiles = Object.keys(allFilesMeta).length > 1;
  return Object.entries(allFilesMeta).flatMap(([path, { streams }]) => streams.flatMap((s) => {
    if ((path === editingFile && s.index === editingStreamId) || s.codec_type === 'attachment') return [];
    return getCopyFromSource({
      key: `${path}:${s.index}`,
      getLabel: ({ title }) => `${multipleFiles ? `${path.split(/[\\/]/).pop() ?? path}: ` : ''}#${(s.index as number) + 1} ${s.codec_type}${title ? ` – ${title}` : ''}`,
      existing: s.tags, custom: getStreamParams({ paramsByFile, filePath: path, streamId: s.index as number })?.metadata,
    }) ?? [];
  }));
}
function haveEdits(paramsByFile: Params) {
  return [...paramsByFile.values()].some((fileParams) => hasFileEdits(fileParams as never) || [...(fileParams.paramsByStream?.values() ?? [])].some((streamParams) => hasStreamEdits(streamParams as never)));
}
// TagEditor.tsx (verbatim, pure part)
function onCopyFrom(effectiveTags: Tags, existingTags: Tags, onTagReset: (k: string) => void, onTagsChange: (kv: Tags) => void) {
  return (metadata: Tags) => {
    const changes = Object.entries(metadata).filter(([key, value]) => effectiveTags[key] !== value);
    changes.filter(([key, value]) => existingTags[key] === value).forEach(([key]) => onTagReset(key));
    onTagsChange(Object.fromEntries(changes.filter(([key, value]) => existingTags[key] !== value)));
  };
}
const commonTagInfo = {
  creation_time: { suggestions: [{ value: 'now', label: 'Now' }], validate: (value: string) => (meta.isValidCreationTime(value) ? undefined : 'Invalid date, use e.g. 2024-12-31T23:59:59Z or now') },
  comment: { multiline: true },
  description: { multiline: true },
};
const editingTagError = (tagInfo: Record<string, { validate?: (v: string) => string | undefined }>, editingTag: string | undefined, editingTagVal: string | undefined) =>
  editingTag != null && editingTagVal ? tagInfo[editingTag]?.validate?.(editingTagVal) : undefined;

// ---------- serialization of Map-based state (order preserved) ----------
const paramsToJson = (p: Params) => [...p.entries()].map(([path, fp]) => [path, {
  metadata: entries(fp.metadata),
  offset: fp.offset,
  paramsByStream: [...(fp.paramsByStream?.entries() ?? [])].map(([id, sp]) => [id, { ...sp, metadata: entries(sp.metadata) }]),
}]);
type SerializedStreamParams = Omit<StreamParams, 'metadata'> & { metadata: [string, string][] };
type SerializedFileParams = { metadata: [string, string][], offset?: number, paramsByStream?: [number, SerializedStreamParams][] };
const paramsFromJson = (v: unknown): Params => new Map((v as [string, SerializedFileParams][]).map(([path, fp]) => [path, {
  metadata: Object.fromEntries(fp.metadata ?? []),
  offset: fp.offset,
  paramsByStream: new Map((fp.paramsByStream ?? []).map(([id, sp]) => { const { metadata, ...rest } = sp; return [id, { ...rest, metadata: Object.fromEntries(sp.metadata ?? []) }]; })),
}]));
const allFilesMetaFromJson = (v: unknown): FilesMeta => Object.fromEntries(Object.entries(v as Record<string, { streams: Stream[], tags?: [string, string][], duration?: string }>).map(([path, m]) => [path, { streams: m.streams, format: { tags: Object.fromEntries(m.tags ?? []), duration: m.duration }, chapters: [] }]));
// tag maps as entry pairs, so key order survives JSON
const filesMetaJson = (all: FilesMeta) => Object.fromEntries(Object.entries(all).map(([k, v]) => [k, {
  streams: v.streams.map((st) => ({ ...st, tags: undefined, tagsPairs: st.tags == null ? null : entries(st.tags) })), tags: entries(v.format.tags), duration: v.format.duration,
}]));

// ---------- track selection harness over the real hook ----------
type HookApi = Any;
const render = (args: unknown): HookApi => { slot = 0; const api = useStreamsMeta(args as never) as HookApi; api.__args = args; return api; };
const runAsync = async (p: () => Promise<unknown>) => { try { return { ok: decode(await p()) }; } catch (err) { return { err: err instanceof Error ? err.message : String(err) }; } };
const copyIdsToJson = (ids: Record<string, Record<string, boolean>>) => Object.entries(ids).map(([path, m]) => [path, Object.entries(m)]);
const snap = (api: HookApi) => ({
  copyStreamIdsByFile: copyIdsToJson(api.copyStreamIdsByFile),
  copyFileStreams: api.copyFileStreams,
  numStreamsToCopy: api.numStreamsToCopy,
  nonCopiedExtraStreams: api.nonCopiedExtraStreams.map((s: Stream) => s.index),
  exportExtraStreams: api.exportExtraStreams,
  mainCopiedStreams: api.mainCopiedStreams.map((s: Stream) => s.index),
  mainCopiedThumbnailStreams: api.mainCopiedThumbnailStreams.map((s: Stream) => s.index),
  enabledStreamsFilter: api.enabledStreamsFilter,
});
type Filter = { codecType?: string, thumbnail?: boolean, heightAtLeast?: number, all?: boolean } | undefined;
const filterFn = (f: Filter) => {
  if (f == null) return () => true;
  const checks: ((s: Stream) => boolean)[] = [];
  if (f.codecType != null) checks.push((s) => s.codec_type === f.codecType);
  if (f.thumbnail) checks.push((s) => isStreamThumbnail(s as never));
  if (f.heightAtLeast != null) checks.push((s) => (s.height as number) >= f.heightAtLeast!);
  return (s: Stream) => checks.every((c) => c(s));
};
async function selectionCase(c: { mainPath: string | undefined, mainStreams: Stream[], external?: [string, Stream[]][], initial?: unknown, actions: unknown[], autoExportExtraStreams?: boolean }) {
  slots.length = 0;
  const externalFilesMeta: FilesMeta = Object.fromEntries((c.external ?? []).map(([p, streams]) => [p, { streams, format: {}, chapters: [] }]));
  const args = { mainStreams: c.mainStreams, externalFilesMeta, filePath: c.mainPath, autoExportExtraStreams: c.autoExportExtraStreams ?? false, showGenericDialog: (d: unknown) => { dialog = d as never; } };
  let api = render(args);
  if (c.initial != null) api.setCopyStreamIdsByFile(structuredClone(c.initial));
  const after: unknown[] = [snap(render(args))];
  for (const action of c.actions as Record<string, unknown>[]) {
    if (action.op === 'applyEnabledStreamsFilter' || action.op === 'changeEnabledStreamsFilter') {
      const result = await runAsync(async () => {
        if (action.op === 'applyEnabledStreamsFilter') return render(args).applyEnabledStreamsFilter(action.expr as string | undefined);
        await render(args).changeEnabledStreamsFilter(); // shows the dialog; submit it
        const { onSubmit } = dialog.render().props as { onSubmit: (v: string) => Promise<unknown> };
        return onSubmit(action.value as string);
      });
      after.push({ result, ...(result.ok ? snap(render(args)) : {}) });
      continue;
    }
    const act = (a: HookApi): unknown => {
      switch (action.op) {
        case 'toggleCopyStreamId': return a.toggleCopyStreamId(action.path, action.index);
        case 'toggleCopyStreamIds': return a.toggleCopyStreamIds(action.path, filterFn(action.filter as Filter));
        case 'toggleCopyAllStreamsForPath': return a.toggleCopyAllStreamsForPath(action.path);
        case 'toggleStripAudio': return a.toggleStripAudio();
        case 'toggleStripVideo': return a.toggleStripVideo();
        case 'toggleStripSubtitle': return a.toggleStripSubtitle();
        case 'toggleStripThumbnail': return a.toggleStripThumbnail();
        case 'toggleStripAll': return a.toggleStripAll();
        case 'only': { // not in LosslessCut: keep only the matching streams
          const streams = action.path === c.mainPath ? c.mainStreams : externalFilesMeta[action.path as string]?.streams;
          if (streams == null) return false;
          a.setCopyStreamIdsForPath(action.path as string, (old: Record<string, boolean>) => ({ ...old, ...Object.fromEntries(streams.map((st) => [st.index, filterFn(action.filter as Filter)(st)])) }));
          return true;
        }
        default: throw new Error(`unknown op ${String(action.op)}`);
      }
    };
    after.push({ result: run(() => act(render(args)) ?? null), ...snap(render(args)) });
  }
  return { mainPath: c.mainPath, mainStreams: c.mainStreams, external: c.external ?? [], initial: copyIdsToJson(c.initial ?? {}), actions: c.actions, autoExportExtraStreams: args.autoExportExtraStreams, after };
}
let dialog: Any;

// ---------- App.tsx track parts (verbatim) ----------
function addStreamSourceFileCase(c: { mainPath: string | undefined, mainStreams: Stream[], external: [string, Stream[]][], initial?: unknown, add: string, streams: Stream[] }) {
  slots.length = 0;
  const externalFilesMeta: FilesMeta = Object.fromEntries(c.external.map(([p, streams]) => [p, { streams, format: {}, chapters: [] }]));
  const args = { mainStreams: c.mainStreams, externalFilesMeta, filePath: c.mainPath, autoExportExtraStreams: false, showGenericDialog: () => undefined };
  let api = render(args);
  if (c.initial != null) api.setCopyStreamIdsByFile(structuredClone(c.initial));
  const allFilesMeta: Record<string, unknown> = { ...externalFilesMeta, ...(c.mainPath && { [c.mainPath]: { streams: c.mainStreams } }) };
  // addStreamSourceFile
  let added = true;
  if (allFilesMeta[c.add]) added = false;
  else {
    const fileMeta = { streams: c.streams, format: {}, chapters: [] };
    externalFilesMeta[c.add] = fileMeta;
    api.setCopyStreamIdsForPath(c.add, () => Object.fromEntries(c.streams.map(({ index }) => [index, true])));
  }
  api = render({ ...args, externalFilesMeta });
  return { ...c, initial: copyIdsToJson(c.initial ?? {}), added, externalOrder: Object.keys(externalFilesMeta), after: snap(api) };
}
function removeFileCase(c: { mainPath: string | undefined, mainStreams: Stream[], external: [string, Stream[]][], initial?: unknown, remove: string }) {
  slots.length = 0;
  const externalFilesMeta: FilesMeta = Object.fromEntries(c.external.map(([p, streams]) => [p, { streams, format: {}, chapters: [] }]));
  const args = { mainStreams: c.mainStreams, externalFilesMeta, filePath: c.mainPath, autoExportExtraStreams: false, showGenericDialog: () => undefined };
  let api = render(args);
  if (c.initial != null) api.setCopyStreamIdsByFile(structuredClone(c.initial));
  api = render(args);
  api.setCopyStreamIdsForPath(c.remove, () => ({})); // removeFile
  delete externalFilesMeta[c.remove];
  api = render({ ...args, externalFilesMeta });
  return { ...c, initial: copyIdsToJson(c.initial ?? {}), externalOrder: Object.keys(externalFilesMeta), after: snap(api) };
}
const increaseRotation = (r: number) => (r + 90) % 450;
const effectiveRotation = (rotation: number, activeVideoStream: Stream | undefined) => (rotation !== 360 ? rotation : (activeVideoStream?.tags?.rotate ? parseInt(activeVideoStream.tags.rotate as string, 10) : undefined));

// ---------- StreamsSelector.tsx Stream row (verbatim, pure part) ----------
function trackRow(stream: Stream, filePath: string, paramsByFile: Params, copyStream: boolean, fileDuration: number | undefined) {
  const effectiveDisposition = getStreamEffectiveDisposition(paramsByFile, filePath, stream);
  const streamParams = getStreamParams({ paramsByFile, filePath, streamId: stream.index as number });
  const effectiveLanguage = streamParams?.metadata?.['language'] ?? stream.tags?.language;
  const bitrate = parseInt(stream.bit_rate as string, 10);
  const streamDuration = parseInt(stream.duration as string, 10);
  const duration = !Number.isNaN(streamDuration) ? streamDuration : fileDuration;
  let codecTypeHuman;
  if (stream.codec_type === 'audio') codecTypeHuman = 'audio';
  else if (stream.codec_type === 'video') codecTypeHuman = effectiveDisposition === attachedPicDisposition ? 'thumbnail' : 'video';
  else if (stream.codec_type === 'subtitle') codecTypeHuman = 'subtitle';
  else if (stream.codec_type === 'attachment') codecTypeHuman = 'attachment';
  else codecTypeHuman = stream.codec_type;
  const streamFps = stream.codec_type === 'audio' ? undefined : getStreamFps(stream as never);
  const sampleRate = Number(stream.sample_rate);
  const title = stream.tags?.title;
  const codecTag = stream.codec_tag !== '0x0000' && stream.codec_tag_string;
  const data = [stream.width && stream.height && `${stream.width}x${stream.height}`, stream.channels && `${stream.channels}c`, stream.channel_layout, sampleRate > 0 && `${sampleRate / 1000}kHz`, streamFps && `${streamFps.toFixed(2)}fps`].filter(Boolean);
  const selectValue = effectiveDisposition || unchangedDispositionValue;
  return {
    trackNum: (stream.index as number) + 1, kept: copyStream, typeHuman: codecTypeHuman,
    toggleTitle: `Click to toggle track inclusion when exporting (type ${codecTypeHuman})`,
    codec: [stream.codec_name, codecTag].filter((v) => v != null && v !== false).join(' '),
    duration: duration != null && !Number.isNaN(duration) ? duration : null,
    nb_frames: stream.nb_frames ?? null,
    bitrate: Number.isNaN(bitrate) ? null : bitrate,
    // other types use prettyBytes, which snip does not port
    bitrateText: !Number.isNaN(bitrate) && stream.codec_type === 'audio' ? `${Math.round(bitrate / 1000)} kbps` : null,
    title: title ?? null, language: effectiveLanguage ?? null, data,
    dispositionValue: selectValue,
    edited: hasStreamEdits(streamParams as never),
    isGps: isGpsStream(stream as never),
  };
}

// ---------- GpsMap.tsx (verbatim) ----------
function getGpsTrack(srt: string) {
  const subtitles = parseSrt(srt);
  return subtitles.flatMap((subtitle) => {
    const { index } = subtitle;
    if (index == null) return [];
    const parsed = parseDjiGps1(subtitle.lines) ?? parseDjiGps2(subtitle.lines);
    if (parsed == null) return [];
    return [{ ...parsed, index, raw: subtitle.lines }];
  });
}
const downsample = <T,>(allGpsPoints: T[]) => {
  const maxPointsToShow = 500;
  if (allGpsPoints.length <= maxPointsToShow) return allGpsPoints;
  return Array.from({ length: maxPointsToShow }).flatMap((_, i) => {
    const p = allGpsPoints[Math.floor(i * (allGpsPoints.length / maxPointsToShow))];
    return p != null ? [p] : [];
  });
};

// ffprobe-like streams; `extra` overrides fields
const video = (index: number, extra: Stream = {}): Stream => ({ index, codec_name: 'h264', codec_type: 'video', codec_tag_string: 'avc1', codec_tag: '0x31637661', width: 1920, height: 1080, avg_frame_rate: '30000/1001', duration: '10.4', bit_rate: '2500000', disposition: { default: 1 }, tags: { language: 'eng', title: 'Main', handler_name: 'VideoHandler' }, ...extra });
const audio = (index: number, extra: Stream = {}): Stream => ({ index, codec_name: 'aac', codec_type: 'audio', codec_tag_string: 'mp4a', codec_tag: '0x6134706d', channels: 2, channel_layout: 'stereo', sample_rate: '48000', duration: '10.9', bit_rate: '128000', disposition: { default: 1 }, tags: { language: 'und' }, ...extra });
const thumb = (index: number, extra: Stream = {}): Stream => ({ index, codec_name: 'png', codec_type: 'video', codec_tag_string: 'png', codec_tag: '0x676e7020', width: 500, height: 500, disposition: { attached_pic: 1 }, ...extra });
const subtitle = (index: number, extra: Stream = {}): Stream => ({ index, codec_name: 'subrip', codec_type: 'subtitle', codec_tag_string: 'subrip', codec_tag: '0x0000', disposition: {}, tags: { language: 'ger' }, ...extra });
const attachment = (index: number, extra: Stream = {}): Stream => ({ index, codec_name: 'ttf', codec_type: 'attachment', codec_tag_string: 'ttf', codec_tag: '0x0000', disposition: {}, tags: { filename: 'a.ttf', mimetype: 'font/sfnt' }, ...extra });
const data = (index: number, extra: Stream = {}): Stream => ({ index, codec_name: 'bin_data', codec_type: 'data', codec_tag_string: 'gpmd', codec_tag: '0x67706d64', ...extra });

const djiV1 = (i: number, lng: number, lat: number, t = 0.2) => `${i}\n00:00:${String(Math.floor(i * t) % 60).padStart(2, '0')},${String(Math.floor((i * t % 1) * 1000)).padStart(3, '0')} --> 00:00:${String(Math.floor(i * t + 0.2) % 60).padStart(2, '0')},${String(Math.floor(((i * t + 0.2) % 1) * 1000) % 1000).padStart(3, '0')}\nF/2.8, SS ${(600 + i).toFixed(2)}, ISO 100, EV -1.0, GPS (${lng.toFixed(4)}, ${lat.toFixed(4)}, ${19 + (i % 7)}), D ${(i * 1.5).toFixed(2)}m, H 20.30m, H.S 1.03m/s, V.S 0.00m/s\n\n`;
const djiV2 = (i: number, lat: number, lng: number) => `${i}\n00:00:0${i % 10},000 --> 00:00:0${i % 10},033\n<font size="28">FrameCnt: ${i}, DiffTime: 34ms\n2025-09-15 14:35:09.229\n[iso: 120] [shutter: 1/3388.79] [fnum: 1.7] [ev: 0] [color_md : default] [focal_len: 24.00] [latitude: ${lat.toFixed(6)}] [longitude: ${lng.toFixed(6)}] [rel_alt: 3.700 abs_alt: ${1245 + i}.046] [ct: 5341] </font>\n\n`;

describe('tracks', () => {
  it('generates', async () => {
    const streamsForDefaults = [
      video(0), audio(1), thumb(2), attachment(3), subtitle(4), subtitle(5, { codec_name: 'dvb_teletext' }), subtitle(6, { codec_name: undefined }),
      data(7), data(8, { codec_tag_string: 'gpmd', codec_tag: '0x67706d64', codec_name: 'text' }), data(9, { codec_tag_string: 'texT' }), data(10, { codec_name: 'bin_data', codec_tag_string: undefined }),
      ({ index: 11, codec_type: 'nb_mean', codec_name: 'timed_id3' }), ({ index: 12 }), ({ index: 13, codec_type: undefined, codec_name: 'mp3' }), ({ index: 14, codec_type: 'video', codec_name: undefined }),
      ({ index: 15, codec_type: 'unknown', codec_name: 'bin_data', codec_tag_string: 'gpmd' }),
    ];
    const shouldCopy = streamsForDefaults.map((stream) => ({ stream, expected: shouldCopyStreamByDefault(stream as never) }));
    const thumbnail = streamsForDefaults.map((stream) => ({ stream, expected: isStreamThumbnail(stream as never) }));
    const gps = [
      subtitle(0), subtitle(1, { tags: { handler_name: '\u0010DJI.Subtitle' } }), video(2, { tags: { handler_name: '\u0010DJI.Subtitle' } }), subtitle(3, { guessedType: 'dji-gps-srt' }), video(4, { guessedType: 'dji-gps-srt' }),
      ({ index: 5, codec_type: 'subtitle', tags: { handler_name: 'DJI.Subtitle' } }), subtitle(6, { guessedType: 'other' }), subtitle(7, { tags: undefined }),
    ].map((stream) => ({ stream, expected: isGpsStream(stream as never) }));

    const willPlayer = [];
    for (const hevc of [false, true]) for (const mas of [false, true]) for (const streams of [
      [], [video(0)], [thumb(0)], [thumb(0), video(1)], [video(0, { codec_name: 'hevc' })], [thumb(0, { codec_name: 'hevc' }), audio(1)],
      [video(0, { codec_name: 'prores' })], [video(0, { codec_name: 'mpeg4' }), video(1, { codec_name: 'mpeg2video' })], [video(0, { codec_name: 'tscc2' }), video(1, { codec_name: 'dvvideo' })],
      [video(0, { codec_name: 'mjpeg' }), video(1, { codec_name: 'ffv1' })], [video(0, { codec_name: 'mjpeg' }), video(1, { codec_name: 'vp9' })], [thumb(0, { codec_name: 'hevc' }), video(1, { codec_name: 'hevc' })],
      [video(0, { color_space: 'bt2020nc', color_primaries: 'bt2020' })], [video(0, { color_space: 'bt2020_ncl', color_primaries: 'bt2020' })], [video(0, { color_space: 'bt2020c', color_primaries: 'bt2020' })],
      [video(0, { color_space: 'bt2020_cl', color_primaries: 'bt2020' })], [video(0, { color_space: 'bt2020nc', color_primaries: 'bt709' })], [video(0, { color_space: 'bt709', color_primaries: 'bt2020' })],
      [video(0, { color_space: undefined, color_primaries: 'bt2020' })], [video(0, { codec_name: undefined })], [video(0, { color_space: 'bt2020nc', color_primaries: 'bt2020', codec_name: 'h264' }), audio(1)],
    ]) willPlayer.push({ streams, hevcPlaybackSupported: hevc, isMasBuild: mas, expected: willPlayerProperlyHandleVideo({ streams, hevcPlaybackSupported: hevc, isMasBuild: mas }) });
    const audioNotSupported = [[], [audio(0)], [audio(0, { codec_name: 'ac3' })], [audio(0, { codec_name: 'eac3' }), audio(1, { codec_name: 'dts' })], [audio(0, { codec_name: 'ac3' }), audio(1)], [audio(0, { codec_name: undefined })], [video(0), audio(1, { codec_name: 'dts' })]]
      .map((streams) => ({ streams, expected: isAudioDefinitelyNotSupported(streams as never) }));

    // track selection over the real hook
    const mainPath = '/m/main.mp4';
    const extA = '/e/a.mp4';
    const extB = '/e/b.mp3';
    const mainStreams = [video(0), audio(1), thumb(2), audio(3, { codec_name: 'ac3' }), subtitle(4, { codec_name: 'dvb_teletext' }), data(5), subtitle(6), attachment(7)];
    const defaultIds = Object.fromEntries(mainStreams.map((st) => [st.index, shouldCopyStreamByDefault(st as never)]));
    const mainInitial = { [mainPath]: defaultIds };
    const selectionCases = [
      { mainPath, mainStreams, initial: mainInitial, actions: [
        { op: 'toggleStripAudio' }, { op: 'toggleStripAudio' }, { op: 'toggleStripVideo' }, { op: 'toggleStripThumbnail' }, { op: 'toggleStripSubtitle' }, { op: 'toggleStripAll' }, { op: 'toggleStripAll' }, { op: 'toggleStripAll' },
      ] },
      { mainPath, mainStreams, initial: mainInitial, actions: [
        { op: 'toggleCopyStreamId', path: mainPath, index: 5 }, { op: 'toggleCopyStreamId', path: mainPath, index: 0 }, { op: 'toggleCopyStreamId', path: mainPath, index: 5 }, { op: 'toggleCopyStreamId', path: mainPath, index: 42 },
        { op: 'toggleCopyAllStreamsForPath', path: mainPath }, { op: 'toggleStripAll' }, { op: 'toggleStripAll' }, { op: 'toggleStripAll' },
      ] },
      { mainPath, mainStreams, initial: mainInitial, external: [[extA, [audio(0), audio(1, { codec_name: 'mp3' }), video(2, { codec_name: 'hevc' })]]], actions: [
        { op: 'toggleCopyStreamIds', path: mainPath, filter: { codecType: 'video' } }, { op: 'toggleCopyStreamIds', path: extA, filter: { codecType: 'audio' } }, { op: 'toggleCopyAllStreamsForPath', path: extA },
        { op: 'toggleCopyStreamIds', path: '/nope.mp4', filter: undefined }, { op: 'toggleCopyStreamIds', path: mainPath, filter: { heightAtLeast: 1000 } }, { op: 'toggleCopyStreamIds', path: mainPath, filter: { thumbnail: true } },
        { op: 'only', path: mainPath, filter: { codecType: 'audio' } }, { op: 'only', path: extA, filter: { heightAtLeast: 1 } }, { op: 'only', path: '/nope.mp4', filter: undefined }, { op: 'only', path: mainPath, filter: undefined },
      ] },
      { mainPath: undefined, mainStreams: [], initial: { '/x': { 0: true } }, actions: [{ op: 'toggleStripAll' }, { op: 'toggleStripAudio' }, { op: 'toggleStripThumbnail' }, { op: 'toggleCopyStreamId', path: '/x', index: 0 }] },
      { mainPath, mainStreams, initial: mainInitial, autoExportExtraStreams: true, actions: [{ op: 'toggleCopyStreamId', path: mainPath, index: 5 }, { op: 'toggleCopyStreamId', path: mainPath, index: 5 }, { op: 'toggleCopyStreamId', path: mainPath, index: 6 }] },
      // the filter expression
      { mainPath, mainStreams, initial: mainInitial, actions: [
        { op: 'applyEnabledStreamsFilter', expr: "track.codec_type === 'audio'" }, { op: 'applyEnabledStreamsFilter', expr: "track.codec_type === 'audio'" },
        { op: 'applyEnabledStreamsFilter', expr: 'track.height >= 720' }, { op: 'applyEnabledStreamsFilter', expr: 'track.tags?.language === "ger"' },
        { op: 'applyEnabledStreamsFilter', expr: 'track.index >= 0 && track.index <= 2' }, { op: 'applyEnabledStreamsFilter', expr: 'undefined' }, { op: 'applyEnabledStreamsFilter', expr: "'true'" },
        { op: 'applyEnabledStreamsFilter', expr: 'track.nonexistent.deep' }, { op: 'applyEnabledStreamsFilter', expr: 'track.tags.language' }, { op: 'applyEnabledStreamsFilter', expr: 'nope.' },
      ] },
      { mainPath, mainStreams, initial: mainInitial, actions: [
        { op: 'changeEnabledStreamsFilter', value: '   ' }, { op: 'changeEnabledStreamsFilter', value: "track.codec_name === 'ac3'" }, { op: 'applyEnabledStreamsFilter', expr: undefined },
        { op: 'changeEnabledStreamsFilter', value: "track.codec_type === 'nothing'" }, { op: 'changeEnabledStreamsFilter', value: 'track..height' }, { op: 'changeEnabledStreamsFilter', value: 'track.tags?.language === "ger" && track.index < 10' },
        { op: 'changeEnabledStreamsFilter', value: 'track.tags["language"] === "und"' }, { op: 'applyEnabledStreamsFilter', expr: undefined },
      ] },
      { mainPath: undefined, mainStreams: [], initial: {}, actions: [{ op: 'changeEnabledStreamsFilter', value: 'track' }, { op: 'applyEnabledStreamsFilter', expr: 'track' }] },
    ];
    // sequential: the fake hook slots and the dialog are shared
    const selection: unknown[] = [];
    for (const c of selectionCases) selection.push(await selectionCase(c as Parameters<typeof selectionCase>[0]));

    // external files (App.tsx addStreamSourceFile / removeFile)
    const external = [
      addStreamSourceFileCase({ mainPath, mainStreams, external: [], initial: mainInitial, add: extA, streams: [audio(0), data(1), subtitle(2, { codec_name: 'dvb_teletext' })] }),
      addStreamSourceFileCase({ mainPath, mainStreams, external: [[extA, [audio(0)]]], initial: mainInitial, add: extB, streams: [video(0), video(1)] }),
      addStreamSourceFileCase({ mainPath, mainStreams, external: [[extA, [audio(0)]]], initial: mainInitial, add: extA, streams: [video(0)] }),
      addStreamSourceFileCase({ mainPath, mainStreams, external: [[extA, [audio(0)]]], initial: mainInitial, add: mainPath, streams: [video(0)] }),
      addStreamSourceFileCase({ mainPath: undefined, mainStreams: [], external: [[extA, [audio(0)]]], initial: {}, add: extA, streams: [video(0)] }),
      removeFileCase({ mainPath, mainStreams, external: [[extA, [audio(0)]], [extB, [video(0)]]], initial: { [mainPath]: { 0: true, 5: false }, [extA]: { 0: true }, [extB]: { 0: false } }, remove: extA }),
      removeFileCase({ mainPath, mainStreams, external: [[extA, [audio(0)]], [extB, [video(0)]]], initial: { [mainPath]: { 0: true } }, remove: extB }),
      removeFileCase({ mainPath, mainStreams, external: [], initial: mainInitial, remove: '/never/added.mp4' }),
    ];

    // OffsetEditor handleChange (Number semantics)
    const offsetInputs = ['', '  ', '\t\n', '1.5', '-2', '+3', '.5', '1.', '5.e3', '1e3', '1e', '0x10', '0xFF', '0x', '0b101', '0o17', '-0x10', 'Infinity', '-Infinity', '+Infinity', 'NaN', 'abc', '12abc', '1_000', ' 7 ', '1 2', '.', '1.2.3', '0xA.B', '9007199254740993', '1e309', '4.9e-324'];
    const offsets = offsetInputs.map((input) => {
      const value = input.trim();
      if (value === '') return { input, valid: true, offset: null };
      const offset = Number(value);
      return Number.isNaN(offset) ? { input, valid: false, offset: 'unchanged' } : { input, valid: true, offset };
    });

    // rotation
    const rotationSeq = [360];
    for (let i = 0; i < 7; i++) rotationSeq.push(increaseRotation(rotationSeq[rotationSeq.length - 1]!));
    const rotation = {
      sequence: rotationSeq,
      isSet: [360, 0, 90, 180, 270, 450, 720, -90, 359.5].map((r) => ({ rotation: r, isRotationSet: r !== 360 })),
      effective: [undefined, video(0), video(0, { tags: { rotate: '90' } }), video(0, { tags: { rotate: '-90' } }), video(0, { tags: { rotate: '90.7' } }), video(0, { tags: { rotate: '' } }),
        video(0, { tags: { rotate: 'abc' } }), video(0, { tags: { rotate: '0x5a' } }), video(0, { tags: { rotate: ' 45' } }), video(0, { tags: {} }), thumb(0, { tags: { rotate: '180' } })]
        .flatMap((stream) => [360, 0, 90, 180, 270].map((r) => ({ rotation: r, stream, effective: effectiveRotation(r, stream) }))),
    };

    // rows
    const rowStreams = [video(0), audio(1, { sample_rate: '44100' }), thumb(2), audio(3, { codec_name: 'ac3', channels: 6, channel_layout: '5.1', sample_rate: '48000', bit_rate: '640000', duration: 'N/A' }), subtitle(4, { tags: { title: ' Forced ', language: 'deu' } }),
      attachment(5), data(6, { bit_rate: '1000' }), ({ index: 7, codec_type: 'nb_mean' }), video(8, { avg_frame_rate: '0/0', avg_frame_rate_2: undefined }), video(9, { avg_frame_rate: '25/1', width: 0, duration: '3.9' }), audio(10, { codec_tag: '0x0000', nb_frames: '1234', sample_rate: undefined, channels: undefined }),
      video(11, { codec_name: undefined, codec_tag_string: undefined }), subtitle(12, { tags: { handler_name: '\u0010DJI.Subtitle' }, duration: '2', bit_rate: '1e6' })];
    const rowParams = paramsFromJson([[mainPath, { metadata: [], paramsByStream: [
      [1, { metadata: [['language', 'ENG']] }], [2, { disposition: 'attached_pic' }], [4, { metadata: [['language', 'fre'], ['title', 'x']], tag: 'subrip' }], [6, { disposition: deleteDispositionValue }], [7, { bsfHevcAudInsert: true }],
    ] }]]);
    const rows = [];
    for (const fileDuration of [undefined, 61.7, NaN]) for (const stream of rowStreams) rows.push({ stream, fileDuration: Number.isNaN(fileDuration) ? 'NaN' : fileDuration, kept: true, params: paramsToJson(rowParams), expected: trackRow(stream, mainPath, rowParams, true, fileDuration) });
    const rowsNoParams = rowStreams.map((stream) => ({ stream, fileDuration: 10, kept: false, params: [], expected: trackRow(stream, mainPath, new Map(), false, 10) }));

    // footer
    const footerParams = paramsFromJson([
      [mainPath, { metadata: [], paramsByStream: [[0, { disposition: 'default' }]] }],
      [extA, { metadata: [['title', 'x']] }],
    ]);
    const footerCases = [
      { params: paramsToJson(footerParams), nonCopiedExtra: 0, externalCount: 0, autoExport: false, shortestFlag: false },
      { params: paramsToJson(new Map()), nonCopiedExtra: 2, externalCount: 1, autoExport: true, shortestFlag: true },
      { params: paramsToJson(paramsFromJson([[extA, { metadata: [], paramsByStream: [[0, { tag: 'hvc1' }]] }]])), nonCopiedExtra: 1, externalCount: 2, autoExport: false, shortestFlag: false },
    ].map((c) => {
      const p = paramsFromJson(c.params);
      return { ...c, expected: { haveEdits: haveEdits(p), showAutoExportToggler: c.nonCopiedExtra > 0, exportExtraStreams: c.autoExport && c.nonCopiedExtra > 0, showShortestToggle: c.externalCount > 0, shortestLabel: c.shortestFlag ? 'Shortest' : 'Longest' } };
    });

    // playback selection (App.tsx activeVideoStream / activeAudioStreams, PlaybackStreamSelector.tsx)
    const playbackStreams = [video(0), thumb(1), video(2), audio(3), audio(4), video(5)];
    const playbackCases: unknown[] = [];
    for (const videoIndex of [undefined, 0, 2, 5, 1, 9]) for (const audio of [[], [3], [4, 3], [9]]) {
      const activeVideoStreamIndex = videoIndex;
      const activeAudioStreamIndexes = new Set(audio);
      const videoStreams = playbackStreams.filter((st) => st.codec_type === 'video' && !isStreamThumbnail(st as never));
      const audioStreams = playbackStreams.filter((st) => st.codec_type === 'audio');
      const mainVideoStream = videoStreams[0];
      const mainAudioStream = audioStreams[0];
      const activeVideoStream = (activeVideoStreamIndex != null ? videoStreams.find((stream) => stream.index === activeVideoStreamIndex) : undefined) ?? mainVideoStream;
      let activeAudioStreams: Stream[] = [];
      if (activeAudioStreamIndexes.size > 0) activeAudioStreams = audioStreams.filter((stream) => activeAudioStreamIndexes.has(stream.index));
      if (activeAudioStreams.length === 0 && mainAudioStream != null) activeAudioStreams = [mainAudioStream];
      playbackCases.push({ streams: playbackStreams, videoIndex: videoIndex ?? null, audio, expected: { video: activeVideoStream?.index ?? null, audio: activeAudioStreams.map((st) => st.index), firstAudio: [...activeAudioStreamIndexes][0] ?? null } });
    }
    // handleActiveAudioStreamsChange: Set add/delete keeps first-insertion order
    const toggleSeq: unknown[] = [];
    let set = new Set<number>();
    for (const [index, checked] of [[3, true], [4, true], [3, true], [3, false], [3, true], [4, false]] as [number, boolean][]) {
      const next = new Set(set);
      if (checked) next.add(index); else next.delete(index);
      set = next;
      toggleSeq.push({ index, checked, set: [...set] });
    }

    // SRT → segments, GPS
    const sampleSrt = readFileSync(`${LLC}/src/renderer/src/test/fixtures/sample.srt`, 'utf8');
    const srtSamples = [
      sampleSrt,
      '1\n00:00:01,000 --> 00:00:02,000\nHello\n',
      '1\n00:00:01.000 --> 00:00:02.500\nHello\nWorld\n\n2\n00:00:03,000 --> 00:00:04,000\nSecond\n\n3\n00:00:05,000 --> 00:00:06,000\n',
      '\n\n  1 \n\n00:00:01,000 --> 00:00:02,000\nText without index first\n2\n00:00:01,000 --> 00:00:02,000\n',
      '0\n00:00:01,000 --> 00:00:02,000\nzero index\n\n-1\n00:00:01,000 --> 00:00:02,000\nnegative\n\n01\n00:00:01,000 --> 00:00:02,000\nleading zero\n\n1.5\n00:00:01,000 --> 00:00:02,000\nfloat index\n\n1e2\n00:00:01,000 --> 00:00:02,000\nexp index',
      '1\n00:00:01,000 --> 00:00:02,000\nline1\nnot an index\nline3\n\n2\n00:00:03,000 --> 00:00:04,000\nx\n',
      '1\n00:00:01;000 --> 00:00:02,000\nsemicolon\n\n2\n00:00:01,00 --> 00:00:02,000\nshort ms\n\n3\n00:00:01,000-->00:00:02,000\nno spaces\n\n4\n00:00:01,000 --> 00:00:02,000 \ntrailing space\n\n5\n00:00:01,000  -->\t00:00:02,000\ntabs',
      '1\n99:99:99,999 --> 100:00:00,000\nbig\n\n2\n1:02:03.5 --> 1:02:04,000\nshort hours\n\n3\n00:00:60,000 --> 00:01:00,000\nsixty\n\n4\nx00:00:01,000 --> y00:00:02,000\nprefix',
      '1\r\n00:00:01,000 --> 00:00:02,000\r\ncrlf\r\n\r\n2\r\n00:00:03,000 --> 00:00:04,000\r\nb\r',
      '1\r00:00:01,000 --> 00:00:02,000\rlone cr\n\n2\n00:00:03,000 --> 00:00:04,000\nb',
      '\uFEFF1\n00:00:01,000 --> 00:00:02,000\nbom\n\n',
      '1\n00:00:01,000 --> 00:00:02,000\n  spaced line  \n\t tabbed\t\n',
      '1\n00:00:01,000 --> 00:00:02,000\n00:00:05,000 --> 00:00:06,000\nsecond timing replaces\n',
      '1\n00:00:01,000 --> 00:00:02,000\na\n2\n00:00:03,000 --> 00:00:04,000\nb',
      'garbage\nonly\n\n1abc\n00:00:01,000 --> 00:00:02,000\nx',
      '1\n00:00:01,000 --> 00:00:02,000\n→ arrow ← unicode\n\n2\n00:00:03,000 --> 00:00:04,000\n<html><b>tags</b></html>\n&amp;',
      '99999999999999999999\n00:00:01,000 --> 00:00:02,000\nhuge index',
      '1\n00:00:00,000 --> 00:00:00,020\na\n\n2\n00:00:00,020 --> 00:00:00,040\nb\n\n3\n00:00:00,040 --> 00:00:00,060\nc',
    ];
    const srtSegments = srtSamples.map((text) => ({ text, cues: run(() => parseSrt(text)), segments: run(() => parseSrtToSegments(text)) }));

    const gps1Lines = [
      ['F/2.8, SS 776.89, ISO 100, EV -1.0, GPS (15.0732, 67.9771, 19), D 67.78m, H 20.30m, H.S 1.03m/s, V.S 0.00m/s'],
      ['F/2.8, SS 678.52, ISO 100, EV 0, DZOOM 1.000, GPS (-3.9130, 56.5019, 26), D 0.57m, H 102.40m, H.S 0.00m/s, V.S -0.00m/s'],
      ['F/2.8, SS 1, ISO 100x, EV 0, DZOOM abc, GPS (1, 2, 3), D 4m, H 5m, H.S 6m/s, V.S 7m/s'],
      [' F/2.8, SS 1, ISO 100, EV 0, GPS (1, 2, 3), D 4m, H 5m, H.S 6m/s, V.S 7m/s '],
      ['F/2.8, SS 1, ISO 100, EV 0, GPS (1, 2, 3), D 4m, H 5m, H.S 6m/s, V.S 7m/s, extra'],
      ['F/2.8, SS 1, ISO 100, EV 0, GPS (1, 2, 3), D 4m, H 5m, H.S 6m/s, V.S 7m'],
      ['F/2.8, SS 1, ISO 100, EV 0, GPS (1, 2, 3), D 4m, H 5m, H.S 6m/s, V.S 7mp/s'],
      ['F/1.7, SS 776.89, ISO 100, EV -1.3, DZOOM 1.000, GPS (-3.9130, 56.5019, 26), D 0.57m, H 102.40m, H.S 0.00m/s, V.S -0.00m/s, extra, fields'],
      ['F/1.7,SS 1,ISO 100,EV 0,GPS (1,2,3),D 4m,H 5m,H.S 6m/s,V.S 7m/s'],
      ['nonsense'],
      [''],
      [],
    ];
    const gps1 = gps1Lines.map((lines) => ({ lines, expected: run(() => parseDjiGps1(lines) ?? null) }));
    const gps2Lines = [
      ['<font size="28">FrameCnt: 446, DiffTime: 34ms', '2025-09-15 14:35:09.229', '[iso: 120] [shutter: 1/3388.79] [fnum: 1.7] [ev: 0] [color_md : default] [focal_len: 24.00] [latitude: 62.229033] [longitude: 6.552877] [rel_alt: 3.700 abs_alt: 1245.046] [ct: 5341] </font>'],
      ['<font size="28">FrameCnt: 446, DiffTime: 34ms', '2025-09-15 14:35:09.229', '[iso: 120] [shutter: 1/3388.79] [fnum: 1.7] [ev: 0] [color_md : default] [focal_len: 24.00] [latitude: 62.229033] [longitude: 6.552877] [rel_alt: 3.700 abs_alt: 1245.046] [ct: 5341]', '</font>'],
      ['<font size="28">FrameCnt: 446, DiffTime: 34ms', '2025-09-15 14:35:09.229', '[latitude: -33.8568] [longitude: 151.2153] [abs_alt: 58.1]'],
      ['<font size="28">a', 'b', '[latitude: 1.5] [longitude: 2.5]'],
      ['<font size="28">a', 'b', '[latitude: 1.5] [longitude: 2.5] [abs_alt: abc]'],
      ['<font size="28">a', 'b', '[longitude: 2.5]'],
      ['<font size="28">a', 'b', '[latitude: x] [longitude: 2.5]'],
      ['<font>a', 'b', 'latitude : 1\nlongitude : 2'],
      ['<font>a', 'b', 'latitude:1.5 longitude:2.5'],
      ['<font>a', 'b', 'the time is 12:30 and lat 1'],
      ['<font>a', 'b', ''],
      ['<font>a', 'b'],
      ['<font>a'],
      ['<font>only text</font>'],
      ['<font>a', 'b', 'c', 'd', '[latitude: 1] [longitude: 2]'],
      ['<font>a', 'b', '[a: b: c] [latitude: 1] [longitude: 2]'],
      ['<font>a', 'b', '[latitude: 1] [latitude: 3] [longitude: 2]'],
      ['<font>a', 'b', '[ latitude :  1 ] [ longitude\t:\t2 ]'],
      ['<font>a', 'b', '[latitude: 1] [longitude: 2'],
      ['<font>a', 'b', 'latitude: 1] [longitude: 2]'],
      ['<font>a', 'b', 'x latitude: 1] [longitude: 2]'],
      ['<font>a', 'b', '[latitude: 1 ] [longitude: 2 ]'],
      ['<font size="28">a', 'b', '[latitude: 62.2] [longitude: 6.5] </font>', '<font size="28">second</font>'],
      ['<font size="28">a', 'b', '[latitude: 62.2] [longitude: 6.5]', ''],
      ['<font size="28">a', 'b', '[latitude: 62.2] [longitude: 6.5] &amp; &lt;x&gt; &quot;q&quot; &apos; &#65; &#x42; &foo; &</font>'],
      ['<font size="28">a', 'b', '[latitude: 62.2] [longitude: 6.5] </font>   '],
      ['  <font size="28">a', 'b', '[latitude: 62.2] [longitude: 6.5] </font>'],
      ['<font size="28">a', 'b', '[latitude: 62.2] [longitude: 6.5]', '</FONT>'],
      ['<font size=28>a</font>', 'b', 'c'],
      ['<font size="28">a</font>', 'b', 'c'],
      ['<b>a</b>', 'b', '[latitude: 1] [longitude: 2]'],
      ['plain', 'text', '[latitude: 1] [longitude: 2]'],
      ['<!-- comment -->', 'b', '[latitude: 1] [longitude: 2]'],
      ['<?xml version="1.0"?><font size="28">a', 'b', '[latitude: 1] [longitude: 2]'],
      ['<font size="28">a', 'b', '[latitude: 1] [longitude: 2]'],
      ['<font size="28">a', 'b', '[latitude: 1] [longitude: 2]</font><font size="28">x</font>'],
      ['<font size="28">a', 'b', '[latitude: 1] [longitude: 2]</font>trailing'],
      ['<font size="28">a</font>', 'b', 'c'],
      ['x', '<font>a', 'b', '[latitude: 1] [longitude: 2] </font>', 'trailing'],
      ['<font/>', 'a', 'b', '[latitude: 1] [longitude: 2]'],
      ['<font size=28>a', 'b', '[latitude: 1] [longitude: 2]'],
      ['<font size=28>a</font>', 'b', 'c'],
      ['<font size="28">a</font >', 'b', 'c', '[latitude: 1] [longitude: 2]'],
      ['<font size="2>8">a', 'b', '[latitude: 1] [longitude: 2]</font>'],
      ['<font size="28">a</font><font size="28">x</font>', 'trailing', '[latitude: 1] [longitude: 2]'],
      ['<font size="28">a</font><font size="28">x</font>\ntrailing', 'b', '[latitude: 1] [longitude: 2]'],
      ['<font size="28">a', 'b', '[latitude: 1] [longitude: 2]</font>', '</font>'],
      ['<font size="28">a', 'b', '[latitude: 1] [longitude: 2]</font>', '<font size="28">b'],
      ['<font size="28">a', 'b', '[latitude: 1] [longitude: 2]</font>', '<b>x</b>'],
      ['<font size="28">a', 'b', '[latitude: 1] [longitude: 2]</font>', '<?xml version="1.0"?>'],
      ['<font size="28">a', 'b', '[latitude: 1] [longitude: 2]', '</FONT>'],
      ['<FONT>a', 'b', '[latitude: 1] [longitude: 2]'],
      ['<font size="28">a', 'b', '[latitude: 1] [longitude: 2]', '</font'],
      ['<font size="28">a', 'b', '[latitude: 1] [longitude: 2]&amp;x</font>'],
      ['<font size="28">a', 'b', '[latitude: 1] [longitude: 2]&#65;</font>'],
      ['<font size="28">a', 'b', '[latitude: 1] [longitude: 2]&nbsp;</font>'],
      ['<font size="28">a', 'b', '[latitude: 1] [longitude: 2]</font >'],
      ['<font size="28">a', 'b', '   [latitude: 1] [longitude: 2]   '],
      ['<font size="28">a', 'b', '[latitude: 1] [longitude: 2]', '</font>', '<!-- c -->'],
      ['<font size="28">a', 'b', '[latitude: 1e2] [longitude: -2.5] [abs_alt: 1.5.2]'],
      ['<font size="28">a', 'b', '[latitude:1][longitude:2]'],
      ['<font size="28">a', 'b', '[latitude: 1,2] [longitude: 2 3]'],
      ['<font size="28">a', 'b', '[latitude: (1)] [longitude: [2]]'],
      ['<font size="28">a', 'b', '[latitude:1 longitude:2 abs_alt:3]'],
      ['<font size="28">a', 'b', '[abs_alt:3 latitude:1] [longitude:2]'],
      ['<font size="28">a', 'b', '[latitude: 1e2] [longitude: -2.5] [abs_alt: 1.5.2]</font>'],
      ['<font size="28">a', 'b', '[latitude:1][longitude:2]</font>'],
      ['<font size="28">a', 'b', '[latitude: 1,2] [longitude: 2 3]</font>'],
      ['<font size="28">a', 'b', '[latitude: (1)] [longitude: [2]]</font>'],
      ['<font size="28">a', 'b', '[latitude:1 longitude:2 abs_alt:3]</font>'],
      ['<font size="28">a', 'b', '[abs_alt:3 latitude:1] [longitude:2]</font>'],
      ['<font size="28">a', 'b', 'LATITUDE: 1 LONGITUDE: 2</font>'],
      ['<font size="28">a', 'b', '[latitude: 1 ] [longitude: 2] [abs_alt: -58.1e1]</font>'],
      ['<font size="28">a', 'b', '[latitude: 1] [longitude: 2.5.6]</font>'],
      ['<font size="28">a', 'b', '[latitude: 1] [longitude: 0x10]</font>'],
      ['<font size="28">a', 'b', '[latitude: 1] [longitude:  2]\n[abs_alt: 5]</font>'],
      ['<font size="28">a', 'b', '[latitude: 1] [longitude: 2] [abs_alt: 5] extra words here</font>'],
      ['<font size="28">a', 'b', '[latitude: 1] [longitude: 2', '[abs_alt: 5]</font>'],
    ];
    const gps2 = gps2Lines.map((lines) => ({ lines, expected: run(() => parseDjiGps2(lines) ?? null) }));

    let longV1 = '';
    let longV2 = '';
    for (let i = 1; i <= 1200; i++) longV1 += djiV1(i, 15.0732 + i * 0.0001, 67.9771 - i * 0.0001, 0.2);
    for (let i = 1; i <= 600; i++) longV2 += djiV2(i, 62.229033 + i * 0.00001, 6.552877);
    const gpsTracks = [
      longV1, longV2, djiV1(1, 1, 2) + djiV2(2, 3, 4) + djiV1(3, 5, 6), '', 'nothing here', sampleSrt,
      djiV1(1, 1, 2) + '0\n00:00:01,000 --> 00:00:02,000\nplain\n' + djiV2(2, 3, 4),
      djiV1(1, 1, 2) + '2\n00:00:01,000 --> 00:00:02,000\n<font size="28">a</font>', // format 2 cannot be read → whole track fails
      djiV2(1, 3, 4) + '2\n00:00:01,000 --> 00:00:02,000\n<font size="28">a\nb\n[latitude: x] [longitude: 2]\n',
      '1\n00:00:01,000 --> 00:00:02,000\n' + Array.from({ length: 600 }, (_, i) => djiV1(i + 1, i, -i).split('\n')[2]).join('\n'),
    ].map((srt) => ({ srt, cues: run(() => parseSrt(srt).length), track: run(() => getGpsTrack(srt)), downsampled: run(() => downsample(getGpsTrack(srt)).map((p) => p.index)) }));
    writeFixture('tracks', { shouldCopy, thumbnail, gps, willPlayer, audioNotSupported, selection, external, offsets, rotation, rows, rowsNoParams, footer: footerCases, playback: playbackCases, audioToggle: toggleSeq, srtSegments, gps1, gps2, gpsTracks });

    // ---------- metadata.json ----------
    const nonNative = [];
    for (const outFormat of [undefined, 'mov', 'mp4', 'mkv']) for (const isStream of [false, true]) for (const metadata of [undefined, {}, { title: 'x', language: 'eng', handler_name: 'VideoHandler', creation_time: 'now', encoder: 'Lavf', artist: 'a', comment: '', com_apple_quicktime_location_iso6709: '+37.1234-122.5678/', rotate: '90', title_EN: 'y' }]) {
      nonNative.push({ metadata: entries(metadata), outFormat, isStream, expected: meta.getNonNativeMovMetadataKeys({ metadata, outFormat, isStream }) });
    }
    const effective = [
      [undefined, undefined], [{ a: '1' }, undefined], [undefined, { a: '1' }], [{ a: '1', b: '2' }, { b: '', c: '3' }], [{ b: '2', a: '1' }, { a: '', b: '9' }], [{ a: '' }, { a: '' }], [{}, {}], [undefined, { '1': 'x', '02': 'y', b: 'z' }],
    ].map(([existing, custom]) => ({ existing: entries(existing), custom: entries(custom), expected: entries(meta.getEffectiveMetadata(existing, custom)) }));
    const copyableKeys = { title: 'x', handler_name: 'SoundHandler', Handler_Name: 'Core Media Video', HANDLER_NAME: 'ISO Media', handler_name2: 'handler', other: 'DJI.Subtitle', my_handler: 'x', comment: 'x', 'comment-iTunSMPB-eng': 'x', 'COMMENT-XXX-eng': 'x', 'comment-eng': 'x', 'comment-iTunSMPB': 'x', 'comment-': 'x', COMMENT: '', iTunSMPB: 'x', creation_time: 'x', CREATION_TIME: 'x', filename: 'x', mimetype: 'x', DURATION: 'x', NUMBER_OF_FRAMES: 'x', NUMBER_OF_BYTES: 'x', BPS: 'x', ENCODER: 'x', ENCODER_SETTINGS: 'x', 'BPS-eng': 'x', '_STATISTICS_ENG-foo': 'x', _statistics_: 'x', encoder_settings: 'x', major_brand: 'x', vendor_id: 'x', timecode: 'x', encoder: 'Lavf', '': 'x', '-': 'x', '--': 'x', a_b: 'x', handler_name_2: 'DJI.Subtitle' };
    const copyable = { metadata: entries(copyableKeys), expected: entries(meta.getCopyableMetadata(copyableKeys)) };
    const codecTags = [undefined, 'hevc', 'h264', 'av1', 'vp9', 'mpeg4', 'aac', 'ac3', 'eac3', 'opus', 'flac', 'mp3', 'HEVC', ''].map((codecName) => ({ codecName: codecName ?? null, expected: meta.getCodecTagSuggestions(codecName) }));
    const codecTagValidity = ['avc1', 'hvc1', 'av01', '0x31637668', '0X1F', '0x', '0xzz', '0x1', 'abc', 'abcde', '', 'héé', '😀', '😀😀', '😀a', 'a b', 'avc1 ', 'hev1\n', '12', '0xABCD', '0xabcg'].map((tag) => ({ tag, expected: meta.isValidCodecTag(tag) }));
    const hvc1 = [];
    for (const codec_name of ['hevc', 'h264']) for (const codec_tag_string of ['hvc1', 'hev1', undefined, '']) for (const outFormat of [undefined, 'mp4', 'mov', 'mkv', 'webm']) for (const customTag of [undefined, 'hvc1', 'hev1']) {
      hvc1.push({ stream: { codec_name, codec_tag_string: codec_tag_string ?? null }, outFormat: outFormat ?? null, customTag: customTag ?? null, expected: meta.needsHvc1Tag({ stream: { codec_name, codec_tag_string }, outFormat, customTag }) });
    }
    const creationTimes = ['now', 'now ', 'NOW', '', '2024-12-31T23:59:59Z', '2024-12-31 23:59:59', '20241231235959', '20241231 235959', '23:59:59', '235959', '2024-12-31T23:59:59.123', '2024-12-31T23:59:59.123z', '2024-12-31T23:59:59.', '2024-13-01T00:00:00', '2024-12-31', '24:00:00', '2024-12-31T23:59', '2024-12-31t23:59:59', '2024/12/31 23:59:59', '2024-12-31T23:59:59+01:00', '2024-12-31T23:59:59zZ', '120241231235959', '2024-1-31T23:59:59', '23595', '2024123123595', ' 2024-12-31T23:59:59', '2024-12-31T23:59:59.999999999', '20241231T235959Z', '2 0241231 235959'];
    const creationTime = creationTimes.map((value) => ({ value, expected: meta.isValidCreationTime(value) }));
    const languageCodes = ['eng', 'ENG', 'en', 'engl', 'und', '', 'fil', 'abc ', 'ünï', 'a-b', '123'];
    const languageCode = languageCodes.map((value) => ({ value, expected: meta.isValidLanguageCode(value), lower: meta.isValidLanguageCode(value.toLowerCase()) }));
    const languageSuggestions = { en: meta.getLanguageSuggestions('en'), nb: meta.getLanguageSuggestions('nb').map((s) => s.value), pt_BR: meta.getLanguageSuggestions('pt_BR').map((s) => s.value), bogus: meta.getLanguageSuggestions('zz_QA').map((s) => s.value) };

    // TagEditor
    const tagEditorCases = [
      { existing: undefined, custom: undefined, newTagKey: undefined },
      { existing: { a: '1', b: '2' }, custom: { b: '9', c: '' }, newTagKey: 'd' },
      { existing: { a: '1' }, custom: { a: '1' }, newTagKey: '' },
      { existing: undefined, custom: { x: 'y' }, newTagKey: 'x' },
    ].map(({ existing, custom, newTagKey }) => {
      const effectiveTags = { ...existing, ...custom, ...(newTagKey && { [newTagKey]: '' }) };
      return { existing: entries(existing), custom: entries(custom), newTagKey: newTagKey ?? null, effective: entries(effectiveTags), available: (meta.fileMetadataKeys).filter((key) => effectiveTags[key] == null) };
    });
    const newKeys = ['', 'a=b', '=', 'ab', 'a=b=c', ' 👍'];
    const validateCases = [];
    for (const [tag, value] of [['creation_time', 'now'], ['creation_time', '2024-13-01'], ['creation_time', ''], ['creation_time', 'x'], ['comment', 'anything'], ['language', 'eng'], ['language', 'ENG'], ['language', 'EN'], ['language', 'en'], ['language', ''], ['unknown', 'zzz'], ['language', 'Deutsch'], ['creation_time', '2024-12-31T23:59:59Z']] as [string, string][]) {
      const tagInfo = { ...commonTagInfo, language: { validate: (v: string) => (meta.isValidLanguageCode(v.toLowerCase()) ? undefined : 'Language should be a 3-letter ISO 639-2 code') } };
      validateCases.push({ tag, value, expected: editingTagError(tagInfo, tag, value) ?? null });
    }
    const copyFromCases = [
      { existing: { a: '1', b: '2' }, custom: { b: '9' }, source: { a: '1', b: '2', c: '3', d: '' } },
      { existing: { a: '1' }, custom: { a: '2' }, source: { a: '2' } },
      { existing: undefined, custom: { a: '2' }, source: { a: '2', b: '3' } },
      { existing: { a: '1', b: '1' }, custom: undefined, source: { a: '1', b: '2' } },
      { existing: { a: '1' }, custom: { a: '' }, source: { a: '1' } },
      { existing: { a: '1' }, custom: { a: '' }, source: { a: '' } },
    ].map(({ existing, custom, source }) => {
      const effectiveTags = { ...existing, ...custom };
      const resets: string[] = [];
      const changes: Tags[] = [];
      onCopyFrom(effectiveTags, existing ?? {}, (k) => resets.push(k), (kv) => changes.push(kv))(source);
      return { existing: entries(existing), custom: entries(custom), source: entries(source), effective: entries(effectiveTags), expected: { resets, changes: changes.map(entries) } };
    });

    // params operations
    const mkParams = () => paramsFromJson([[mainPath, { metadata: [['title', 'T'], ['encoder', '']], offset: 1.5, paramsByStream: [[0, { metadata: [['language', 'ENG']], disposition: 'default' }], [2, { metadata: [['title', 'x']], tag: 'hvc1' }]] }], [extA, { metadata: [], paramsByStream: [[1, { bsfHevcAudInsert: true }]] }]]);
    const resetDraft = [];
    for (const [path, streamId] of [[mainPath, undefined], [mainPath, 0], [mainPath, 2], [mainPath, 7], [extA, undefined], [extA, 1], ['/other', undefined]] as [string, number | undefined][]) {
      const p = mkParams();
      const fp = p.get(path);
      if (fp != null) resetParamsDraft(fp, streamId);
      resetDraft.push({ initial: paramsToJson(mkParams()), path, streamId: streamId ?? null, params: paramsToJson(p) });
    }
    const resetAll = [];
    {
      const p = mkParams();
      p.set('/third', { metadata: {}, paramsByStream: new Map([[5, { metadata: [['a', 'b']] }], [6, { disposition: deleteDispositionValue }]]) });
      for (const fileParams of p.values()) { resetParamsDraft(fileParams); for (const streamId of fileParams.paramsByStream!.keys()) resetParamsDraft(fileParams, streamId); }
      resetAll.push({ initial: paramsToJson(mkParams()), params: paramsToJson(p), haveEdits: haveEdits(p) });
    }
    const haveEditsCases = [[], [[mainPath, { metadata: [] }]], [[mainPath, { metadata: [], offset: 0 }]], [[mainPath, { metadata: [], offset: 0.001 }]], [[mainPath, { metadata: [['a', '']] }]], [[mainPath, { metadata: [], paramsByStream: [[0, { disposition: 'default' }]] }]],
      [[mainPath, { metadata: [], paramsByStream: [[0, { tag: 'x' }], [1, { metadata: [['a', 'b']] }]] }]], [[mainPath, { metadata: [], paramsByStream: [[0, { crop: { left: 0, right: 0, top: 0, bottom: 0 }, aspectRatio: { num: 0, den: 1 } }]] }]],
      [[mainPath, { metadata: [], paramsByStream: [[0, { bsfH264Mp4toannexb: false, aspectRatio: { num: 1, den: 1 }, crop: { left: 0, right: 1, top: 0, bottom: 0 } }]] }]]]
      .map((v) => ({ params: v, expected: haveEdits(paramsFromJson(v)) }));

    const allFiles = allFilesMetaFromJson({
      '/m/main.mp4': { streams: [video(0, { tags: { title: 'Main', encoder: 'Lavf', handler_name: 'VideoHandler' } }), audio(1, { tags: { title: 'Commentary', language: 'eng' } }), thumb(2, { tags: { title: 'Cover' } }), attachment(3), subtitle(4)], tags: [['title', 'File'], ['encoder', 'Lavf60'], ['artist', 'A']], duration: '10' },
      '/e/a.mp3': { streams: [audio(0, { tags: { title: 'Song', language: 'nor' } })], tags: [['album', 'X']] },
      '/e/b.mp4': { streams: [video(0, { tags: { title: 'B video' } }), audio(1, { tags: {} })] },
    });
    const dispositionParams = paramsFromJson([
      [mainPath, { metadata: [], paramsByStream: [[1, { disposition: 'attached_pic' }], [2, { disposition: 'llc_disposition_remove' }], [3, { disposition: '' }]] }],
      ['/e/a.mp3', { metadata: [], paramsByStream: [[0, { disposition: 'forced' }]] }],
    ]);
    const effectiveDispositions = [];
    for (const [path, meta2] of Object.entries(allFiles)) for (const stream of meta2.streams) for (const params of [[], paramsToJson(dispositionParams)]) {
      const p = paramsFromJson(params);
      effectiveDispositions.push({ paramsByFile: path, stream, params, expected: getStreamEffectiveDisposition(p, path, stream) ?? null });
    }
    const sameType = [];
    for (const params of [[], paramsToJson(dispositionParams)]) for (const [path, streamId] of [['/m/main.mp4', 0], ['/m/main.mp4', 1], ['/m/main.mp4', 2], ['/m/main.mp4', 3], ['/m/main.mp4', 4], ['/e/a.mp3', 0], ['/m/main.mp4', 9]] as [string, number][]) {
      const p = paramsFromJson(params);
      const all = structuredClone(allFiles);
      sameType.push({ params, path, streamId, expected: otherStreamsOfSameType(all, p, path, streamId).map((st) => st.index) });
    }
    const applyAll = [];
    for (const [path, streamId] of [['/m/main.mp4', 0], ['/m/main.mp4', 1], ['/m/main.mp4', 2], ['/m/main.mp4', 4], ['/e/a.mp3', 0]] as [string, number][]) for (const params of [[], paramsToJson(dispositionParams)]) {
      const p = paramsFromJson(params);
      const others = otherStreamsOfSameType(allFiles, p, path, streamId);
      for (const st of others) setStreamMetadata(p, path, st.index, { language: 'ENG', title: 'All' });
      applyAll.push({ params, path, streamId, tag: 'language+title', count: others.length, after: paramsToJson(p) });
    }
    const copySources = [];
    for (const [editingFile, streamId] of [['/m/main.mp4', null], ['/e/a.mp3', null], ['/m/main.mp4', 0], ['/m/main.mp4', 2], ['/m/main.mp4', 3], ['/e/b.mp4', 1], ['/e/b.mp4', 9]] as [string, number | null][]) for (const params of [[], paramsToJson(dispositionParams)]) {
      const p = paramsFromJson(params);
      copySources.push({ editingFile, streamId, params, expected: (streamId == null ? fileCopyFromSources(allFiles, editingFile, p) : streamCopyFromSources(allFiles, editingFile, streamId, p)).map((s) => ({ ...s, metadata: entries(s.metadata) })) });
    }
    // single file → labels without the basename prefix
    const singleFile = allFilesMetaFromJson({ '/m/main.mp4': { streams: [video(0, { tags: { title: 'V' } }), video(1), audio(2, { tags: { title: 'A', encoder: 'x' } })] } });
    const singleJson = filesMetaJson(singleFile);
    const copySourcesSingle = [0, 1, 2].map((streamId) => ({ allFiles: singleJson, editingFile: '/m/main.mp4', streamId, expected: streamCopyFromSources(singleFile, '/m/main.mp4', streamId, new Map()).map((s) => ({ ...s, metadata: entries(s.metadata) })) }));

    const copyFrom = [];
    for (const [editingFile, streamId] of [['/m/main.mp4', null], ['/m/main.mp4', 1], ['/m/main.mp4', 2], ['/m/main.mp4', 3]] as [string, number | null][]) {
      for (const source of [{ title: 'Copied', language: 'ENG', encoder: 'Lavf', artist: 'A' }, { title: 'Commentary' }, { title: '' }, {}]) {
        const p = paramsFromJson([[editingFile, { metadata: [['artist', 'old']], paramsByStream: streamId == null ? [] : [[streamId, { metadata: [['title', 'edited'], ['language', 'deu']] }]] }]]);
        const existing: Tags = (streamId == null ? allFiles[editingFile]!.format.tags : allFiles[editingFile]!.streams.find((st) => st.index === streamId)!.tags) ?? {};
        const custom = streamId == null ? p.get(editingFile)?.metadata : getStreamParams({ paramsByFile: p, filePath: editingFile, streamId })?.metadata;
        onCopyFrom({ ...existing, ...custom }, existing, (key) => (streamId == null ? resetFileTag(p, editingFile, key) : resetStreamTag(p, editingFile, streamId, key)), (kv) => (streamId == null ? setFileMetadata(p, editingFile, kv) : setStreamMetadata(p, editingFile, streamId, kv)))(source);
        copyFrom.push({ editingFile, streamId, source: entries(source), initial: [[editingFile, { metadata: [['artist', 'old']], paramsByStream: streamId == null ? [] : [[streamId, { metadata: [['title', 'edited'], ['language', 'deu']] }]] }]], after: paramsToJson(p) });
      }
    }
    // editing operations on an empty ParamsByFile
    const ops: unknown[] = [];
    const emptyOps = [
      { name: 'setFileMetadata', run: (p: Params) => setFileMetadata(p, '/m/main.mp4', { title: 'T', encoder: '' }) },
      { name: 'setFileMetadata twice', run: (p: Params) => { setFileMetadata(p, '/m/main.mp4', { title: 'T', encoder: '' }); setFileMetadata(p, '/m/main.mp4', { encoder: 'E', b: '2' }); } },
      { name: 'resetFileTag (missing)', run: (p: Params) => resetFileTag(p, '/m/main.mp4', 'nope') },
      { name: 'setStreamMetadata', run: (p: Params) => setStreamMetadata(p, '/m/main.mp4', 4, { language: 'ENG', title: 'S' }) },
      { name: 'setStreamMetadata twice + reset', run: (p: Params) => { setStreamMetadata(p, '/m/main.mp4', 4, { language: 'ENG' }); setStreamMetadata(p, '/m/main.mp4', 4, { language: 'deu', title: 'x' }); resetStreamTag(p, '/m/main.mp4', 4, 'title'); resetStreamTag(p, '/m/main.mp4', 4, 'nope'); } },
      { name: 'setStreamDisposition', run: (p: Params) => {
        for (const v of ['default', 'attached_pic', deleteDispositionValue, unchangedDispositionValue, '', 'bogus']) {
          // Stream row onDispositionChange
          let newDisposition: string | undefined;
          const parsed = contentDispositionOptionsSchema.safeParse(v);
          if (parsed.success) newDisposition = parsed.data as string;
          else if (v === deleteDispositionValue) newDisposition = deleteDispositionValue;
          updateStreamParams(p, '/m/main.mp4', 0, (params) => { params.disposition = newDisposition; });
        }
        for (const [path, streamId, v] of [['/m/main.mp4', 1, 'forced'], ['/e/b.mp4', 0, 'comment']] as [string, number, string][]) updateStreamParams(p, path, streamId, (params) => { params.disposition = contentDispositionOptionsSchema.parse(v); });
      } },
      { name: 'offset', run: (p: Params) => { updateFileParams(p, '/e/b.mp4', (fp) => { fp.offset = 1.5; }); updateFileParams(p, '/e/b.mp4', (fp) => { fp.offset = undefined; }); } },
    ];
    for (const op of emptyOps) { const p = new Map<string, FileParams>(); op.run(p); ops.push({ name: op.name, after: paramsToJson(p), haveEdits: haveEdits(p) }); }

    const notices = [];
    for (const outFormat of [undefined, 'mp4', 'mkv']) for (const preserveMovData of [false, true]) for (const isStream of [false, true]) for (const metadata of [undefined, {}, { encoder: 'x', title: 'y' }, { foo: 'bar' }, { foo: '' }]) {
      const nonNativeKeys = meta.getNonNativeMovMetadataKeys({ metadata, outFormat, isStream });
      notices.push({ outFormat: outFormat ?? null, preserveMovData, isStream, metadata: entries(metadata), shown: !(outFormat == null || !['ismv', 'ipod', 'mp4', 'mov'].includes(outFormat) || preserveMovData || nonNativeKeys.length === 0) });
    }

    writeFixture('metadata', { nonNative, effective, copyable, codecTags, codecTagValidity, hvc1, creationTime, languageCode, languageSuggestions, tagEditor: tagEditorCases, newKeys: newKeys.map((k) => ({ key: k, valid: !k.includes('=') })), validate: validateCases, copyFromPlans: copyFromCases, resetDraft, resetAll, haveEdits: haveEditsCases, allFiles: filesMetaJson(allFiles), dispositionParams: paramsToJson(dispositionParams), effectiveDispositions, sameType, applyAll, copySources, copySourcesSingle, copyFrom, ops, notices });
  });
});
