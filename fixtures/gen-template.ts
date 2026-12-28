// Fixtures for output file name templates and segment expressions (Rust: template.rs, expressions.rs).
import { vi, describe, it } from 'vitest';
import path from 'node:path';

vi.mock('/Users/stan/Projects/learn/lossless-cut/src/renderer/src/worker/eval', () => ({
  // like the real worker: exceptions come back as `${e}` and the caller rejects with `new Error(that)`
  default: async (code: string, context: Record<string, unknown>) => {
    const contextJson = JSON.stringify(context);
    try {
      return Function(`with (this) { return (${code}); }`).call({ ...JSON.parse(contextJson) });
    } catch (e) {
      throw new Error(`${e}`);
    }
  },
}));

// English strings, with `{{var}}` interpolation as the en resources do.
vi.mock('i18next', () => ({
  default: { t: (key: string, opts?: Record<string, unknown>) => key.replace(/{{(\w+)}}/g, (_, k) => String(opts?.[k])) },
}));

const { fakeMain, writeFixture } = await import('./setup');

const LLC = '/Users/stan/Projects/learn/lossless-cut/src/renderer/src';
const { formatDuration } = await import(`${LLC}/util/duration`);

type Seg = { start: number, end: number | null, name?: string, tags?: Record<string, string> };
type SourceFile = { path: string, stats?: { size?: number, mtime?: number } };

const formatTimecode = ({ seconds, fileNameFriendly }: { seconds: number | undefined, fileNameFriendly?: boolean }) => formatDuration({ seconds, fileNameFriendly });

async function loadTemplate(os: 'mac' | 'win' | 'linux', isDev = false) {
  fakeMain.isMac = os === 'mac';
  fakeMain.isWindows = os === 'win';
  fakeMain.isDev = isDev;
  vi.resetModules();
  // dynamic import on purpose: the OS flags are read at module load, so the module must be re-imported
  return (await import(`${LLC}/util/outputNameTemplate`)) as unknown as {
    getTemplateProblems: (p: unknown) => { error?: string, sameAsInputFileNameWarning?: boolean },
    defaultCutFileTemplate: string, defaultCutMergedFileTemplate: string, defaultMergedFileTemplate: string, maxFileNameLength: number,
    generateCutFileNames: (p: unknown) => Promise<{ fileNames: string[], originalFileNames?: string[], problems: { error?: string, sameAsInputFileNameWarning?: boolean } }>,
    generateCutMergedFileNames: (p: unknown) => Promise<{ fileNames: string[], originalFileNames?: string[], problems: { error?: string } }>,
    generateMergedFileNames: (p: unknown) => Promise<{ fileNames: string[], originalFileNames?: string[], problems: { error?: string } }>,
  };
}

function withOs(os: 'mac' | 'win' | 'linux') {
  return { os: os === 'mac' ? 'Mac' : os === 'win' ? 'Windows' : 'Linux' };
}

