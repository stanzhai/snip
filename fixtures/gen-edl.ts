// Fixtures for edl.rs / project.rs (specs/segments.md §7–§10, §13): every EDL parser and exporter of
// edlFormats.ts / cmx3600.ts / edlStore.ts, plus the csv-parse / csv-stringify / JSON5 library behaviour
// they rely on. Outputs are recorded verbatim (NaN/Infinity as {"$num": "..."}).
import { describe, it, vi } from 'vitest';
import { mkdtempSync, writeFileSync, readFileSync, mkdirSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { writeFixture, LLC } from './setup';
import * as edl from '/Users/stan/Projects/learn/lossless-cut/src/renderer/src/edlFormats';
import * as edlStore from '/Users/stan/Projects/learn/lossless-cut/src/renderer/src/edlStore';
import { llcProjectV1Schema, llcProjectV2Schema } from '/Users/stan/Projects/learn/lossless-cut/src/renderer/src/types';
import { getImportProjectType, getSuffixedOutPath } from '/Users/stan/Projects/learn/lossless-cut/src/renderer/src/util';
import { parse as csvParse } from '/Users/stan/Projects/learn/lossless-cut/node_modules/csv-parse/lib/sync.js';
import { stringify as csvStringify } from '/Users/stan/Projects/learn/lossless-cut/node_modules/csv-stringify/lib/sync.js';
import JSON5 from '/Users/stan/Projects/learn/lossless-cut/node_modules/json5/lib/index.js';
import parseCmx from '/Users/stan/Projects/learn/lossless-cut/src/renderer/src/cmx3600';
// cue-parser is CommonJS and edlStore loads it through `window.require`; do the same here.
const cueParser: { parse: (filename: string) => unknown } = window.require('cue-parser');

vi.mock('i18next', () => {
  const t = (key: string) => key;
  const i18n = { t, changeLanguage: async () => undefined, on() {}, off() {}, use: () => i18n, init: () => undefined, language: 'en', dir: () => 'ltr', createInstance: () => i18n };
  return { default: i18n, t };
});
// edlStore imports the dialog module (sweetAlert/React); only its name is needed here.
vi.mock('/Users/stan/Projects/learn/lossless-cut/src/renderer/src/dialogs', () => ({
  askForYouTubeInput: async () => [],
  showOpenDialog: async () => ({ canceled: true, filePaths: [] }),
}));

type Err = { name: string, message: string, issues?: unknown, code?: unknown };
type RunResult<T> = { out: T } | { err: Err };
const errInfo = (err: unknown): Err => {
  const e = err as Error & { issues?: unknown, code?: unknown };
  return { name: e.name, message: e.message, ...(e.issues ? { issues: e.issues } : {}), ...(e.code != null ? { code: e.code } : {}) };
};
const run = <T,>(fn: () => T): RunResult<T> => {
  try { return { out: fn() }; } catch (err) { return { err: errInfo(err) }; }
};
const runAsync = async <T,>(fn: () => Promise<T>): Promise<RunResult<T>> => {
  try { return { out: await fn() }; } catch (err) { return { err: errInfo(err) }; }
};

// JSON cannot hold NaN/Infinity (JSON.stringify turns them into null): keep them explicit.
// Mirrors JSON.stringify (undefined properties dropped, NaN/Infinity kept explicit).
const sanitize = (v: unknown): unknown => {
  if (typeof v === 'number' && !Number.isFinite(v)) return { $num: String(v) };
  if (typeof v === 'undefined') return null;
  if (Array.isArray(v)) return v.map(sanitize);
  if (v !== null && typeof v === 'object') {
    const o: Record<string, unknown> = {};
    for (const [k, val] of Object.entries(v as Record<string, unknown>)) {
      if (val === undefined) continue;
      // defineProperty: an own key named `__proto__` must not rewire the object's prototype
      Object.defineProperty(o, k, { value: sanitize(val), writable: true, enumerable: true, configurable: true });
    }
    return o;
  }
  return v;
};
// A JS value as a tree that keeps key order (objects as entry arrays) and `undefined`: for JSON5.stringify inputs.
const toTree = (v: unknown): unknown => {
  if (typeof v === 'number' && !Number.isFinite(v)) return { $num: String(v) };
  if (typeof v === 'undefined') return { $undefined: true };
  if (Array.isArray(v)) return v.map(toTree);
  if (v !== null && typeof v === 'object') return { $entries: Object.entries(v as Record<string, unknown>).map(([k, val]) => [k, toTree(val)]) };
  return v;
};

const tmp = mkdtempSync(path.join(tmpdir(), 'llc-edl-'));
const tmpFile = (name: string, data: string | Uint8Array) => {
  const p = path.join(tmp, name);
  writeFileSync(p, data);
  return p;
};
let fileI = 0;
const tmpAuto = (data: string | Uint8Array) => tmpFile(`f${fileI++}`, data);

// eslint-disable-next-line @typescript-eslint/no-explicit-any
type Any = any;
type Seg = { start: number, end?: number | undefined, name?: string | undefined, tags?: Record<string, string> };

const csvRawCases: string[] = [
  '', 'a,b', 'a,b\n', '\n', 'a\nb', 'a,b\n1', '"a",b', '"a""b"', '"a"b', 'ab"c', '"a', 'a\r\nb', 'a\rb', 'a\r\nb\rc', 'a\n\r\nb',
  'a,b,c\n1,2,3\n1,2', '\ufeffa,b', '"a\nb"', '"a",\n', ',,', 'a,,b', 'a,"b"', '"",x', 'a,"b" c', 'x,"a"y', '"a" "b"', '1,"2"',
  'a\tb', '"a"\r\n', 'a\r', 'a\rb\n', '"a""b",c', 'a,""b', '"a"b"c', '"""",""""\n', '\ufeff"a"\n', 'ünïcode,ç', '"ü"",x', 'a\n\n\nb',
  'a,b,\n,,', '"\n",x', '1,2\r\n3\r\n', '"a""', 'a"b', '""""', '","', '\n"a"', 'a\n"b', 'a,b\n"', '"a",b\n"b"', 'x,y\n"z', ',',
  'a,b\n\n', '"a"\n"b"\n"c"', 'a,"b\nc"', 'a,"b\rc"', 'a,"b\r\nc"', '"a"x,b', '"a" ,b', '"a"",b', '"a"""', ',"a"', '"",', '""""',
  '"a"b"c",d', 'x,"a"b,y', 'é,ü', '"é","ü"', '\ufeff', '\ufeff\n', ' \ufeffa', 'a\rb\rc', 'a\r\nb\rc\nd', 'a\nb\r\nc', 'a,b,c\n1,2,\n1,,3',
  'a,b,c\n1,2,3,4', 'a\nb,c', '1,2\n,\n3,4', 'a,b\n,\n', 'a,"b" \n', '"a"\t,b', 'a,\r\nb', 'a,b\r\n\r\n', 'a\r\nb\n',
];

const csvCases: { csv: string, parser: 'time' | 'frames', fps?: number }[] = [
  { csv: 'Start,End,Name\n00:00:01.500,00:00:02.000,Hi\n', parser: 'time' },
  { csv: 'Start,End,Name,tag1,tag2\n1,2,Hi,a,b\n3,4,Yo,,c\n5,,Marker, x ,\n', parser: 'time' },
  { csv: '1,2,Hi\n3,4\n5\n,2,NoStart\nabc,def,BothBad\n', parser: 'time' },
  { csv: '1,2,Hi, v1 , v2 \n', parser: 'time' },
  { csv: '0,10\n20,30\n', parser: 'time' },
  { csv: '0,10\n20,30\n40,50\n', parser: 'time' },
  { csv: '\ufeffStart,End,Name\r\n1,2,Hi\r\n', parser: 'time' },
  { csv: '0,10\n1,2,extra\n', parser: 'time' },
  { csv: '', parser: 'time' },
  { csv: '\n', parser: 'time' },
  { csv: 'Start,End,Name\n', parser: 'time' },
  { csv: 'Start,End,Name,TagA,TagB\n1,2,Hi,va\n', parser: 'time' },
  { csv: 'Start,End,Name,TagA,TagA\n1,2,Hi,va,vb\n', parser: 'time' },
  { csv: 'Start,End\n1,2,Hi\n', parser: 'time' },
  { csv: 'Start\n1,2\n', parser: 'time' },
  { csv: 'Start,End,Name\nstart,end,name\n', parser: 'time' },
  { csv: 'start,End,Name,TagX\n1,2,Hi,v\n', parser: 'time' },
  { csv: 'Start,End,Name, TagA \n1,2,Hi,v\n', parser: 'time' },
  { csv: '1.5,2.5\n-1,-2\n', parser: 'time' },
  { csv: '00:01:02.5,00:01:03,Name\n1:2,1:3\n', parser: 'time' },
  { csv: '1:2:3:4,5,Name\n', parser: 'time' },
  { csv: '"1","2","Quoted, name"\n', parser: 'time' },
  { csv: '1,2,"Multi\nline"\n', parser: 'time' },
  { csv: 'a,b\n', parser: 'time' },
  { csv: 'a,b\n1,2\n', parser: 'time' },
  { csv: '1,,\n', parser: 'time' },
  { csv: '1\n', parser: 'time' },
  { csv: ' 1 , 2 , Name \n', parser: 'time' },
  { csv: 'Start,End,Name\n0,1,ünï\n', parser: 'time' },
  { csv: 'Start,End,Name\n0,1,"a""b"\n', parser: 'time' },
  { csv: 'Start,End,Name\n0,1,x\n0,1,x\n0,1,x\n', parser: 'time' },
  { csv: 'Start,End,Name\n0,1e3,x\n', parser: 'time' },
  { csv: 'Start,End,Name\n0,1:60,x\n', parser: 'time' },
  { csv: 'Start,End,Name\n0,100:00,x\n', parser: 'time' },
  { csv: '0,10,    \n', parser: 'time' },
  { csv: '0,10\n20,30\n40,\n,50\n', parser: 'time' },
  { csv: '100,250,25fps\n0,100\n', parser: 'frames', fps: 25 },
  { csv: 'Start,End,Name\n100,250,25fps\n0,100\n', parser: 'frames', fps: 25 },
  { csv: '100,250\n', parser: 'frames', fps: 29.97 },
  { csv: '100,250\n', parser: 'frames', fps: 30000 / 1001 },
  { csv: '100,\n,250\n', parser: 'frames', fps: 25 },
  { csv: '100,250,abc\n', parser: 'frames', fps: 25 },
  { csv: 'abc,250\n', parser: 'frames', fps: 25 },
  { csv: ' 100 , 250 \n', parser: 'frames', fps: 25 },
  { csv: '1e2,2.5\n', parser: 'frames', fps: 25 },
  { csv: '-100,250\n', parser: 'frames', fps: 25 },
  { csv: '100,250\n', parser: 'frames', fps: 0 },
  { csv: '100,250\n', parser: 'frames', fps: 1 },
  { csv: '1,2,3\n', parser: 'frames', fps: 25 },
  { csv: '100,250\n', parser: 'frames', fps: 23.976 },
  { csv: '100,250\n', parser: 'frames', fps: 59.94 },
];

const cutlistCases = [
  '[General]\nApplication=VirtualDub\n[Info]\n[Cut0]\nStart=1234.5\nDuration=10\n[Cut1]\nStart=1300\nDuration=5.5\n',
  '; comment\n[Cut0]\nStart=0.1\nDuration=0.2\n\n[Cut1]\nStart=5\nDuration=5\n',
  '[Cut0]\nStart=10\nDuration=1\n[Cut2]\nStart=20\nDuration=1\n',
  '[Cut0]\nStart=10\n',
  '[Cut0]\nStart=abc\nDuration=1\n',
  '[Cut0]\nDuration=1\n',
  '[Cut0]\nStart=1e3\nDuration=2.5e-1\n',
  '[Cut0]\nStart=1\nDuration=0.3333333333\n',
  '[Cut0]\nStart=1\nDuration=0.1\n[Cut1]\nStart=2\nDuration=1.005\n',
  '[Cut0]\nStart=-5\nDuration=10\n',
  '[Cut0]\nStart = 1 \n Duration = 2 \n',
  '[Cut0]\nStart=1\nDuration=2\n[Cut0]\nStart=3\nDuration=4\n',
  'Cut0=foo\n[Cut0]\nStart=1\nDuration=2\n',
  '[Cut0]\nStart=1\nDuration=2\nExtra=3\n',
  '[Cut1]\nStart=1\nDuration=2\n',
  '[ Cut0 ]\nStart=1\nDuration=2\n',
  '[Cut0]\nStart=1 ; Duration=2\n;Duration=3\nDuration=4\n',
  '[Cut0]\nStart=1\nDuration=2 ; trailing\n',
  '[Cut0]\nStart=1\nDuration=abc\n',
  '[Cut0]\nStart=1\nDuration=\n',
  '[Cut0]\nStart=1abc\nDuration=2\n',
  '[Cut0]\nStart=1.111111111\nDuration=2.222222222\n',
  '[Cut0]\nStart=123456789.123\nDuration=0.005\n',
  '[Cut0]\nStart=Infinity\nDuration=1\n',
  '[Cut0]\nStart=1\nDuration=Infinity\n',
  '[Cut0]\n  Start = 1  \n  Duration = 2  \n  \n[Cut1]\nStart=3\nDuration=4\n',
  '[Cut0]\nStart=1\nDuration=2\r\n[Cut1]\r\nStart=3\r\nDuration=4\r\n',
  '[Cut0]\nStart=1\nDuration=2\n\n\n[Cut1]\nStart=3\nDuration=4\n',
  '[Cut0]\nStart=1\nDuration=2\n\nCut1=5\n[Cut1]\nStart=3\nDuration=4\n',
  '[Cut0]\nStart=1\nDuration=2\n\n[Cut1]\nStart=3\nDuration=4\n',
  '[]\nStart=1\n',
  '[Cut0]\nStart=1\nDuration=2\n[Cut1]\nStart=3\nDuration=4\n[Cut3]\nStart=5\nDuration=6\n',
  '[Cut0]\nStart=1\nDuration=2\n[Cut01]\nStart=3\nDuration=4\n',
  '',
  '[Cut0]\nStart=1\nDuration=2\n[Cut0]\n',
  '[Cut0]\nStart=1\nDuration=2\n[Cut0]\nStart=3\n',
  'Start=1\nDuration=2\n',
  '[Cut0]\nStart=1\nDuration=2\n[Cut 1]\nStart=3\nDuration=4\n',
  '[Cut0]\nstart=1\nDuration=2\n',
  '[Cut0]\nStart=1\nDuration=2\n[Cut1]\nStart=3\nDuration=4\n[Cut2]\nStart=5\nDuration=6\n[Cut3]\nStart=7\nDuration=8\n[Cut4]\nStart=9\nDuration=10\n',
  '[Cut0]\nStart=1\nDuration=2\n[Cut1]\nStart=3\nDuration=4\n[Cut2]\nStart=5\nDuration=6\n[Cut3]\nStart=7\nDuration=8\n[Cut4]\nStart=9\nDuration=10\n[Cut5]\nStart=11\nDuration=12\n',
];

const mplayerCases = [
  '10 20 0\n30 40 1\n5 8 2\n50 60 3\n',
  '10 20 0\n30 40 0\n',
  '10 20 0\n25 40 0\n',
  '10 20 0\n15 18 0\n',
  '0 100 0\n',
  '10 20 0',
  '10 20 4\n30 40 0\n',
  'abc 20 0\n30 def 0\n40 50 0\n',
  '-5 10 0\n0 -5 0\n20 10 0\n10 10 0\n0 0 0\n30 40 0\n',
  '10  20   0  \n\n  30 40 1\r\n',
  '1.5 2.5 1\n',
  '10 20 0\n5 7 0\n',
  '100 200 0\n',
  '0 1 0\n2 3 0\n5 6 0\n',
  '1e2 1.5e2 0\n',
  '10 20 00\n30 40 0\n',
  '10 20 0\t\n30 40 1\n',
  '',
  '\n\n',
  '10 20 0\n30 40 0\n50 60 0\n',
  '10 20 1\n10 20 2\n10 20 3\n',
  '0 0 0\n',
  '1 2 3\n3 4 3\n',
  '1 2 0\n\n3 4 1\n\n\n5 6 2\n7 8 3\n',
  '10 20 0\n30 40 0\n45 50 0\n',
  '10 20 0\n15 40 0\n',
  '  10 20 0\n30 40 0  \n',
  '10 20 0\n30 40 1\n50 60 2\n70 80 3\n90 100 0\n',
];

const cmxText = (sep: ':' | ';' = ':') => [
  'TITLE: Example',
  'FCM: NON-DROP FRAME',
  '',
  `001  AX       V     C        00${sep}00${sep}00${sep}00 00${sep}00${sep}05${sep}00 00${sep}00${sep}00${sep}00 00${sep}00${sep}05${sep}00`,
  '* FROM CLIP NAME: clip 1',
  '* COMMENT: first',
  `002  AX       V     D        00${sep}00${sep}05${sep}00 00${sep}00${sep}10${sep}15 00${sep}00${sep}05${sep}00 00${sep}00${sep}10${sep}15`,
  '',
  '003  BL       V     C        00:00:10:15 00:00:10:00 00:00:10:15 00:00:10:00',
  '004  BL V C',
  '005  AX       A     C        00:00:01:00 00:00:02:00 00:00:01:00 00:00:02:00',
  'FINAL CUT PRO X',
].join('\n');

const cmxCases: { text: string, fps: number | undefined }[] = [
  { text: cmxText(), fps: 25 },
  { text: cmxText(), fps: 29.97 },
  { text: cmxText(), fps: 30000 / 1001 },
  { text: cmxText(), fps: 23.976 },
  { text: cmxText(), fps: 59.94 },
  { text: cmxText(), fps: 30 },
  { text: cmxText(), fps: 50 },
  { text: cmxText(), fps: 1 },
  { text: cmxText(';'), fps: 29.97 },
  { text: cmxText(';'), fps: 30000 / 1001 },
  { text: '\ufeff  TITLE: BOM  \n001 AX V C 01:02:03:04 01:02:03:05 00:00:00:00 00:00:00:01\n', fps: 25 },
  { text: 'TITLE: X\n001 AX V C 1:2:3:4 01:02:03:04 00:00:00:00 00:00:00:01\n', fps: 25 },
  { text: 'TITLE: X\n001 AX V C bad 01:02:03:04 00:00:00:00 00:00:00:01\n', fps: 25 },
  { text: 'TITLE: X\n001 AX V C 01:02:03:04 bad 00:00:00:00 00:00:00:01\n', fps: 25 },
  { text: 'TITLE: X\n001 AX V C 01:02:03:04 01:02:03:04\n002 AX V C 00:00:00:00 bad 00:00:00:00 00:00:00:01\n', fps: 25 },
  { text: 'TITLE: X', fps: 25 },
  { text: 'TITLE: X\n\n', fps: 25 },
  { text: 'TITLE: X\n001 AX V C 00:00:00:00 01:00:00:00 00:00:00:00 01:00:00:00', fps: 25 },
  { text: 'TITLE: X\n001 AX V C 00:00:00:00 00:00:00:00 00:00:00:00 00:00:00:00', fps: 25 },
  { text: 'TITLE: X\n001 AX V C 00:00:00:00 00:59:59:24 00:00:00:00 00:59:59:24', fps: 25 },
  { text: 'TITLE: X\n001 AX V C 00:00:00:00 00:00:01:00 00:00:00:00 00:00:01:00', fps: 1001 / 30000 },
  { text: 'TITLE: X\n001 AX V C 00:00:00:00 00:00:01:00 00:00:00:00 00:00:01:00', fps: 1e7 },
  { text: 'TITLE: X\n001 AX V C 00:00:00:00 00:00:01:00 00:00:00:00 00:00:01:00', fps: 0 },
  { text: 'TITLE: X\n001 AX V C 00:00:00:00 00:00:01:00 00:00:00:00 00:00:01:00', fps: 123456.789 },
  { text: 'TITLE: X\n001 AX V C 12345678901:00:00:00 12345678901:00:00:01 00:00:00:00 00:00:00:01', fps: 25 },
  { text: 'TITLE: X\n001 AX V C 99:99:99:99 99:99:99:99 00:00:00:00 00:00:00:01', fps: 25 },
  { text: 'TITLE: X\n001 AX V C 00:00:00:00 00:00:00:00 00:00:00:00 00:00:00:00\nM2   AX       V     C        00:00:10:00 00:00:12:00 00:00:10:00 00:00:12:00', fps: 25 },
  { text: 'TITLE: X\n\t001\tAX\tV\tC\t00:00:00:00\t00:00:00:01\t00:00:00:00\t00:00:00:01', fps: 25 },
  { text: 'TITLE: X\n001 AX V C 00:00:00;00 00:00:01;00 00:00:00:00 00:00:00:01', fps: 25 },
  { text: 'TITLE: X\n001 AX V C 00:00:00:0 00:00:01:00 00:00:00:00 00:00:00:01', fps: 25 },
  { text: 'TITLE: X\n001 AX V C 0:00:00:00 00:00:01:00 00:00:00:00 00:00:00:01', fps: 25 },
  { text: 'TITLE: X\n001 AX V C 00:00:00:00 00:00:01:00 00:00:00:00 00:00:00:01', fps: undefined },
  { text: 'TITLE: X\n001 AX V C 00:00:00:00 00:00:01:00 00:00:00:00 00:00:00:01\r\n002 AX V C 00:00:02:00 00:00:03:00 00:00:02:00 00:00:03:00\r\n', fps: 25 },
];
const edlCases: { text: string, fps: number }[] = [
  { text: 'TITLE: A\n001 AX V C 00:00:00:00 00:00:01:00 00:00:00:00 00:00:00:01', fps: 25 },
  { text: '10 20 0\n30 40 1\n', fps: 25 },
  { text: 'TITLE:  x\n', fps: 25 },
  { text: 'TITLE:x\n10 20 0\n', fps: 25 },
  { text: ' TITLE: x\n10 20 0\n', fps: 25 },
  { text: 'title: x\n10 20 0\n', fps: 25 },
];

const cueTexts = [
  'PERFORMER "The Performer"\nTITLE "The Album"\nFILE "album.wav" WAVE\n  TRACK 01 AUDIO\n    TITLE "Track One"\n    PERFORMER "Artist One"\n    INDEX 01 00:00:00\n  TRACK 02 AUDIO\n    TITLE "Track Two"\n    PERFORMER "Artist Two"\n    INDEX 00 02:30:00\n    INDEX 01 02:32:50\n  TRACK 03 AUDIO\n    TITLE "Track Three"\n    INDEX 01 05:00:74\n',
  'REM GENRE "Rock"\nREM DATE 2020\nREM DISCID 123456\nREM COMMENT "ExactAudioCopy v1.3"\nCATALOG 1234567890123\nPERFORMER "Artist"\nTITLE "Album"\nFILE "album.flac" WAVE\n  TRACK 01 AUDIO\n    TITLE "01 - Song"\n    PERFORMER "Artist"\n    ISRC ABCDE1234567\n    FLAGS DCP\n    INDEX 01 00:00:00\n',
  'FILE "a.wav" WAVE\n  TRACK 01 AUDIO\n    TITLE "A"\n    INDEX 01 00:00:00\nFILE "b.wav" WAVE\n  TRACK 02 AUDIO\n    TITLE "B"\n    INDEX 01 00:01:00\n',
  'FILE "a.wav" WAVE\n  TRACK 01 AUDIO\n    TITLE "Only Title"\n    INDEX 01 00:10:37\n',
  'FILE "a.wav" WAVE\n  TRACK 01 AUDIO\n    INDEX 01 00:10:37\n',
  'FILE "a.wav" WAVE\n  TRACK 01 AUDIO\n    TITLE "A"\n    INDEX 01 00:00:00\n  TRACK 02 AUDIO\n    TITLE "B"\n    INDEX 01 00:00:00\n',
  'FILE "a.wav" WAVE\n  TRACK 01 AUDIO\n    TITLE "A"\n    INDEX 01 99:59:74\n',
  'FILE "a.wav" WAVE\n  TRACK 01 AUDIO\n    TITLE "A"\n    INDEX 01 00:60:00\n',
  'FILE "a.wav" WAVE\n  TRACK 01 AUDIO\n    TITLE "A"\n    INDEX 01 00:00:75\n',
  'FILE "a.wav" WAVE\n  TRACK 01 AUDIO\n    TITLE "A"\n    INDEX 01 0:00:00\n',
  'FILE "a.wav" WAVE\n  TRACK 01 AUDIO\n    TITLE "A"\n    INDEX 02 00:00:00\n',
  'FILE "a.wav" WAVE\n  TRACK 01 AUDIO\n    TITLE "A"\n    INDEX 00 00:00:00\n    INDEX 02 00:00:10\n',
  'FILE "a.wav" WAVE\n  TRACK 01 AUDIO\n    TITLE "A"\n    INDEX 01 00:00:00\n    POSTGAP 00:02:00\n    INDEX 01 00:00:30\n',
  'FILE "a.wav" WAVE\n  INDEX 01 00:00:00\n',
  'FILE "a.wav" WAVE\n  FLAGS DCP\n',
  'FILE "a.wav" WAVE\n  POSTGAP 00:02:00\n',
  '\ufeffPERFORMER "BOM"\nFILE "a.wav" WAVE\n  TRACK 01 AUDIO\n    TITLE "A"\n    INDEX 01 00:00:00\n',
  'PERFORMER "Artist"\nFILE "a.wav" WAVE\r\n  TRACK 01 AUDIO\r\n    TITLE "A"\r\n    INDEX 01 00:00:00\r\n',
  'FILE "a.wav" WAVE\r  TRACK 01 AUDIO\r    TITLE "A"\r    INDEX 01 00:00:00\n',
  'FILE "a.wav" WAVE\n  TRACK 01 AUDIO\n    TITLE "A"\n    INDEX 01 00:00:00\n\n\n',
  'TITLE "Album"\nFILE "a.wav" WAVE\n  TRACK 01 AUDIO\n    TITLE "A"\n    INDEX 01 00:00:00\n  TRACK 01 AUDIO\n    TITLE "A2"\n    INDEX 01 00:00:10\n',
  'FILE "a.wav" WAVE\n  TRACK 01 AUDIO\n    TITLE "A"\n    PERFORMER "P"\n    SONGWRITER "SW"\n    INDEX 01 00:00:00\n',
  'FILE a.wav WAVE\n  TRACK 01 AUDIO\n    TITLE A\n    INDEX 01 00:00:00\n',
  'FILE "a.wav" WAVE\n  TRACK 01 AUDIO\n    TITLE "A"\n    INDEX 01 00:00:00\n  TRACK 02 AUDIO\n    TITLE "B"\n',
  'file "a.wav" wave\n  track 01 audio\n    index 01 00:00:00\n',
  'FILE "a.wav" WAVE\n  TRACK 1 AUDIO\n    TITLE "A"\n    INDEX 1 00:00:00\n',
  '',
  '   \n\n',
  'FILE "a.wav"\n  TRACK 01 AUDIO\n    TITLE "A"\n    INDEX 01 00:00:00\n',
  'CDTEXTFILE "album.cdtoc"\nFILE "a.wav" WAVE\n  TRACK 01 AUDIO\n    TITLE "A"\n    INDEX 01 00:00:00\n',
  'FILE "a.wav" WAVE\n  TRACK 01 AUDIO\n    TITLE "A"\n    INDEX 01 00:00:00\nGARBAGE\n',
];
const cueObjects: unknown[] = [
  { files: [{ name: 'a.wav', type: 'WAVE', tracks: [{ number: 1, type: 'AUDIO', title: 'A', performer: 'P', indexes: [{ number: 1, time: { min: 0, sec: 0, frame: 0 } }] }, { number: 2, type: 'AUDIO', title: 'B', indexes: [{ number: 0, time: { min: 1, sec: 2, frame: 3 } }, { number: 1, time: { min: 1, sec: 2, frame: 40 } }] }] }] },
  { files: [{ tracks: [{ title: null, performer: null, indexes: null }] }] },
  { files: [{ tracks: [{ title: 'NoTime', indexes: [{}] }] }, { tracks: [{ title: 'ignored', indexes: [{ time: { min: 9, sec: 9, frame: 9 } }] }] }] },
  { files: [] },
  { files: [{ tracks: [] }] },
  // A track without `indexes` at all is `undefined` in JS, which a Rust `Option` cannot tell from `null`.
  { files: [{ tracks: [{ title: 'x', indexes: [{ time: { min: 100, sec: 59, frame: 74 } }] }, { title: 'y', indexes: [{ time: { min: 100, sec: 59, frame: 74 } }] }, { title: 'z', indexes: null }] }] },
  { files: [{ tracks: [{ title: 'only performer', performer: 'pp', indexes: [{ time: { min: 0, sec: 1, frame: 37 } }] }] }] },
  { files: [{ tracks: [{ title: 'str time', indexes: [{ time: '00:00:00' }] }, { title: 'next' }] }] },
  { files: undefined },
  { files: [{ tracks: [{ title: 'A', indexes: [{ number: 0, time: { min: 0, sec: 0, frame: 0 } }, { number: 1, time: { min: 0, sec: 5, frame: 25 } }] }] }] },
];

const utf16le = (s: string) => {
  const b = Buffer.from(s, 'utf16le');
  return Array.from(b);
};
const pbfCases: { bytes: number[] }[] = [
  { bytes: [0xff, 0xfe, ...utf16le('0=12345*Bookmark 1\n1=67890*Name with spaces\n')] },
  { bytes: utf16le('0=1000*A\n1=2000*B\n2=3000*C\n') },
  { bytes: [0xff, 0xfe, ...utf16le('0=0*Zero\n1=1500*Milli\n')] },
  { bytes: utf16le('0=12345*Name*Sub*More\n') },
  { bytes: utf16le('0=12345*\n') },
  { bytes: utf16le('12345*NoKey\n') },
  { bytes: utf16le('a=12345*LetterKey\n') },
  { bytes: utf16le('0=abc*NotNumber\n1=5000*Ok\n') },
  { bytes: utf16le('0=12345*Name*Extra\n') },
  { bytes: utf16le('0=12345*Name 1\r\n1=23456*Name 2\r\n') },
  { bytes: [] },
  { bytes: [0xff, 0xfe] },
  { bytes: utf16le('') },
  { bytes: [0x30, 0x00] },
  { bytes: [0x30, 0x3d, 0x31, 0x00] },
  { bytes: utf16le('0=12345*Ünïcödé 名前\n') },
  { bytes: [0xff, 0xfe, 0x30, 0] },
  { bytes: utf16le('0=12345*Name no newline') },
  { bytes: utf16le('0=12345*Name\n\n\n1=20000*Second\n') },
  { bytes: utf16le('0=12345*A\n0=12345*B\n') },
  { bytes: utf16le('0=-12345*Negative\n') },
  { bytes: utf16le('0=1.5*Float\n') },
  { bytes: utf16le('0=99999999999999999999*Big\n') },
  { bytes: utf16le('0=12345*Name with * star\n') },
  { bytes: utf16le('00=12345*LeadingZero\n0=1*One\n') },
  { bytes: utf16le('0 =12345*Space\n') },
];

const xmemlCases = [
  `<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE xmeml SYSTEM "xmeml.dtd">
<xmeml version="5">
  <project>
    <name>Resolve Project</name>
    <children>
      <sequence id="sequence-1">
        <name>Timeline 1</name>
        <duration>3600</duration>
        <rate><timebase>25</timebase><ntsc>FALSE</ntsc></rate>
        <media>
          <video>
            <samplecharacteristics><rate><timebase>25</timebase></rate></samplecharacteristics>
            <track>
              <clipitem id="clipitem-1">
                <name>Clip A</name>
                <duration>250</duration>
                <rate><timebase>25</timebase></rate>
                <in>0</in>
                <out>100</out>
                <file id="file-1"><name>a.mp4</name></file>
                <sourcetrack><mediaType>video</mediaType></sourcetrack>
              </clipitem>
              <clipitem id="clipitem-2">
                <name>Clip B</name>
                <rate><timebase>24</timebase></rate>
                <in>24</in>
                <out>72</out>
              </clipitem>
              <transitionitem><in>999</in><out>999</out></transitionitem>
              <clipitem id="clipitem-3">
                <rate><timebase>30000</timebase><ntsc>TRUE</ntsc></rate>
                <in>3000</in><out>6000</out>
              </clipitem>
            </track>
            <track>
              <clipitem><in>500</in><out>600</out><rate><timebase>25</timebase></rate></clipitem>
            </track>
          </video>
          <audio>
            <track><clipitem><in>9999</in><out>9999</out><rate><timebase>25</timebase></rate></clipitem></track>
          </audio>
        </media>
      </sequence>
    </children>
  </project>
</xmeml>`,
  `<xmeml version="4"><sequence id="seq"><name>S</name><media><video><track><clipitem><in>12.5</in><out>100.0</out><rate><timebase>25</timebase></rate></clipitem></track></video></media></sequence></xmeml>`,
  `<xmeml><sequence><media><video><track></track></video></media></sequence></xmeml>`,
  `<xmeml><sequence><media><video><track/></video></media></sequence></xmeml>`,
  `<xmeml><sequence><media><video><track><clipitem><in>0</in><out>1</out></clipitem></track></video></media></sequence></xmeml>`,
  `<xmeml><sequence><media><video><track><clipitem><in>0</in><out>1</out><rate><timebase>0</timebase></rate></clipitem></track></video></media></sequence></xmeml>`,
  `<xmeml><sequence><media><video><track><clipitem><in>007</in><out>0x10</out><rate><timebase>1e1</timebase></rate></clipitem><clipitem><in> 1 </in><out>+9</out><rate><timebase>30000</timebase></rate></clipitem><clipitem><in>abc</in><out>1.2.3</out><rate><timebase>25.</timebase></rate></clipitem><clipitem><in>0b11</in><out>Infinity</out><rate><timebase>.5</timebase></rate></clipitem><clipitem><in>-0</in><out>1.0</out><rate><timebase>true</timebase></rate></clipitem></track></video></media></sequence></xmeml>`,
  `<xmeml><sequence><media><video><track><clipitem><in>0</in><out>1</out></clipitem></track></video></media></sequence></xmeml>`,
  `<xmeml><sequence><media><video><track><clipitem><in>0</in><out>1</out><rate></rate></clipitem></track></video></media></sequence></xmeml>`,
  `<xmeml><sequence><media><video><track><clipitem><in>0</in><out>1</out><rate>25</rate></clipitem></track></video></media></sequence></xmeml>`,
  `<xmeml><sequence><media><video><track><clipitem>text</clipitem></track></video></media></sequence></xmeml>`,
  `<xmeml><sequence><media><video><track><clipitem><in>0</in><out>1</out><rate><timebase>25</timebase></rate></clipitem><other><in>5</in></other><clipitem><in>2</in><out>3</out><rate><timebase>25</timebase></rate></clipitem></track></video></media></sequence></xmeml>`,
  `<xmeml><sequence><media><video><track>text<clipitem><in>0</in><out>1</out><rate><timebase>25</timebase></rate></clipitem></track></video></media></sequence></xmeml>`,
  `<xmeml><project><children><sequence><media><video><track><clipitem><in>1</in><out>2</out><rate><timebase>25</timebase></rate></clipitem></track></video></media></sequence></children></project><sequence><media><video><track><clipitem><in>9</in><out>10</out><rate><timebase>25</timebase></rate></clipitem></track></video></media></sequence></xmeml>`,
  `<xmeml><sequence><media><video><track><clipitem><in>0</in><out>1</out><rate><timebase>25</timebase></rate></clipitem></track></video></media></sequence></xmeml>`,
  `<xmeml><sequence><media><video></video></media></sequence></xmeml>`,
  `<xmeml><sequence></sequence></xmeml>`,
  `<xmeml></xmeml>`,
  `<xmeml>5</xmeml>`,
  `<sequence><media><video><track><clipitem><in>1</in><out>2</out><rate><timebase>25</timebase></rate></clipitem></track></video></media></sequence>`,
  `<other><xmeml><sequence><media><video><track><clipitem><in>1</in><out>2</out><rate><timebase>25</timebase></rate></clipitem></track></video></media></sequence></xmeml></other>`,
  `\ufeff<?xml version="1.0" encoding="UTF-8"?>\n<!-- comment -->\n<xmeml version="5"><sequence id="s"><!-- c --><media><video><track><clipitem id="c1"><in>10</in><out>20</out><rate><timebase>10</timebase></rate></clipitem></track></video></media></sequence></xmeml>`,
  `<xmeml><sequence><media><video><track><clipitem><in><![CDATA[30]]></in><out>40</out><rate><timebase><![CDATA[40]]></timebase></rate></clipitem></track></video></media></sequence></xmeml>`,
  `<xmeml><sequence><media><video><track><clipitem><in>1&amp;2</in><out>4</out><rate><timebase>2</timebase></rate></clipitem><clipitem><in>&#50;</in><out>4</out><rate><timebase>2</timebase></rate></clipitem></track></video></media></sequence></xmeml>`,
  `<xmeml><sequence><media><video><track><clipitem><in>1</in><out>2</out><rate><timebase>25</timebase></rate></clipitem>`,
  `hello`,
  ``,
  `random text < here`,
  `<xmeml version="5"><sequence><media><video><track><clipitem><in>1</in><out>2</out><rate><timebase>25</timebase></rate></clipitem></track></video></media></sequence></xmeml><xmeml><sequence><media><video><track><clipitem><in>7</in><out>8</out><rate><timebase>1</timebase></rate></clipitem></track></video></media></sequence></xmeml>`,
  `<xmeml><sequence><media><video><track><clipitem><in>1</in><out>2</out><rate><timebase>25</timebase></rate></clipitem></track></video></media></sequence></xmeml><!-- unclosed`,
  `<x:xmeml xmlns:x="y"><x:sequence><x:media><x:video><x:track><x:clipitem><x:in>1</x:in><x:out>2</x:out><x:rate><x:timebase>25</x:timebase></x:rate></x:clipitem></x:track></x:video></x:media></x:sequence></x:xmeml>`,
  `<xmeml><sequence><media><video><track><CLIPITEM><IN>1</IN><OUT>2</OUT><RATE><TIMEBASE>25</TIMEBASE></RATE></CLIPITEM></track></video></media></sequence></xmeml>`,
  `<xmeml><sequence><media><video><track><clipitem><in>1</in><out>2</out><rate><timebase>25</timebase></rate></clipitem></track></video></media></sequence></xmeml>`,
  `<xmeml><sequence><media><video><track><clipitem><in>1</in><out>2</out><rate><timebase>25</timebase></rate></clipitem>\n</track></video></media></sequence></xmeml>`,
  `<xmeml><sequence><media><video><track><clipitem><in>1</in><out>2</out><rate><timebase>25</timebase></rate></clipitem><clipitem><in>3</in><out>4</out><rate><timebase>25</timebase></rate></clipitem><clipitem><in>5</in><out>6</out><rate><timebase>25</timebase></rate></clipitem></track></video></media></sequence></xmeml>`,
  `<xmeml><sequence><media><video><track><clipitem><in>1</in><out>2</out><rate><timebase>25</timebase></rate></clipitem></track></video></media></sequence></xmeml>`,
];

const fcpxmlCases = [
  `<?xml version="1.11" encoding="UTF-8"?>
<!DOCTYPE fcpxml>
<fcpxml version="1.11">
  <resources>
    <format id="r1" name="FFVideoFormat1080p25" frameDuration="1/25s" width="1920" height="1080" colorSpace="1-1-1 (Rec. 709)"/>
    <asset id="r2" uid="..." start="0s" duration="10s" hasVideo="1" format="r1" videoSources="1" audioSources="0" audioChannels="0" audioRate="0"/>
  </resources>
  <library location="file:///Users/x/Library.fcpbundle/">
    <event name="Kamera-Archiv 03-10-2024" uid="E1">
      <project name="Sticks 03.10.2024" uid="P1" modDate="2024-10-03 18:00:00 +0000" startTime="2024-10-03T16:00:00+00:00">
        <sequence format="r1" duration="2073/60s" tcStart="0s" tcFormat="DF" audioLayout="stereo" audioRate="48k">
          <spine>
            <asset-clip name="Sticks 03.10.2024 1" start="3600/60s" duration="2073/60s" format="r2" ref="r4" audioRole="dialogue" modDate="2024-10-03 16:54:35 +0000" tcFormat="DF"/>
            <asset-clip name="Second" start="10.5s" duration="5s" format="r2" ref="r4"/>
            <gap name="Gap" offset="0/60s" duration="5s" start="0s" format="r2"/>
            <title ref="r5" offset="10s" duration="4s" start="0s">
              <text>Title</text>
              <text-style ref="ts1"/>
            </title>
            <asset-clip name="Third" start="1001/30000s" duration="2002/30000s" format="r2" ref="r4"/>
          </spine>
        </sequence>
      </project>
    </event>
  </library>
</fcpxml>`,
  `<?xml version="1.11" encoding="UTF-8"?><fcpxml version="1.11"><library><event><project><sequence><spine><asset-clip start="1s" duration="2s"/></spine></sequence></project></event></library></fcpxml>`,
  `<?xml version="1.11" encoding="UTF-8"?><fcpxml version="1.11"><library><event><project><sequence><spine><asset-clip start="1s" duration="2s"><asset-clip start="100s" duration="200s"/></asset-clip><asset-clip start="3s" duration="4s"/></spine></sequence></project></event></library></fcpxml>`,
  `<?xml version="1.11" encoding="UTF-8"?><fcpxml version="1.11"><library><event><project><sequence><spine><asset-clip start="3600/60s" duration="2073/60s"/></spine></sequence></project></event></library></fcpxml>`,
  `<?xml version="1.11" encoding="UTF-8"?><fcpxml version="1.11"><library><event><project><sequence><spine><asset-clip duration="2s"/></spine></sequence></project></event></library></fcpxml>`,
  `<?xml version="1.11" encoding="UTF-8"?><fcpxml version="1.11"><library><event><project><sequence><spine><asset-clip start="bad" duration="2s"/></spine></sequence></project></event></library></fcpxml>`,
  `<?xml version="1.11" encoding="UTF-8"?><fcpxml version="1.11"><library><event><project><sequence><spine><asset-clip start="1s"/></spine></sequence></project></event></library></fcpxml>`,
  `<?xml version="1.11" encoding="UTF-8"?><fcpxml version="1.11"><library><event><project><sequence><spine><asset-clip start="1s" duration="10.5s"/><asset-clip start="2s" duration="1e3s"/><asset-clip start="3s" duration="5.0s"/><asset-clip start="4s" duration="1001/30000s"/><asset-clip start="5s" duration="007/025s"/><asset-clip start="6s" duration="2.s"/><asset-clip start="7s" duration=".5s"/><asset-clip start="8s" duration="5S"/><asset-clip start="9s" duration="+5s"/><asset-clip start="10s" duration=""/></spine></sequence></project></event></library></fcpxml>`,
  `<?xml version="1.11" encoding="UTF-8"?><fcpxml version="1.11"><library><event><project><sequence><spine><asset-clip start="1.5" duration="2.5"/></spine></sequence></project></event></library></fcpxml>`,
  `<?xml version="1.11" encoding="UTF-8"?><fcpxml version="1.11"><library><event><project><sequence><spine><asset-clip start="1/0s" duration="2s"/><asset-clip start="0/0s" duration="2s"/></spine></sequence></project></event></library></fcpxml>`,
  `<?xml version="1.11" encoding="UTF-8"?><fcpxml version="1.11"><library><event><project><sequence><spine><asset-clip start="1s" duration="2s">text</asset-clip><asset-clip start="3s" duration="4s"><child/></asset-clip></spine></sequence></project></event></library></fcpxml>`,
  `<?xml version="1.11" encoding="UTF-8"?><fcpxml version="1.11"><library><event><project><sequence><spine><asset-clip/></spine></sequence></project></event></library></fcpxml>`,
  `<?xml version="1.11" encoding="UTF-8"?><fcpxml version="1.11"><library><event><project><sequence><spine></spine></sequence></project></event></library></fcpxml>`,
  `<?xml version="1.11" encoding="UTF-8"?><fcpxml version="1.11"><library><event><project><sequence><spine><gap start="1s" duration="2s"/></spine></sequence></project></event></library></fcpxml>`,
  `<?xml version="1.11" encoding="UTF-8"?><fcpxml version="1.11"><library><event><project><sequence/></project></event></library></fcpxml>`,
  `<?xml version="1.11" encoding="UTF-8"?><fcpxml version="1.11"><library><event><project><sequence><spine><asset-clip name="A &amp; B &#65; &lt;" x&quot;>" start="1s" duration="2s"/></spine></sequence></project></event></library></fcpxml>`,
  `<?xml version="1.11" encoding="UTF-8"?><fcpxml version="1.11"><library location="x"><event name="e"><project name="p"><sequence format="r1"><spine><asset-clip start="1s" duration="2s"/></spine></sequence></project></event></library></fcpxml>`,
  `<?xml version="1.11" encoding="UTF-8"?><fcpxml version="1.11"><library><event><project><sequence><spine><asset-clip start="1s" duration="2s"/></spine></sequence></project></event></library></fcpxml>`,
  `\ufeff<?xml version="1.11" encoding="UTF-8"?>\r\n<fcpxml version="1.11">\r\n  <library>\r\n    <event>\r\n      <project>\r\n        <sequence>\r\n          <spine>\r\n            <asset-clip start="1s" duration="2s"/>\r\n          </spine>\r\n        </sequence>\r\n      </project>\r\n    </event>\r\n  </library>\r\n</fcpxml>`,
  `<?xml version="1.11" encoding="UTF-8"?><fcpxml version="1.11"><library><event><project><sequence><spine><!-- c --><asset-clip start="1s" duration="2s"/></spine></sequence></project></event></library></fcpxml>`,
  `<fcpxml><library><event><project><sequence><spine><asset-clip start="1s" duration="2s"/></spine></sequence></project></event></library></fcpxml>`,
  `<fcpxml><asset-clip start="1s" duration="2s"/></fcpxml>`,
  `<fcpxml>text</fcpxml>`,
  `<fcpxml/>`,
  `<fcpxml></fcpxml>`,
  `<other><fcpxml><library><event><project><sequence><spine><asset-clip start="1s" duration="2s"/></spine></sequence></project></event></library></fcpxml></other>`,
  `<library><event><project><sequence><spine><asset-clip start="1s" duration="2s"/></spine></sequence></project></event></library>`,
  ``,
  `hello`,
  `random text < here`,
  `<fcpxml><library><event><project><sequence><spine><asset-clip start="1s" duration="2s"/></spine></sequence></project></event></library></fcpxml> <!-- unclosed`,
  `<fcpxml><library><event><project><sequence><spine><asset-clip start="1s" duration="2s"></spine></sequence></project></event></library></fcpxml>`,
  `<fcpxml><library><event><project><sequence><spine><asset-clip start="1s" duration="2s"`,
  `<fcpxml><library><event><project><sequence><spine><asset-clip start="1s" duration="2s"/></spine></sequence></project></event></library></fcpxml><?pi x?>`,
  `<fcpxml><library><event><project><sequence><spine><asset-clip start="1s" duration="2s"/><asset-clip start="3s" duration="4s"/><asset-clip start="5s" duration="6s"/><asset-clip start="7s" duration="8s"/></spine></sequence></project></event></library></fcpxml>`,
  `<fcpxml><library><event><project><sequence><spine><asset-clip start="1s" duration="2s"/><asset-clip start="3s" duration="4s"/><asset-clip start="5s" duration="6s"/><asset-clip start="7s" duration="8s"/></spine></sequence></project></event></library></fcpxml>`,
];

const youtubeCases = [
  '00:00 Intro\n00:01 Chapter 2\n00:00:02.123 Chapter 3\n',
  '00:03 Third\n00:01 First\n00:02 Second\n00:01.5 Between\n',
  '00:00 Same\n00:00 Same again\n00:01 Next\n',
  '12 Twelve\n1:2 One two\n01:02:03.5 Long\n',
  '00:00 - Dash\n00:01 -- Double dash\n00:02 - - Dash dash\n',
  '-5 Negative\n',
  '00:00\n00:01 Has name\n',
  '00:00 \n00:01 Has name\n',
  '00:00,5 Comma\n00:00.5 Dot\n',
  'Intro 00:00\nx00:00 Prefix\nabc 1:2 X\n',
  '00:00 Name\r\n00:01 Other\r\n',
  '00:00 A\r00:01 B\n',
  '',
  '\n\n',
  '00:00\tTab\n00:01\t\tTwo tabs\n',
  '00:00:00:00 Four\n00:00:00.999 Nine\n',
  '99:99:99.999 Big\n',
  '00:00 Ünïcödé 名前 — em\n',
  '00:00 Name with  double spaces\n00:01 Trailing space \n',
  '00:00 A\n\n00:01 B\n',
  '00:00\n',
  '   \n',
  'no time here\n',
  '0:00 Zero\n00:00 Also zero\n',
  '1:60 Sixty\n',
  '99999999999999999999:00:00 Big\n',
  '00:00 Dash-name\n00:00 -Dash-name\n',
  '00:00 Multi\n00:00:00 Multi2\n00:00:00.000 Multi3\n00:01 End\n',
];

const srtCases = [
  '1\n00:00:01,000 --> 00:00:02,000\nHello\n\n2\n00:00:02,500 --> 00:00:03,000\nWorld\nagain\n',
  '\ufeff1\r\n00:00:01,000 --> 00:00:02,000\r\nHello\r\n\r\n2\r\n00:00:02,500 --> 00:00:03,000\r\nWorld\r\n',
  '1\n00:00:01.000 --> 00:00:02.000\nDot fraction\n',
  '1\n00:00:01,000 -->00:00:02,000\nNo space after\n\n2\n00:00:03,000  -->  00:00:04,000\nSpaces\n',
  '00:00:01,000 --> 00:00:02,000\nNo index\n',
  '1\n00:00:01,000 --> 00:00:02,000\n',
  '1\n00:00:01,000 --> 00:00:02,000\nLine\n2\n00:00:03,000 --> 00:00:04,000\nLine2\nExtra text without timing\n',
  '0\n00:00:01,000 --> 00:00:02,000\nZero index\n\nabc\n00:00:03,000 --> 00:00:04,000\nBad index\n',
  '1\n00:00:61,000 --> 00:00:02,000\nSixty seconds\n',
  '1\n00:00:01,000 --> 00:00:00,000\nReversed\n',
  '1\n00:00:01,000 --> 00:00:02,000\n<i>HTML</i> & entities\n\n2\n00:00:02,000 --> 00:00:03,000\nMulti\n\nline\n',
  '1\n00:00:01,000 --> 00:00:02,000\nA\n2\n00:00:02,000 --> 00:00:03,000\nB\n3\n00:00:03,000 --> 00:00:04,000\nC\n',
  '1\n00:00:01,000 --> 00:00:02,000\nA\n00:00:05,000 --> 00:00:06,000\nRetimed\n',
  '1\n00:00:01,000 --> 00:00:02,000\nA\n\n\n\n\n2\n00:00:03,000 --> 00:00:04,000\nB\n',
  '',
  '\n\n  \n',
  '1\n',
  '1\n00:00:01,000 --> 00:00:02,000\n  Indented  \n\tTabbed\t\n',
  '2\n00:00:02,000 --> 00:00:03,000\nÜnïcödé 名前\n',
  '1\n00:00:01,000 --> 00:00:02,000\nA\nB\nC\n\n2\n00:00:02,000 --> 00:00:03,000\nD\n',
  '1\n00:00:01,000 --> 00:00:02,000\nA\n00:00:01,000 --> 00:00:02,000\nB\n',
  '1\n00:00:01,000 --> 00:00:02,000 --> 00:00:03,000\nWeird\n',
  '1\n00:00:01,000 --> 00:00:02,000\n00:00:99,000 --> 00:00:00,000\nLooks like timing\n',
  '1\n00:00:01,000 --> 00:00:02,000\nA\n\nx\n00:00:03,000 --> 00:00:04,000\nDropped\n\n3\n00:00:05,000 --> 00:00:06,000\nE\n',
  '1\n00:00:01,000 --> 00:00:02,000\nA\n\n2\n00:00:03,000 --> 00:00:04,000\nB\n\n3\n00:00:05,000 --> 00:00:06,000\nC\n',
  '1\n00:00:01,000 --> 00:00:02,000\nA\n\n2\n\nB\n\n3\n00:00:05,000 --> 00:00:06,000\nC\n',
  '10\n00:00:01,000 --> 00:00:02,000\nA\n\n11\n00:00:02,000 --> 00:00:03,000\nB\n',
  '99999999999999999999\n00:00:01,000 --> 00:00:02,000\nBig\n',
  '1\n00:00:01,000 --> 00:00:02,000\nA\n\n1\n00:00:03,000 --> 00:00:04,000\nB\n',
  '-1\n00:00:01,000 --> 00:00:02,000\nNegative\n',
  '01\n00:00:01,000 --> 00:00:02,000\nLeading zero\n',
  '1\n00:00:01,000 --> 00:00:02,000\nA\n  \n2\n00:00:03,000 --> 00:00:04,000\nB\n',
];

const dvCases = [
  'DV Analyzer Summary\n\nAbsolute time  DV timecode range  Recorded date/time range  Frame range\n00:00:00.000 12:34:56.789 - 12:34:57.789 2023-01-01 12:00:00 - 2023-01-01 12:00:01 0 - 25\n00:00:01.000 12:34:57.789 - 12:34:58.789 2023-01-01 12:00:01 - 2023-01-01 12:00:02 25 - 50\n00:00:02.500 12:34:58.789 - 12:34:59.789 2023-01-01 12:00:02 - 2023-01-01 12:00:03 50 - 112\n',
  'Absolute time\tDV timecode range\tRecorded date/time range\tFrame range\n00:00:10.500 x - y a b - c d e\n00:00:20.000 x - y a b - c d e\n\n00:00:30.000 x - y a b - c d e\n',
  'Absolute time DV timecode range Recorded date/time range Frame range\n00:00:00.000 x - y a b - c d e\n',
  'Absolute time DV timecode range Recorded date/time range Frame range\n',
  'Absolute time DV timecode range Recorded date/time range Frame range \n00:00:00.000 x - y a b - c d e\n',
  'Absolute time  DV timecode range  Recorded date/time range  Frame range  \n00:00:00.000 x - y a b - c d e\n',
  'Absolute time DV timecode range Recorded date/time range Frame range\nnot a row\n00:00:00.000 x - y a b - c d e\n',
  'Absolute time DV timecode range Recorded date/time range Frame range\n00:00:00.000 x - y a b - c d e\nbad\n00:00:01.000 x - y a b - c d e\n',
  '00:00:00.000 x - y a b - c d e\n',
  '',
  'Absolute time DV timecode range Recorded date/time range Frame range\n00:00:00.000 x - y a b - c d e\n00:00:00.000 x - y a b - c d e\n',
  'Absolute time DV timecode range Recorded date/time range Frame range\n23:59:59.999 12:34:56.789 - 12:34:57.789 2023-12-31 23:59:59 - 2024-01-01 00:00:00 0 - 25\n',
  'Absolute time DV timecode range Recorded date/time range Frame range\n00:60:00.000 x - y a b - c d e\n',
  'Absolute time DV timecode range Recorded date/time range Frame range\n99:99:99.999 x - y a b - c d e\n',
  '\ufeffAbsolute time DV timecode range Recorded date/time range Frame range\n00:00:00.000 x - y a b - c d e\n',
  'Absolute time DV timecode range Recorded date/time range Frame range\r\n00:00:00.000 x - y a b - c d e\r\n00:00:01.000 x - y a b - c d e\r\n',
  'Absolute time DV timecode range Recorded date/time range Frame range\n00:00:00.000  x  -  y  a  b  -  c  d  e  \n',
  'Absolute time DV timecode range Recorded date/time range Frame range\n00:00:00.000 x-y a b - c d e\n',
  'Absolute time DV timecode range Recorded date/time range Frame range\n00:00:00,000 x - y a b - c d e\n',
  'Absolute time DV timecode range Recorded date/time range Frame range\n0:00:00.000 x - y a b - c d e\n',
  'Absolute time DV timecode range Recorded date/time range Frame range\n00:00:00.0000 x - y a b - c d e\n',
  'Absolute time DV timecode range Recorded date/time range Frame range\n00:00:00.000 x - y a b - c d\n00:00:01.000 x - y a b - c d e\n',
  'Absolute time DV timecode range Recorded date/time range Frame range\n  00:00:00.000 x - y a b - c d e\n',
  'junk Absolute time DV timecode range Recorded date/time range Frame range junk\n00:00:00.000 x - y a b - c d e\n',
];

const otioClip = (name: string, start: [number, number], dur: [number, number], schema = 'Clip.1') => ({ OTIO_SCHEMA: schema, name, source_range: { start_time: { value: start[0], rate: start[1] }, duration: { value: dur[0], rate: dur[1] } } });
const otioGood = {
  OTIO_SCHEMA: 'Timeline.1', name: 'Timeline 1',
  tracks: { OTIO_SCHEMA: 'Stack.1', children: [
    { OTIO_SCHEMA: 'Track.1', name: 'V1', children: [otioClip('Clip A', [0, 25], [100, 25]), otioClip('Clip B', [120, 250], [1000, 250])] },
    { OTIO_SCHEMA: 'Track.2', name: 'V2', children: [otioClip('Clip C', [3000, 30000], [6000, 30000]), otioClip('Clip D', [10, 1], [5, 1], 'Clip.2')] },
  ] },
};
const otioCases: unknown[] = [
  otioGood,
  { ...otioGood, extra: 'ignored', tracks: { ...otioGood.tracks, extra: 1, children: [{ ...otioGood.tracks.children[0], extra: true, children: [{ ...otioClip('X', [0, 1], [1, 1]), extra: 'ignored' }] }] } },
  { ...otioGood, name: '' },
  { ...otioGood, tracks: { ...otioGood.tracks, children: [] } },
  { ...otioGood, tracks: { ...otioGood.tracks, children: [{ OTIO_SCHEMA: 'Track.1', name: 'V1', children: [] }] } },
  { ...otioGood, tracks: { ...otioGood.tracks, children: [{ OTIO_SCHEMA: 'Track.1', name: 'V1', children: [otioClip('ZeroRate', [1, 0], [1, 1])] }] } },
  { ...otioGood, tracks: { ...otioGood.tracks, children: [{ OTIO_SCHEMA: 'Track.1', name: 'V1', children: [otioClip('Neg', [-5, 2], [-10, 4]), otioClip('Float', [1.5, 1], [0.1, 3])] }] } },
  { ...otioGood, tracks: { ...otioGood.tracks, children: [{ OTIO_SCHEMA: 'Track.x.y', name: 'V1', children: [otioClip('C', [0, 1], [1, 1], 'Clip.Custom.name')] }] } },
  { OTIO_SCHEMA: 'Timeline.x', name: 'x', tracks: { OTIO_SCHEMA: 'Stack.2', children: [{ OTIO_SCHEMA: 'Track.3', name: 't', children: [] }] } },
  { OTIO_SCHEMA: 'Other.1', name: 'x', tracks: { OTIO_SCHEMA: 'Stack.1', children: [] } },
  { OTIO_SCHEMA: 'Timeline.1', tracks: { OTIO_SCHEMA: 'Stack.1', children: [] } },
  { OTIO_SCHEMA: 'Timeline.1', name: 5, tracks: { OTIO_SCHEMA: 'Stack.1', children: [] } },
  { OTIO_SCHEMA: 'Timeline.1', name: 'x' },
  { OTIO_SCHEMA: 'Timeline.1', name: 'x', tracks: { OTIO_SCHEMA: 'Stack.1' } },
  { OTIO_SCHEMA: 'Timeline.1', name: 'x', tracks: { OTIO_SCHEMA: 'Stack.1', children: {} } },
  { OTIO_SCHEMA: 'Timeline.1', name: 'x', tracks: { OTIO_SCHEMA: 'Stack.1', children: [{ OTIO_SCHEMA: 'Stack.1', name: 't', children: [] }] } },
  { OTIO_SCHEMA: 'Timeline.1', name: 'x', tracks: { OTIO_SCHEMA: 'Stack.1', children: [{ OTIO_SCHEMA: 'Track.1', name: 't', children: [{ OTIO_SCHEMA: 'Track.1', name: 'c' }] }] } },
  { OTIO_SCHEMA: 'Timeline.1', name: 'x', tracks: { OTIO_SCHEMA: 'Stack.1', children: [{ OTIO_SCHEMA: 'Track.1', name: 't', children: [{ OTIO_SCHEMA: 'Clip.1', name: 'c', source_range: { start_time: { value: 0, rate: 1 }, duration: { value: 1, rate: 1 } } }] }] } },
  { OTIO_SCHEMA: 'Timeline.1', name: 'x', tracks: { OTIO_SCHEMA: 'Stack.1', children: [{ OTIO_SCHEMA: 'Track.1', name: 't', children: [{ OTIO_SCHEMA: 'Clip.1', name: 'c', source_range: { start_time: { value: '0', rate: 1 }, duration: { value: 1, rate: 1 } } }] }] } },
  { OTIO_SCHEMA: 'Timeline.1', name: 'x', tracks: { OTIO_SCHEMA: 'Stack.1', children: [{ OTIO_SCHEMA: 'Track.1', name: 't', children: [{ OTIO_SCHEMA: 'Clip.1', name: 'c', source_range: { start_time: { value: 0, rate: 1 }, duration: { value: 1, rate: 'x' } } }] }] } },
  { OTIO_SCHEMA: 'Timeline.1', name: 'x', tracks: { OTIO_SCHEMA: 'Stack.1', children: [{ OTIO_SCHEMA: 'Track.1', name: 't', children: [{ OTIO_SCHEMA: 'Clip.1', name: 'c', source_range: { start_time: { value: 0, rate: 1 } } }] }] } },
  { OTIO_SCHEMA: 'Timeline.1', name: 'x', tracks: { OTIO_SCHEMA: 'Stack.1', children: [{ OTIO_SCHEMA: 'Track.1', name: 't', children: [{ OTIO_SCHEMA: 'Clip.1', name: 'c', source_range: { start_time: { value: null, rate: 1 }, duration: { value: 1, rate: 1 } } }] }] } },
  { OTIO_SCHEMA: 'Timeline.1', name: 'x', tracks: { OTIO_SCHEMA: 'Stack.1', children: [{ OTIO_SCHEMA: 'Track.1', name: 't', children: [{ OTIO_SCHEMA: 'Clip.1', name: 'c', source_range: { start_time: { value: 0, rate: 1 }, duration: { value: 1, rate: 1 } } }, { OTIO_SCHEMA: 'Gap.1', name: 'g', source_range: {} }, 5, null] }] } },
  { OTIO_SCHEMA: 'Timeline.1', name: 'x', tracks: { OTIO_SCHEMA: 'Stack.1', children: [{ OTIO_SCHEMA: 'Track.1', name: 't', children: [{ OTIO_SCHEMA: 'Clip.1', name: 'c', source_range: { start_time: { value: 0, rate: 1 }, duration: { value: 1, rate: 1 } } }] }, { OTIO_SCHEMA: 'Bad.1', name: 't2', children: [{ OTIO_SCHEMA: 'Clip.1', name: 'c2', source_range: { start_time: { value: 0, rate: 1 }, duration: { value: 1, rate: 1 } } }] }] } },
  { OTIO_SCHEMA: 'Timeline.', name: 'x', tracks: { OTIO_SCHEMA: 'Stack.', children: [{ OTIO_SCHEMA: 'Track.', name: 't', children: [{ OTIO_SCHEMA: 'Clip.', name: 'c', source_range: { start_time: { value: 0, rate: 1 }, duration: { value: 1, rate: 1 } } }] }] } },
  { OTIO_SCHEMA: 'timeline.1', name: 'x', tracks: { OTIO_SCHEMA: 'Stack.1', children: [] } },
  { OTIO_SCHEMA: 'Timeline.1', name: 'x', tracks: { OTIO_SCHEMA: 'Stack.1', children: [{ OTIO_SCHEMA: 'Track.1', name: 't', children: [{ OTIO_SCHEMA: 'Clip.1', name: 'c', source_range: { start_time: { value: NaN, rate: 1 }, duration: { value: 1, rate: 1 } } }] }] } },
  'string', 5, null, [], true, {},
];

const dji1Cases = [
  ['F/2.8, SS 776.89, ISO 100, EV -1.0, GPS (15.0732, 67.9771, 19), D 67.78m, H 20.30m, H.S 1.03m/s, V.S 0.00m/s'],
  ['F/2.8, SS 678.52, ISO 100, EV 0, DZOOM 1.000, GPS (-3.9130, 56.5019, 26), D 0.57m, H 102.40m, H.S 0.00m/s, V.S -0.00m/s'],
  ['F/1.7, SS 60x, ISO 3200, EV -0.3, GPS (11.1, 22.2, 33.3), D 1.5m, H 2.5m, H.S 3.5m/s, V.S -0.5m/s'],
  ['F/2.8, SS 8.333x, ISO 100, EV +0.0, GPS (abc, def, 0), D 1m, H 2m, H.S 3m/s, V.S 4m/s'],
  ['  F/4.5  ,  SS 1x , ISO  abc , EV 1x  , GPS (1, 2, 3), D 4m, H 5m, H.S 6m/s, V.S 7m/s  '],
  ['FPS: 29.97, Size: 1920x1080'],
  ['F/2.8, SS 8.333x, ISO 100, EV +0.0, GPS (1, 2, 3), D 4m, H 5m, H.S 6m/s, V.S 7m/'],
  [],
  ['', 'F/2.8, SS 8.333x, ISO 100, EV +0.0, GPS (1, 2, 3), D 4m, H 5m, H.S 6m/s, V.S 7m/s'],
  ['F/2.8, SS 8.333x, ISO 100, EV +0.0, GPS (1, 2, 3), D 4.5km, H 5m, H.S 6m/s, V.S 7m/s'],
  ['F/2.8, SS 8.333x, ISO 100, EV +0.0, DZOOM 2.0x, GPS (1, 2, 3), D 4m, H 5m, H.S 6m/s, V.S 7m/s, extra'],
  ['F/2.8,SS 8.333x,ISO 100,EV 0,GPS (1,2,3),D 4m,H 5m,H.S 6m/s,V.S 7m/s'],
  ['F/2.8, SS 8.333x, ISO 100, EV +0.0, DZOOM abc, GPS (1, 2, 3), D 4m, H 5m, H.S 6m/s, V.S 7m/s'],
  ['F/2.8, SS 8.333x, ISO 100, EV +0.0, GPS (1, 2, 3)m, D 4m, H 5m, H.S 6m/s, V.S 7m/s'],
  ['F/2.8, SS 8.333x, ISO 100, EV +0.0, GPS (-3.9130, 56.5019, 26), D 0.57m, H 102.40m, H.S 0.00m/s, V.S -0.00m/s\nsecond line ignored'],
];
const dji2Cases = [
  ['<font size="28">FrameCnt: 446, DiffTime: 34ms', '2025-09-15 14:35:09.229', '[iso: 120] [shutter: 1/3388.79] [fnum: 1.7] [ev: 0] [color_md : default] [focal_len: 24.00] [latitude: 62.229033] [longitude: 6.552877] [rel_alt: 3.700 abs_alt: 1245.046] [ct: 5341] </font>'],
  ['<HTML><BODY><font size="2">FPS: 29.97', 'Size: 1920x1080', '[latitude: 35.6789] [longitude: 139.7123] [abs_alt: 50.5] [rel_alt: 1.0]</font></BODY></HTML>'],
  ['<font>FPS: 29.97', 'Size: 1920x1080', '[latitude: 35.6789] [longitude: 139.7123] [abs_alt: 50.5]</font>'],
  ['<font>a', 'b', '[latitude:35.6789] [longitude:139.7123] [abs_alt:abc]</font>'],
  ['<font>a', 'b', '[latitude: 35.6789] [longitude: 139.7123] [abs_alt: 50.5] [x] [foo:bar:baz]</font>'],
  ['<font>a', 'b', '[latitude: abc] [longitude: 139.7123]</font>'],
  ['<font>a', 'b', '[latitude: 35.6789]</font>'],
  ['<font>a', 'b', '</font>'],
  ['<font>a', 'b</font>'],
  ['<font>a</font>'],
  ['<font></font>'],
  ['<font>25</font>'],
  ['<font>5 6 7', '8 9', '10</font>'],
  ['hello'],
  [''],
  ['<font>a', 'b', '[ latitude : 35.6789 ] [ longitude : 139.7123 ] [ abs_alt : 1 ]</font>'],
  ['<font>a', 'b', '[latitude: 35.6789] [longitude: 139.7123] [abs_alt: 50.5] [abs_alt: 60.5]</font>'],
  ['<font>a', 'b', 'latitude: 35.6789 longitude: 139.7123 abs_alt: 50.5</font>'],
  ['<font>a', 'b', '[latitude:35.6789,] [longitude:139.7123,] [abs_alt:50.5,]</font>'],
  ['<font>a', 'b', '[latitude: 35.6789 ] [longitude: 139.7123 ]</font>'],
  ['<font>a', 'b', '[latitude: -35.6789] [longitude: +139.7123] [abs_alt: 1e2]</font>'],
  ['<font>a', 'b', '[latitude:0x10] [longitude:1e3]</font>'],
  ['<font>a', 'b', '[lat:1] [lon:2]</font>'],
  ['<font size="2">a', 'b', '[latitude: 1] [longitude: 2]</font>'],
  ['<HTML><BODY><font>a', 'b', '[latitude: 1] [longitude: 2]</font></BODY></HTML>'],
  ['<font>a', 'b', '[latitude: 1] [longitude: 2]</font><font>c</font>'],
  ['<font>a\r', 'b\r', '[latitude: 1] [longitude: 2]</font>'],
  ['<font>a', 'b', '[latitude: 1] [longitude: 2]', '[latitude: 3] [longitude: 4]</font>'],
  ['<font>a', 'b', '[latitude: 1] [longitude: 2]&amp;[abs_alt: 5]</font>'],
  ['<font>a', 'b c', '[latitude: 1]</font>'],
  ['<font>a', ' b ', '[latitude: 1]</font>'],
  ['<font>a', '', '[latitude: 1]</font>'],
  ['<font size="28">FrameCnt: 446, DiffTime: 34ms', '2025-09-15 14:35:09.229', '[latitude: 62.229033] [longitude: 6.552877] [rel_alt: 3.700 abs_alt: 1245.046] [ct: 5341] </font>'],
];

const exportSegments: Seg[][] = [
  [{ start: 0, end: 10, name: 'Intro' }, { start: 20, end: 30, name: 'Part 2' }],
  [{ start: 1.5, end: 2.25, name: 'Has, comma' }, { start: 3, name: 'Marker' }, { start: 1000.123, end: 3600.5, name: 'Quo"te' }],
  [],
  [{ start: 0, end: 0, name: '' }],
  [{ start: 65.5, end: 3723.456, name: 'Long' }, { start: 1e-7, end: 1e21, name: 'Extreme' }],
  [{ start: 5, end: 7, name: 'Tags', tags: { b: '2', a: '1', 'tag,with":comma': 'v"q' } }, { start: 8, end: 9, name: 'Other', tags: { c: '3', a: '10' } }, { start: 10, end: 11, name: 'None' }],
  [{ start: 5, end: 7, name: 'Line\nbreak' }, { start: 8, end: 9, name: 'Carriage\rreturn' }, { start: 10, end: 11, name: 'CRLF\r\nboth' }],
  [{ start: 5, end: 7, name: 'Ünïcödé 名前' }],
  [{ start: -5, end: -2.5, name: 'Negative' }, { start: 1, end: 1.5, name: 'Half' }],
  [{ start: 59.999, end: 60, name: 'Minute' }, { start: 3599.999, end: 3600, name: 'Hour' }, { start: 3661.25, name: 'Marker2' }],
  [{ start: 0.0005, end: 0.0015, name: 'Rounding' }, { start: 1, end: 2.5, name: 'Half2' }],
  [{ start: 0, end: 100, name: 'Tabs\there', tags: { 'tab\there': 'va\tlue' } }],
  [{ start: 0, end: 1, name: 'Dashes -- and -dash' }],
  [{ start: 0, end: 1, name: 'x' }],
  [{ start: 0, end: 1, name: 'Lead dash', tags: { 'a b': 'c d', "'q": '"q' } }],
  [{ start: 0, end: 1, name: 'Léad', tags: { é: '1', z: '2', '10': '3', '9': '4', '2': '5', '1': '6' } }],
];
const exportFps: (number | undefined)[] = [25, 29.97, undefined];

const llcSchemaCases: unknown[] = [
  { version: 2, cutSegments: [] },
  { version: 2, mediaFileName: 'a.mp4', cutSegments: [{ start: 1, end: 2, name: 'x', tags: { b: '2', a: '1' }, selected: false }, { start: 0, name: '' }, { start: 0, end: 1, name: 'm', tags: {} }], extra: 1 },
  { version: 1, cutSegments: [] },
  { version: '2', cutSegments: [] },
  { version: 2 },
  { version: 2, cutSegments: [{ start: NaN, name: 'x' }] },
  { version: 2, cutSegments: [{ start: Infinity, end: -Infinity, name: 'x' }] },
  { version: 2, cutSegments: [{ start: 0, name: 'x', tags: { a: 1 } }] },
  { version: 2, cutSegments: [{ start: 0, name: 'x', tags: [] }] },
  { version: 2, cutSegments: [{ start: 0, name: 'x', tags: null }] },
  { version: 2, cutSegments: [{ start: 0, name: 'x', tags: 'str' }] },
  { version: 2, cutSegments: [{ start: 0, name: 'x', tags: { a: null, b: 2 } }] },
  { version: 2, cutSegments: [{ start: 0, name: 'x', selected: 'yes' }] },
  { version: 2, cutSegments: [{ start: 0, name: 'x', selected: null }] },
  { version: 2, cutSegments: [{ start: 0 }] },
  { version: 2, cutSegments: [{ start: '0', name: 'x' }] },
  { version: 2, cutSegments: [{ start: null, name: 'x' }] },
  { version: 2, cutSegments: [{ start: 0, end: '1', name: 'x' }] },
  { version: 2, cutSegments: [{ start: 0, end: null, name: 'x' }] },
  { version: 2, mediaFileName: null, cutSegments: [] },
  { version: 2, mediaFileName: 3, cutSegments: [] },
  { version: 2, mediaFileName: '', cutSegments: [] },
  { version: 2, cutSegments: {} },
  { version: 2, cutSegments: null },
  { version: 2, cutSegments: 'arr' },
  { version: 2, cutSegments: [5] },
  { version: 2, cutSegments: [null] },
  { version: 2, cutSegments: [[]] },
  { version: 2, cutSegments: ['str'] },
  { version: 2, cutSegments: [true] },
  { version: 'x', mediaFileName: 3, cutSegments: [{ start: '0', end: true, name: 5, tags: 'x', selected: 1 }, { name: 'ok' }, 3, { start: 1, end: 2, name: 'ok2' }] },
  'str', 5, null, [], true, undefined,
  { version: 1, cutSegments: [{ name: 'a' }, { start: 5, end: 6, name: 'b', tags: { 2: 'b', 1: 'a', x: 'c' }, selected: true }] },
  { version: 1, cutSegments: [{ start: '5', name: 'a' }] },
  { version: 1, cutSegments: [{ start: NaN, name: 'a' }] },
  { version: 3, cutSegments: [] },
  { version: 1.0, cutSegments: [] },
  { version: 2.0, cutSegments: [{ start: -0, end: 1e21, name: 'x' }] },
  { version: 2, cutSegments: [{ start: 0, end: 1, name: 'x', unknown: 1 }], unknown: { a: 1 } },
  { version: 2, cutSegments: [{ start: 0, end: 1, name: 'x', tags: { '9': 'a', '10': 'b', '2': 1, '1': 2 } }] },
  { version: 2, cutSegments: [{ start: 0, end: 1, name: 'x', tags: { '9': 1, '10': 2 } }] },
];

const llcTexts = [
  '{\n  version: 2,\n  mediaFileName: \'clip.mp4\',\n  cutSegments: [\n    {\n      start: 0,\n      end: 10.5,\n      name: \'Intro\',\n      tags: { \'my tag\': \'v\' },\n      selected: true,\n    },\n    { start: 20, name: \'Marker\', selected: false },\n  ],\n}\n',
  '{"version":1,"cutSegments":[{"name":"a"},{"start":5,"end":6,"name":"b","tags":{"1":"a","x":"c"}}]}',
  '{ version: 1, cutSegments: [ { start: undefined, name: "x" } ] }',
  '// comment\n{version: 2, cutSegments: [], trailing: true,}\n',
  `{version: 2, mediaFileName: "a\\u00e9\\x41\\n\\t\\"q\\"'a\\'\\\\z", cutSegments: []}`,
  `{version: 2, cutSegments: [{start: 1, end: 2, name: 'a\\u00e9\\x41\\n\\t"q"'a\\'\\\\z'}]}`,
  `{version: 2, cutSegments: [{start: 1, end: 2, name: "a\\x27b\\x22c\\u2764\\u00e9"}]}`,
  '{version: 2, cutSegments: [5]}',
  '{version: 2, cutSegments: [{start: "0", name: "x"}]}',
  '{version: 2}',
  '{version: 2, cutSegments: [{start: NaN, name: "x"}]}',
  '{version: 2, cutSegments: [{start: Infinity, name: "x"}]}',
  '{version: 2, cutSegments: [{start: -0, end: 1e3, name: "x"}]}',
  '{version: 2, cutSegments: [{start: 0x10, end: .5, name: "x"}]}',
  '{version: 2, cutSegments: [{start: 01, name: "x"}]}',
  '{version: 2, cutSegments: [{start: 1., end: 1e, name: "x"}]}',
  '{version: 2, cutSegments: [{start: 1, end: 2, name: "x", tags: {a: 1}}]}',
  '{version: 2, cutSegments: [{start: 1, end: 2, name: "x", tags: {a: "1", b: 2, c: "3", d: 4}}]}',
  '{version: 2, cutSegments: [{start: 1, end: 2, name: "x", selected: "yes"}]}',
  '{version: 2, cutSegments: [{start: 1, end: 2, name: "x", tags: []}]}',
  '',
  '   ',
  '{',
  '}',
  '[1,2]',
  'null',
  'undefined',
  '{version: 3, cutSegments: []}',
  "{version: '2', cutSegments: []}",
  '{version: 1.5, cutSegments: []}',
  '{version: 2, cutSegments: {}}',
  '{version: 2, cutSegments: [null]}',
  '{version: 2, cutSegments: [[]]}',
  '{version: 2, cutSegments: [{}]}',
  '{version: 2, cutSegments: [{start: 1, end: 2, name: "x"}, 3]}',
  '{version: 2, cutSegments: [{start: 1, end: 2, name: "x"}], mediaFileName: null}',
  '{version: 2, cutSegments: [{start: 1, end: 2, name: "x", extra: true}], extra: [1, 2]}',
  '{version: 1, cutSegments: [{name: "a"}, {start: 5, name: "b", tags: {2: "b", 1: "a"}}], selected: 1}',
  '{version: 1, cutSegments: [{start: "5", name: "a"}]}',
  '{version: 1, cutSegments: [{start: NaN, name: "a"}]}',
  '{version: 2, cutSegments: [{start: 1, end: 2, name: "x"}] // trailing comment',
  '{version: 2, cutSegments: [{start: 1, end: 2, name: "x"}],}',
  '{version: 2, cutSegments: [{start: 1, end: 2, name: "x"},]}',
  '{version: 2, cutSegments: [{start: 1, end: 2, name: "x"},,]}',
  '{version: 2, cutSegments: [{start: 1, end: 2, name: "x"}] }',
  '{version:2,cutSegments:[{start:1,end:2,name:"x"}]}',
  '{\n  version: 2,\n  cutSegments: [\n    {\n      start: 1,\n      name: "x",\n    },\n  ],\n}',
  '{version: 2, cutSegments: [{start: 1, end: 2, name: "x"}]\n{version: 2}',
  '{"version": 2, "cutSegments": [{"start": 1, "end": 2, "name": "x", "tags": {"a": "b"}}]}',
  "{version: 2, cutSegments: [{start: 1, end: 2, name: 'it\\'s'}]}",
  '{version: 2, cutSegments: [{start: 1, end: 2, name: "a\\u0000b\\u2028\\u2029c"}]}',
  '{version: 2, cutSegments: [{start: 1, end: 2, name: "tab\\there"}]}',
  '{version: 2, cutSegments: [{start: 1, end: 2, name: "line\\\n continuation"}]}',
  '{version: 2, cutSegments: [{start: 1, end: 2, name: "bad\\q escape"}]}',
  '{version: 2, cutSegments: [{start: 1, end: 2, name: "bad\\1 escape"}]}',
  '{version: 2, cutSegments: [{start: 1, end: 2, name: "bad\\xZ1"}]}',
  '{version: 2, cutSegments: [{start: 1, end: 2, name: "bad\\u12"}]}',
  '{version: 2, cutSegments: [{start: 1, end: 2, name: "bad\\u12G4"}]}',
  '{version: 2, cutSegments: [{start: 1, end: 2, name: "new\nline"}]}',
  '{version: 2, cutSegments: [{start: 1, end: 2, name: "sep\u2028arator"}]}',
  '{version: 2, cutSegments: [{start: 1, end: 2, name: "sep\u2029arator"}]}',
  '{version: 2, cutSegments: [{start: 1, end: 2, name: "cr\rreturn"}]}',
  '{version: 2, cutSegments: [{start: 1, end: 2, name: "crlf\r\nreturn"}]}',
  '{\u00a0version: 2, cutSegments: []}',
  '{version: 2, cutSegments: [], \u3000other: 1}',
  '{\\u0041: 1, version: 2, cutSegments: []}',
  '{\\u0030: 1}',
  '{version: 2, cutSegments: [], \\u0041: 1}',
  '{version: 2, cutSegments: [], \\u0030: 1}',
  '{"\\u0041": 1, version: 2, cutSegments: []}',
  '{"a\\u0000b": 1, version: 2, cutSegments: []}',
  '{version: 2, version: 1, cutSegments: []}',
  '{version: 2, cutSegments: [], cutSegments: [{start: 0, name: "x"}]}',
  '{version: 2, cutSegments: [{start: 0, name: "a", start: 1}]}',
  '{version: 2, cutSegments: [{start: 0, name: "a", START: 1, Start: 2, end: 3}]}',
  '{version: 2, cutSegments: [{start: 0, name: "a", selected: true, selected: false}]}',
  '{version: 2, cutSegments: [{start: 0, name: "a", __proto__: {x: 1}}]}',
  '{version: 2, cutSegments: [{start: 0, name: "a", tags: {__proto__: "x", b: "c"}}]}',
  '{__proto__: 1, version: 2, cutSegments: []}',
  '{constructor: 1, version: 2, cutSegments: []}',
  '{version: 2, cutSegments: [{start: 0, name: "a", tags: {constructor: "x"}}]}',
  '{version: 2, cutSegments: [{start: 0, name: "a", tags: {toString: "x", hasOwnProperty: "y", valueOf: "z"}}]}',
  '{version: 2, cutSegments: [{start: 0, name: "a", tags: {hasOwnProperty: 1}}]}',
  '{version: 2, cutSegments: [{start: 0, name: "a", tags: {valueOf: 1, toString: 2}}]}',
  '{version: 2, cutSegments: [{start: 0, name: "a", tags: {valueOf: 1, hasOwnProperty: 2, toString: 3, a: 4, constructor: 5, b: 6}}]}',
  '{version: 2, cutSegments: [{start: 0, name: "a", tags: {valueOf: 1, hasOwnProperty: 2, toString: 3, a: 4, constructor: 5, b: 6}}], cutSegments2: 1}',
  '{version: 2, cutSegments: [{start: 0, name: "a", tags: {valueOf: 1, hasOwnProperty: 2, toString: 3, a: 4, constructor: 5, b: 6}}], version: 2, mediaFileName: 7}',
  '{version: 2, mediaFileName: 7, cutSegments: [{start: 0, name: "a", tags: {valueOf: 1, hasOwnProperty: 2, toString: 3, a: 4, constructor: 5, b: 6}}]}',
  '{version: 2, cutSegments: [{start: 0, name: "a", tags: {valueOf: 1, hasOwnProperty: 2, toString: 3, a: 4, constructor: 5, b: 6}}], mediaFileName: 7, version: 2}',
  '{version: 2, cutSegments: [{start: 0, name: "a", tags: {valueOf: 1, hasOwnProperty: 2, toString: 3, a: 4, constructor: 5, b: 6}}], mediaFileName: 7}',
  '{version: 2, cutSegments: [{start: 0, name: "a", tags: {valueOf: 1, hasOwnProperty: 2, toString: 3, a: 4, constructor: 5, b: 6}}], version: 2}',
  '{version: 2, cutSegments: [{start: 0, name: "a", tags: {valueOf: 1, hasOwnProperty: 2, toString: 3, a: 4, constructor: 5, b: 6}}], mediaFileName: "x", version: 2}',
];

const llcStringifyCases: unknown[] = [
  { version: 2, cutSegments: [] },
  { version: 2, mediaFileName: 'a"b', cutSegments: [{ start: 1.5, end: undefined, name: "it's", tags: { 'a b': "q'q\"q", x: 'y', '1': 2 }, selected: true }] },
  { version: 2, mediaFileName: "it's", cutSegments: [{ start: 1e21, end: 1e-7, name: 'a\u0001b\u2028\u2029', tags: { 'k\ney': 'v\tab\0', '\b\f\v\r': '\\\\\'' }, selected: false }] },
  { version: 2, mediaFileName: '', cutSegments: [{ start: 0, end: 0, name: '', tags: {}, selected: true }, { start: -0, end: NaN, name: 'x', tags: undefined }] },
  { version: 2, mediaFileName: '\u007f\u0080 é 名前 𝒜', cutSegments: [{ start: 0.1, end: 100, name: "'single \"double", tags: { "'": '"', '': 'empty key', '0': '0', 'if': 'kw', '$_x1': 'ok', 'a-b': 'dash', 'a b': 'space' } }] },
  { version: 2, mediaFileName: 'x', cutSegments: [{ start: 123456789.123, end: 1e-6, name: 'n', tags: { '1': '1', '2': '2', '10': '10', '01': '01', 'a': 'a', 'B': 'B', '_': '_', 'ü': 'ü', '𝒜': '𝒜', 'a1': 'a1', '1a': '1a', '\u200c': 'zwnj', '\u0301': 'combining', 'a\u0301': 'a+combining' } }] },
  { version: 2, cutSegments: [{}] },
  { version: 2, cutSegments: [{ start: 5 }] },
  { version: 2, cutSegments: [{ start: 5, name: 'x', tags: { a: undefined, b: 'c', d: null } }] },
  { version: 2, cutSegments: [{ start: 5, name: 'x', extra: 1 }], extra: { a: [1, { b: null }] } },
  { version: 1, mediaFileName: 'v1', cutSegments: [{ name: 'a' }] },
  { version: 2, mediaFileName: 'a.mp4', cutSegments: [{ start: 0, end: 10, name: 'a', tags: { 'a': '1', 'b': '2' }, selected: true }] },
  { version: 2, mediaFileName: 'a.mp4', cutSegments: [{ start: 0, end: 10, name: 'a', tags: { 'b': '1', 'a': '2', '10': '3', '9': '4', '2': '5', '1': '6' }, selected: true }] },
];

const stateSegments: Any[] = [
  [{ start: 0, end: 10.5, name: 'Intro', tags: { 'my tag': 'v', b: '2', a: '1' }, selected: true, segId: 'id1', segColorIndex: 0 }],
  [{ start: 20, name: 'Marker', selected: false, segId: 'id2', segColorIndex: 3 }, { start: 1.5, end: 2, name: '', selected: true, segId: 'id3', segColorIndex: 1 }],
  [{ start: 0, end: 1, name: 'x', tags: { 'a b': 'c', "'q": 'd', e: 'f' }, selected: true, segId: 'i' }],
  [{ start: 0, end: 1, name: 'x', tags: { 'b': '1', 'a': '2', '10': '3', '9': '4', '2': '5', '1': '6' }, selected: true, segId: 'i' }],
  [{ start: 1e21, end: 1e-7, name: "it's \"q\"", selected: false, segId: 'i', initial: true }],
  [],
];

const importProjectTypeCases = ['/x/clip.csv', '/x/clip.CSV', 'C:\\a\\b.PBF', 'a.edl', 'a.cue', 'a.xml', 'a.fcpxml', 'a.otio', '/Summary.txt', 'summary.txt', 'a.csv.txt', 'a.csv ', 'csv', '.csv', 'a.txt', 'a.llc', 'a.srt', '', 'a.csvx', 'x/Summary.txt', 'a.Csv', 'a.Cue', 'a.XML', 'a.OTIO', 'a.E DL', 'Summary.txt', '/a/b/EDL'];

const llcPathCases: { fp: string | undefined, cod: string | undefined }[] = [
  { fp: '/media/clip.mp4', cod: undefined },
  { fp: '/media/clip.mp4', cod: '/out' },
  { fp: '/media/dir.with.dots/clip.part1.mp4', cod: undefined },
  { fp: 'relative/clip.mp4', cod: 'rel' },
  { fp: '/media/clip', cod: undefined },
  { fp: '/media/.hidden', cod: undefined },
  { fp: 'C:\\Users\\x\\clip.mp4', cod: 'D:\\out' },
  { fp: '/media/clip.mp4', cod: '' },
  { fp: undefined, cod: '/out' },
  { fp: undefined, cod: undefined },
  { fp: '/a b/c d/é 名.mp4', cod: undefined },
];
const isLlcCases = ['/a/clip.llc', '/a/clip.LLC', 'clip.Llc', 'clip.llcx', 'clipllc', '', 'clip.llc/', 'x.llc.', '.llc'];

const readEdlCases: { type: string, data: string | number[], fps?: number | undefined, name?: string }[] = [
  { type: 'csv', data: '\ufeff  Start,End,Name\n1,2,A\n  \n' },
  { type: 'csv', data: '\n' },
  { type: 'csv', data: '' },
  { type: 'csv-frames', data: '100,250\n', fps: 25 },
  { type: 'csv-frames', data: '100,250\n' },
  { type: 'csv-frames', data: '  \ufeff100,250  ', fps: 29.97 },
  { type: 'cutlist', data: '\ufeff[Cut0]\nStart=1\nDuration=2\n\n' },
  { type: 'edl', data: '\ufeff  TITLE: X\n001 AX V C 00:00:00:00 00:00:01:00 00:00:00:00 00:00:00:01\n', fps: 25 },
  { type: 'edl', data: '  10 20 0\n30 40 1  \n', fps: 25 },
  { type: 'edl', data: '10 20 0\n' },
  { type: 'xmeml', data: ' \n<xmeml><sequence><media><video><track><clipitem><in>1</in><out>2</out><rate><timebase>25</timebase></rate></clipitem></track></video></media></sequence></xmeml>' },
  { type: 'xmeml', data: '\ufeff<xmeml><sequence><media><video><track><clipitem><in>1</in><out>2</out><rate><timebase>25</timebase></rate></clipitem></track></video></media></sequence></xmeml>' },
  { type: 'fcpxml', data: '<?xml version="1.0"?><fcpxml><library><event><project><sequence><spine><asset-clip start="1s" duration="2s"/></spine></sequence></project></event></library></fcpxml>' },
  { type: 'dv-analyzer-summary-txt', data: '\ufeff\nAbsolute time DV timecode range Recorded date/time range Frame range\n00:00:00.000 x - y a b - c d e\n00:00:01.000 x - y a b - c d e\n' },
  { type: 'cue', data: 'FILE "a.wav" WAVE\n  TRACK 01 AUDIO\n    TITLE "A"\n    INDEX 01 00:00:00\n', name: 'c.cue' },
  { type: 'cue', data: '\ufeffFILE "a.wav" WAVE\n  TRACK 01 AUDIO\n    TITLE "A"\n    INDEX 01 00:00:00\n', name: 'bom.cue' },
  { type: 'cue', data: '\ufeffFILE "a.wav" WAVE\n  TRACK 01 AUDIO\n    TITLE "A"\n    INDEX 01 00:00:00\n', name: 'bom2.cue' },
  { type: 'cue', data: 'FILE "a.wav" WAVE\n  TRACK 01 AUDIO\n    TITLE "Ünï"\n    INDEX 01 00:00:00\n', name: 'u.cue' },
  { type: 'cue', data: 'FILE "a.wav" WAVE\n  TRACK 01 AUDIO\n    INDEX 02 00:00:00\n', name: 'bad.cue' },
  { type: 'cue', data: '', name: 'empty.cue' },
  { type: 'pbf', data: [0xff, 0xfe, ...utf16le('0=12345*Bookmark 1\n1=67890*Second\n')] },
  { type: 'pbf', data: [] },
  { type: 'pbf', data: utf16le('garbage') },
  { type: 'pbf', data: [0xff, 0xfe] },
  { type: 'srt', data: '\ufeff1\n00:00:01,000 --> 00:00:02,000\nHi\n' },
  { type: 'srt', data: '' },
  { type: 'otio', data: JSON.stringify(otioGood) },
  { type: 'otio', data: '{"OTIO_SCHEMA":"Timeline.1","name":"x","tracks":{"OTIO_SCHEMA":"Stack.1","children":[]}}' },
  { type: 'otio', data: 'not json' },
  { type: 'otio', data: '' },
  { type: 'otio', data: '{"a":1,}' },
  { type: 'otio', data: '[]' },
  { type: 'otio', data: '{version: 2}' },
  { type: 'otio', data: '\ufeff{"a":1}' },
  { type: 'otio', data: '  {"a":1}  ' },
  { type: 'otio', data: '{"a":1} {"b":2}' },
  { type: 'otio', data: '{"a":1}\n' },
  { type: 'llc', data: '{version: 2, cutSegments: [{start: 1, end: 2, name: "x", tags: {a: "b"}, selected: false}]}' },
  { type: 'llc', data: '{version: 1, cutSegments: [{name: "x"}]}' },
  { type: 'llc', data: '{version: 2, cutSegments: [5]}' },
  { type: 'llc', data: 'garbage' },
  { type: 'llc', data: '' },
  { type: 'llc', data: '// c\n{ version: 2, cutSegments: [], }\n' },
  { type: 'youtube', data: '00:00 x\n' },
  { type: 'unknown', data: 'x' },
];

describe('edl', () => {
  it('records edl fixtures', async () => {
    const parseTime = ['12', '1:2', '01:02:03.5', 'abc 00:00:01:', '', '1.2345', '-5', ' 1.5 ', '00:00:01,000', '1:2:3', '123:5', '99:99', '1:60:00', '0', '00:00:00.999', 'x', '\ufeff00:00:01', '.5', ':30', '1e3', '12:34:56.789 rest', '1.2.3', '99999999999999999999:00:00', '1:', '1:2:3:4', '  7\t', '1.000', '1:2:3:4:5', '000:00:01', '1:23:', 'a1', '  ', '\t12', '12\u00a0', '1.5:', '00:00:01,5', '1:2:3.', '1:2:3.4567', '1:2:3.4 5', 'ü1', '1ü', '1:2ü:3', '+5', '--5', '1 :2', '1: 2', '1 : 2 : 3', '123456789012345678901234567890:1:1', '1:1:1.001', '1:1:1.999', '1:1:1.000', '0:0:0.0', '0:0:0:0', '1:2:3.5:6', '1::3', '::5', '1:2::', ':', '::', 'a', '1a:2', '1 :2:3'];

    const frameParser: { fps: number, str: string, out: unknown }[] = [];
    for (const fps of [25, 29.97, 30000 / 1001, 0, 1, -25, 1e9]) {
      for (const str of ['', '100', 'abc', '1e2', '-5', ' 12 ', '1.5x', '.5', '0x10', 'Infinity', 'NaN', '+3', '5.']) {
        frameParser.push({ fps, str, out: sanitize(edl.getFrameValParser(fps)(str)) });
      }
    }
    const frameCountRaw: unknown[] = [];
    for (const fps of [undefined, 25, 29.97, 30000 / 1001, -25, 0]) {
      for (const sec of [0, 1, 2.5, -2.5, 0.5, -0.5, 1.5, 1.4999999, 1e21, 1e-7, NaN, Infinity, -Infinity, 123456.789, 0.49999999999999994, 4503599627370495.5]) {
        frameCountRaw.push({ fps: fps ?? null, sec: sanitize(sec), out: sanitize(edl.getFrameCountRaw(fps, sec)) });
      }
    }

    const csvRaw = csvRawCases.map((csv) => ({ csv, ...run(() => csvParse(csv, {})) }));
    const csv = csvCases.map((c) => ({ csv: c.csv, parser: c.parser, fps: c.fps ?? null, ...run(() => edl.parseCsv(c.csv, c.parser === 'time' ? edl.parseCsvTime : edl.getFrameValParser(c.fps!))) }));

    const stringifyRows: { rows: string[][], delimiter?: string, out: string }[] = [
      { rows: [['Start', 'End', 'Name'], ['1', '2', 'Hi']] },
      { rows: [['a,b', 'c"d', 'e\nf', 'g\rh', 'i\r\nj', '', ' plain ', '"']] },
      { rows: [['a,b', 'c\td', 'e\nf']], delimiter: '\t' },
      { rows: [['a\tb', 'c"d']] },
      { rows: [['ü', '名前', '𝒜']] },
      { rows: [] },
      { rows: [[]] },
      { rows: [['']] },
      { rows: [['', ''], ['x', '']] },
      { rows: [['a', 'b'], ['c', 'd'], ['e', 'f']] },
      { rows: [['a"b', '"c"', '""']] },
      { rows: [["'q'", 'it\'s']] },
      { rows: [['=cmd', '+1', '-1', '@x']] },
      { rows: [['\u2028', '\u2029', 'a\u00a0b']] },
      { rows: [['x'], [], ['y']] },
      { rows: [['a', 'b\nc', 'd\te', 'f\rg', 'h"i', 'j,k'], ['l', 'm\nn', 'o\tp', 'q\rr', 's"t', 'u,v']], delimiter: '\t' },
    ].map((c) => ({ ...c, out: csvStringify(c.rows, c.delimiter ? { delimiter: c.delimiter } : {}) }));

    const cutlist = await Promise.all(cutlistCases.map(async (text) => ({ text, ...(await runAsync(() => edl.parseCutlist(text))) })));
    const mplayer = await Promise.all(mplayerCases.map(async (text) => ({ text, ...(await runAsync(() => edl.parseMplayerEdl(text))) })));
    const cmxEvents = cmxCases.map((c) => ({ text: c.text, ...run(() => parseCmx(c.text)) }));
    const cmx = await Promise.all(cmxCases.map(async (c) => ({ text: c.text, fps: c.fps ?? null, ...(await runAsync(() => edl.parseEdlCmx3600(c.text, c.fps as number))) })));
    const edlDispatch = await Promise.all(edlCases.map(async (c) => ({ text: c.text, fps: c.fps, ...(await runAsync(() => edl.parseEdl(c.text, c.fps))) })));

    const cueObj = cueObjects.map((cuesheet) => ({ cuesheet: sanitize(cuesheet), ...run(() => edl.parseCuesheet(cuesheet as Any)) }));
    // chardet (not ported) picks the file encoding; the Rust side replays that choice on the recorded bytes.
    const cueText = cueTexts.map((text) => {
      const p = tmpAuto(text);
      const r = run(() => cueParser.parse(p));
      const encoding = 'out' in r ? (r.out as { encoding?: string }).encoding : undefined;
      return { text, encoding: encoding ?? null, ...r };
    });
    const cueTextSegments = cueTexts.map((text) => {
      const p = tmpAuto(text);
      return run(() => edl.parseCuesheet(cueParser.parse(p) as Any));
    });

    const pbf = pbfCases.map((c) => ({ ...c, ...run(() => edl.parsePbf(Buffer.from(c.bytes))) }));
    const xmeml = xmemlCases.map((text) => ({ text, ...run(() => edl.parseXmeml(text)) }));
    const fcpxml = fcpxmlCases.map((text) => ({ text, ...run(() => edl.parseFcpXml(text)) }));
    const youtube = youtubeCases.map((text) => ({ text, ...run(() => edl.parseYouTube(text)) }));
    const srt = srtCases.map((text) => ({ text, ...run(() => edl.parseSrt(text)) }));
    const srtSegments = srtCases.map((text) => ({ text, ...run(() => edl.parseSrtToSegments(text)) }));
    const dv = dvCases.map((text) => ({ text, ...run(() => edl.parseDvAnalyzerSummaryTxt(text)) }));
    const otio = otioCases.map((data) => ({ input: sanitize(data), ...run(() => edl.parseOtio(data)) }));
    const dji1 = dji1Cases.map((lines) => ({ lines, ...run(() => edl.parseDjiGps1(lines)) }));
    const dji2 = dji2Cases.map((lines) => ({ lines, ...run(() => edl.parseDjiGps2(lines)) }));

    const exp: Record<string, unknown[]> = {};
    for (const fn of ['formatCsvSeconds', 'formatCsvHuman', 'formatTsvHuman', 'formatSrt', 'formatYouTube'] as const) {
      exp[fn] = exportSegments.map((segments) => ({ segments, out: (edl[fn] as Any)(segments) }));
    }
    exp.formatCsvFrames = [];
    for (const fps of exportFps) {
      for (const segments of exportSegments) {
        exp.formatCsvFrames.push({ segments, fps: fps ?? null, out: edl.formatCsvFrames({ cutSegments: segments, getFrameCount: (sec: number) => edl.getFrameCountRaw(fps, sec) }) });
      }
    }

    const importProjectType = importProjectTypeCases.map((p) => ({ path: p, out: getImportProjectType(p) ?? null }));
    const llcPath = llcPathCases.map((c) => ({ ...c, cod: c.cod ?? null, out: getSuffixedOutPath({ customOutDir: c.cod, filePath: c.fp, nameSuffix: 'proj.llc' }) ?? null }));
    const isLlc = isLlcCases.map((p) => ({ path: p, out: edlStore.isLlcProjectPath(p) }));

    const llcSchema = llcSchemaCases.map((input) => {
      const parseS = (schema: Any) => {
        try { return { ok: true, value: sanitize(schema.parse(input)) }; } catch (err) {
          if (err instanceof Error && 'issues' in err) return { ok: false, name: err.name, message: err.message, issues: sanitize((err as Any).issues) };
          return { ok: false, name: (err as Error).name, message: (err as Error).message };
        }
      };
      return { input: sanitize(input), v2: parseS(llcProjectV2Schema), v1: parseS(llcProjectV1Schema) };
    });
    const llcLoad = await Promise.all(llcTexts.map(async (text) => {
      const p = tmpAuto(text);
      return { text, ...(await runAsync(() => edlStore.loadLlcProject(p))) };
    }));
    const llcRead = await Promise.all(llcTexts.slice(0, 20).map(async (text) => {
      const p = tmpAuto(text);
      return { text, ...(await runAsync(() => edlStore.readEdlFile({ type: 'llc', path: p, fps: undefined }))) };
    }));
    const llcSave = await Promise.all(stateSegments.map(async (segments) => {
      const p = path.join(tmp, `save${fileI++}.llc`);
      const mediaFilePath = '/media/dir/clip.part1.mp4';
      const r = await runAsync(() => edlStore.saveLlcProject({ savePath: p, mediaFilePath, cutSegments: segments }));
      let text: string | null = null;
      try { text = readFileSync(p, 'utf8'); } catch { text = null; }
      const sorted = segments.every((seg: Seg) => { const keys = Object.keys(seg.tags ?? {}); return JSON.stringify(keys) === JSON.stringify([...keys].sort()); });
      return { segments, mediaFilePath, tagsSorted: sorted, ...r, text };
    }));
    const llcStringify = llcStringifyCases.map((project) => ({ project: toTree(project), out: JSON5.stringify(project, null, 2) }));
    const llcStringifyCompact = [llcStringifyCases[0], llcStringifyCases[3]].map((project) => ({ project: toTree(project), out: JSON5.stringify(project) }));
    const json5Parse = llcTexts.map((text) => run(() => JSON5.parse(text)));

    const readEdl: unknown[] = [];
    for (const c of readEdlCases) {
      const ext = c.type === 'llc' ? 'llc' : c.type === 'srt' ? 'srt' : c.type === 'otio' ? 'otio' : c.type === 'xmeml' ? 'xml' : c.type === 'fcpxml' ? 'fcpxml' : c.type === 'cue' ? 'cue' : c.type === 'pbf' ? 'pbf' : c.type === 'dv-analyzer-summary-txt' ? 'txt' : c.type === 'cutlist' ? 'txt' : c.type === 'edl' ? 'edl' : 'csv';
      const name = `${fileI++}-${c.name ?? `f.${ext}`}`;
      const p = tmpFile(name, typeof c.data === 'string' ? c.data : Buffer.from(c.data));
      const r = await runAsync(() => edlStore.readEdlFile({ type: c.type as Any, path: p, fps: c.fps }));
      const encodingR = c.type === 'cue' ? run(() => (cueParser.parse(p) as { encoding?: string }).encoding ?? null) : { out: null };
      const encoding = 'out' in encodingR ? encodingR.out : null;
      readEdl.push({ type: c.type, name, data: sanitize(c.data), fps: c.fps ?? null, encoding, ...(r as Any) });
    }

    writeFixture('edl', sanitize({
      parseTime: parseTime.map((str) => ({ str, out: sanitize(edl.parseCsvTime(str)) })),
      frameParser, frameCountRaw, csvRaw, csv, stringifyRows, cutlist, mplayer, cmxEvents, cmx, edlDispatch,
      cueObj, cueText, cueTextSegments, pbf, xmeml, fcpxml, youtube, srt, srtSegments, dv, otio, dji1, dji2, export: exp,
      importProjectType, llcPath, isLlc, llcSchema, llcLoad, llcRead, llcSave, llcStringify, llcStringifyCompact, json5Parse, readEdl,
    }));
  });
});