describe('template', () => {
  const sourceFile: SourceFile = { path: '/media/My Video.mp4', stats: { size: 123456, mtime: 1700000000000 } };
  const segments: Seg[] = [
    { start: 0, end: 10, name: 'Intro: part 1?', tags: { myTag: 'tag value/1' } },
    { start: 61.5, end: 125.25 },
    { start: 200, end: 250, name: '日本語ラベル' },
  ];

  it('problems', async () => {
    // getTemplateProblems is private, so reach it through the generator with templates that are plain string literals.
    const names: string[][] = [
      ['ok.mp4'], ['a:b.mp4'], ['a<b>.mp4', 'fine'], ['tab\t.mp4'], ['sub/ok.mp4'], ['a\\b.mp4'], ['a ', 'b.'], ['x'.repeat(200) + '.mp4'],
      ['My Video.mp4'], [''], ['dup.mp4', 'dup.mp4'], ['dup.mp4', 'other.mp4', 'dup.mp4'], ['é.mp4'], ['a\u0001b.mp4'], ['q?r', 'a|b'],
    ];
    const cases: unknown[] = [];
    for (const os of ['mac', 'win', 'linux'] as const) {
      for (const isDev of [false, true]) {
        const m = await loadTemplate(os, isDev);
        for (const safe of [true, false]) {
          for (const fileNames of names) {
            for (const outputDir of ['/out', '.']) {
              const template = `\${JSON.parse(${JSON.stringify(JSON.stringify(fileNames))})[SEG_NUM_INT - 1]}`;
              cases.push({ os, isDev, safe, fileNames, outputDir, filePath: '/media/My Video.mp4', expected: await m.generateCutFileNames({
                fileDuration: 300, segmentsToExport: fileNames.map((_, i) => ({ start: i, end: i + 1, originalIndex: i })), template, formatTimecode,
                isCustomFormatSelected: false, fileFormat: 'mp4', sourceFile, outputDir, safeOutputFileName: safe, maxLabelLength: 100,
                outputFileNameMinZeroPadding: 0, exportCount: 0, currentFileExportCount: 0,
              }) });
            }
          }
        }
      }
    }
    writeFixture('template-problems', { cases });
  });

  it('generation', async () => {
    const m = await loadTemplate('linux');
    const cases: unknown[] = [];
    const nowSpy = vi.spyOn(Date, 'now');
    const templateVars = [
      '${FILENAME}', '${FILES[0].path}|${FILES[0].name}|${FILES[0].size}|${FILES[0].mtime}|${FILES[0].atime}', '${EXT}',
      'l=${SEG_LABEL}', 'n=${SEG_NUM}/${SEG_NUM_INT}/${SELECTED_SEG_NUM}/${SELECTED_SEG_NUM_INT}', 's=${SEG_SUFFIX}',
      'e=${EPOCH_MS}', '${CUT_FROM}|${CUT_FROM_NUM.toFixed(2)}|${CUT_TO}|${CUT_TO_NUM}|${CUT_DURATION}',
      't=${SEG_TAGS.myTag}|${SEG_TAGS.MYTAG}|${SEG_TAGS.other}', 'c=${FILE_EXPORT_COUNT}/${EXPORT_COUNT}', '${FILES.map((f) => f.name).join("+").toUpperCase()}',
      '${typeof SEG_LABEL} ${SEG_LABEL.length}', '${SEG_NUM.padStart(4, "0")}', 'FAIL${NOPE}', '${1+1}', '', 'x${FILENAME.slice(0,2)}', '${CUT_FROM_NUM}',
    ];
    for (const template of templateVars) {
      for (const safe of [true, false]) {
        for (const maxLabelLength of [100, 500, 3, 0]) {
          for (const segs of [segments, [], [segments[1]!]]) {
            nowSpy.mockReturnValue(1700000000123);
            cases.push({
              template, safe, maxLabelLength, segs, minPad: 0, fileDuration: 300, exportCount: 2, currentFileExportCount: 0,
              expected: await m.generateCutFileNames({
                fileDuration: 300, segmentsToExport: segs.map((s, i) => ({ ...s, originalIndex: i })), template, formatTimecode,
                isCustomFormatSelected: false, fileFormat: 'mp4', sourceFile, outputDir: '/out', safeOutputFileName: safe, maxLabelLength,
                outputFileNameMinZeroPadding: 0, exportCount: 2, currentFileExportCount: 0,
              }),
            });
          }
        }
      }
    }
    // extension / custom format / padding / truncation
    for (const [isCustom, fileFormat, src] of [[false, 'mp4', sourceFile], [false, 'mov', sourceFile], [true, 'matroska', sourceFile], [true, 'ipod', sourceFile], [true, 'mpegts', sourceFile], [true, 'webm', { path: '/a/b/noext' }]] as const) {
      for (const safe of [true, false]) {
        nowSpy.mockReturnValue(5);
        cases.push({
          template: '${FILENAME}${EXT} ${\'ä\'.repeat(300)} ${SEG_SUFFIX} ${SEG_NUM}', safe, maxLabelLength: 500, segs: [{ start: 1, end: 2, name: 'label' }], minPad: 3, fileDuration: 300, exportCount: 0, currentFileExportCount: 0,
          isCustom, fileFormat, src,
          expected: await m.generateCutFileNames({
            fileDuration: 300, segmentsToExport: [{ start: 1, end: 2, name: 'label', originalIndex: 0 }], template: '${FILENAME}${EXT} ${\'ä\'.repeat(300)} ${SEG_SUFFIX} ${SEG_NUM}', formatTimecode,
            isCustomFormatSelected: isCustom, fileFormat, sourceFile: src, outputDir: '/out', safeOutputFileName: safe, maxLabelLength: 500,
            outputFileNameMinZeroPadding: 3, exportCount: 0, currentFileExportCount: 0,
          }),
        });
      }
    }
    // same as input / duplicate
    for (const [template, outputDir, segs] of [['${FILENAME}${EXT}', '/media', segments], ['${FILENAME}${EXT}', '/out', segments], ['${FILENAME}${EXT}', '/out', [segments[1]!]], ['${EXT}', '/out', segments]] as const) {
      cases.push({
        template, safe: false, maxLabelLength: 100, segs, minPad: 0, fileDuration: 300, exportCount: 0, currentFileExportCount: 0, outputDir,
        expected: await m.generateCutFileNames({
          fileDuration: 300, segmentsToExport: segs.map((s, i) => ({ ...s, originalIndex: i })), template, formatTimecode,
          isCustomFormatSelected: false, fileFormat: 'mp4', sourceFile, outputDir, safeOutputFileName: false, maxLabelLength: 100,
          outputFileNameMinZeroPadding: 0, exportCount: 0, currentFileExportCount: 0,
        }),
      });
    }
    // fallback: two Date.now calls
    nowSpy.mockReturnValue(1);
    const calls: number[] = [];
    nowSpy.mockImplementation(() => { calls.push(1); return 7 + calls.length; });
    cases.push({ template: '${FILENAME}', safe: true, maxLabelLength: 100, segs: segments, minPad: 0, fileDuration: 300, exportCount: 0, currentFileExportCount: 0, now: [8, 9], outputDir: '/out',
      expected: await m.generateCutFileNames({ fileDuration: 300, segmentsToExport: segments.map((s, i) => ({ ...s, end: s.end ?? undefined, originalIndex: i })), template: '${FILENAME}', formatTimecode, isCustomFormatSelected: false, fileFormat: 'mp4', sourceFile, outputDir: '/out', safeOutputFileName: true, maxLabelLength: 100, outputFileNameMinZeroPadding: 0, exportCount: 0, currentFileExportCount: 0 }) });
    nowSpy.mockRestore();

    const merged: unknown[] = [];
    nowSpy.mockReturnValue(42);
    for (const template of ['${FILENAME}-cut-merged-${EPOCH_MS}${EXT}', '${SEG_LABEL.length}|${typeof SEG_LABEL} ${FILES.length} ${FILE_EXPORT_COUNT} ${EXPORT_COUNT} ${SEG_NUM_INT}', '${NOPE}', '${FILENAME}']) {
      for (const safe of [true, false]) {
        for (const segLabels of [['a', 'b:c'], ['one'], []]) {
          merged.push({ kind: 'cutMerged', template, safe, segLabels, maxLabelLength: 2, exportCount: 1, currentFileExportCount: 4, outputDir: '/out', sourceFile, epochMs: 42,
            expected: await m.generateCutMergedFileNames({ template, isCustomFormatSelected: true, fileFormat: 'matroska', sourceFile, outputDir: '/out', safeOutputFileName: safe, maxLabelLength: 2, exportCount: 1, currentFileExportCount: 4, segLabels, epochMs: 42 }) });
        }
      }
    }
    for (const template of ['${FILENAME}-merged-${EPOCH_MS}${EXT}', '${FILES.map((f) => f.name).join("+")} ${SEG_LABEL.join("+")} ${typeof FILE_EXPORT_COUNT} ${typeof SEG_NUM}', '${FILENAME}${EXT}', 'x'.repeat(300) + '${EXT}']) {
      for (const safe of [true, false]) {
        merged.push({ kind: 'merged', template, safe, maxLabelLength: 100, exportCount: 0, outputDir: '/out', sourceFiles: [sourceFile, { path: '/other/Second.CLIP.mkv' }, { path: '/x/y/z.MOV' }], epochMs: 1700000000000,
          expected: await m.generateMergedFileNames({ template, isCustomFormatSelected: false, fileFormat: 'mp4', sourceFiles: [sourceFile, { path: '/other/Second.CLIP.mkv' }, { path: '/x/y/z.MOV' }], outputDir: '/out', safeOutputFileName: safe, maxLabelLength: 100, exportCount: 0, epochMs: 1700000000000 }) });
      }
    }
    nowSpy.mockRestore();
    writeFixture('template', {
      defaults: { cut: m.defaultCutFileTemplate, cutMerged: m.defaultCutMergedFileTemplate, merged: m.defaultMergedFileTemplate, maxFileNameLength: m.maxFileNameLength },
      cases, merged,
    });
  });
});

describe('expressions', () => {
  it('cases', async () => {
  const cases: unknown[] = [];
  const segments = [
    { start: 0, end: 3, name: 'My label', tags: { myTag: 'tag value' }, selected: true },
    { start: 60.5, end: 65, name: 'other', tags: {}, selected: false },
    { start: 70, end: undefined as number | undefined, name: '', tags: { even: 'x' }, selected: true },
  ];
  // The TS logic lives inside React hooks; replicate the pure core exactly (matchSegment/mutateSegment/safeSetCutSegments).
  // in-process stand-in for the worker: structured clone keeps `end: undefined` (JSON would drop it)
  const safeishEval = async (code: string, context: Record<string, unknown>) => Function(`with (this) { return (${code}); }`).call({ ...structuredClone(context) });
  const matchSegment = async (seg: typeof segments[number], index: number, expr: string) => (await safeishEval(expr, { segment: getScopeSegment(seg, index) })) === true;
  const getScopeSegment = (seg: typeof segments[number], index: number) => {
    const { start, end, name, tags } = seg;
    return { index, label: name, start, end: end ?? undefined, duration: end != null ? end - start : 0, tags: { ...tags } };
  };
  const safeSetCutSegments = (segs: typeof segments, clampDuration?: number) => segs.flatMap(({ start, end, ...rest }) => {
    const clampValue = (val: number | undefined | null) => {
      if (val == null || Number.isNaN(val)) return undefined;
      const clamped = Math.max(val, 0);
      return clampDuration == null ? clamped : Math.min(clamped, clampDuration);
    };
    const startClamped = clampValue(start) ?? 0;
    const endClamped = clampValue(end);
    return endClamped == null || endClamped <= startClamped ? [{ ...rest, start: startClamped }] : [{ ...rest, start: startClamped, end: endClamped }];
  });

  const select = async (segs: typeof segments, expr: string) => {
    try {
      if (expr.trim().length === 0) return { error: 'Please enter a JavaScript expression.' };
      const matched = (await Promise.all(segs.map(async (seg, index) => ((await matchSegment(seg, index, expr)) ? [seg] : [])))).flat();
      if (matched.length === 0) return { error: 'No segments match this expression.' };
      if (matched.length === segs.length) return { error: 'All segments match this expression.' };
      return { selected: matched };
    } catch (err) {
      return { error: `Expression failed: ${String(err)}` };
    }
  };
  const mutate = async (segs: typeof segments, expr: string, fileDuration: number | undefined) => {
    try {
      if (expr.trim().length === 0) return { error: 'Please enter a JavaScript expression.' };
      // structured clone keeps `end: undefined`, JSON does not, so evaluate in-process
      const mutated = (await Promise.all(segs.map(async (seg, index) => {
        if (!seg.selected) return seg;
        const response = await safeishEval(expr, { segment: getScopeSegment(seg, index) });
        if (typeof response !== 'object' || response == null) throw new Error(`Invariant failed: ${'The expression must return an object'}`);
        const ret: Record<string, unknown> = {};
        if ('label' in response) {
          if (typeof response.label !== 'string') throw new Error('"label" must be a string');
          ret.name = response.label;
        }
        if ('start' in response) {
          if (typeof response.start !== 'number') throw new Error('"start" must be a number');
          ret.start = response.start;
        }
        if ('end' in response) {
          if (!(typeof response.end === 'number' || response.end === undefined)) throw new Error('"end" must be a number');
          ret.end = response.end;
        }
        if ('tags' in response) {
          if (typeof response.tags !== 'object' || response.tags == null || Array.isArray(response.tags) || Object.values(response.tags).some((v) => typeof v !== 'string')) throw new Error('"tags" must be an object of strings');
          ret.tags = response.tags;
        }
        return { ...seg, ...ret } as typeof segments[number];
      })));
      return { segments: safeSetCutSegments(mutated as never, fileDuration) };
    } catch (err) {
      return { error: `Expression failed: ${String(err)}` };
    }
  };

  for (const expr of [
    'segment.duration < 5', 'segment.start > 60', "segment.label === 'My label'", "segment.label.startsWith('My lab')", '/^My label/.test(segment.label)',
    "segment.tags.myTag === 'tag value'", 'segment.end == null', 'true', 'false', 'truthy', '1', 'segment', 'new Error("x")', 'nope', '', '   ', 'segment.tags.even', 'Boolean(segment.end)',
  ]) {
    cases.push({ kind: 'select', expr, expected: await select(segments, expr) });
    cases.push({ kind: 'select', expr, segments: [], expected: await select([], expr) });
  }
  for (const [expr, fileDuration] of [
    ['{ start: segment.start - 5, end: segment.end + 5 }', 100], ['{ start: segment.start - 5, end: segment.end + 5 }', undefined], ['{ start: segment.start + 5, end: segment.end - 5 }', undefined],
    ['{ start: segment.start - 5, end: segment.start + 5 }', undefined], ['{ label: `${segment.label} ${segment.index + 1}` }', undefined],
    ["{ tags: (segment.index + 1) % 2 === 0 ? { ...segment.tags, even: 'true' } : segment.tags }", undefined], ['{ end: undefined }', undefined],
    ['{ ...(segment.end == null && { end: segment.start + 5 }) }', undefined], ['{ start: NaN, foo: 1 }', 10], ['{ start: "a" }', undefined], ['{ label: 1 }', undefined],
    ['{ end: "x" }', undefined], ['{ tags: { a: 1 } }', undefined], ['{ tags: null }', undefined], ['{ tags: [1] }', undefined], ['{ tags: "x" }', undefined], ['{}', undefined], ['1', undefined], ['null', undefined],
    ['"x"', undefined], ['nope', undefined], ['', undefined], [' ', undefined], ['{ end: segment.start }', undefined], ['{ start: -10 }', 5], ['{ tags: Object.fromEntries([[segment.label, "v"]]) }', undefined],
  ] as const) {
    cases.push({ kind: 'mutate', expr, fileDuration, expected: await mutate(segments, expr, fileDuration) });
  }
  const label = (segs: typeof segments, value: string) => segs.map((s) => (s.selected ? { ...s, name: value } : s));
  cases.push({ kind: 'label', value: 'New name', expected: { segments: label(segments, 'New name') } });
  cases.push({ kind: 'label', value: '', segments: [], expected: { segments: label([], '') } });
  writeFixture('expressions', { cases });
  });
});
