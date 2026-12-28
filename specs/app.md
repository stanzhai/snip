# LosslessCut 3.70.3 — Application Shell: Behavioral Specification

Target: re-implementation in Rust ("snip", UI framework "cpui") without reading the TypeScript source again.
Source of truth: `/Users/stan/Projects/learn/lossless-cut` at commit `89a3d70d` (package version 3.70.3, Electron 45, electron-store, yargs-parser, zod, i18next, express, winston).

Conventions used below:
- `t('…')` quotes are **i18n keys**, which in this project are identical to the English text (see Appendix A for the exhaustive list).
- `[INFERENCE]` marks behaviour derived from a dependency or platform rather than read from this repo's code.
- `code` formatting is used for literal identifiers (config keys, IPC channel names, action names, CLI flags).
- Time is seconds (float) unless stated otherwise.

## 0. Scope, source map, and the flags/settings that do NOT exist

Covered subsystems (and the files they were read from):

| Area | Files |
|---|---|
| Main process bootstrap, window, single instance, IPC, CLI | `src/main/index.ts`, `src/main/util.ts`, `src/main/networking.ts`, `src/main/devirtualizePath.ts`, `src/main/isDev.ts`, `src/main/isStoreBuild.ts`, `src/main/common.ts` |
| Config store | `src/main/configStore.ts`, `src/common/types.ts` (zod), `src/renderer/src/hooks/useUserSettingsRoot.ts` |
| Menu / context menu / about / update / logger / i18n main | `src/main/menu.ts`, `contextMenu.ts`, `aboutPanel.ts`, `updateChecker.ts`, `logger.ts`, `i18n.ts`, `i18nCommon.ts` |
| HTTP API | `src/main/httpServer.ts`, `httpServerUtil.ts`, `docs/api.md` |
| Preload / RPC | `src/preload/index.ts`, `window.d.ts` |
| Root state machine | `src/renderer/src/App.tsx` (2892 lines, read in full) |
| Settings UI / shortcuts dialog / batch UI / dialogs | `components/Settings.tsx`, `components/KeyboardShortcuts.tsx`, `components/BatchFile.tsx`, `BatchFilesList.tsx`, `LastCommands.tsx`, `components/WhatsNew.tsx`, `components/GenericDialog.tsx`, `swal.ts`, `contexts.ts`, `hooks/useLoading.ts`, `hooks/useErrorHandling.ts`, `errors.ts`, `index.tsx`, `NoFileLoaded.tsx`, `reporting.tsx`, `dialogs/index.tsx`, `hooks/useDirectoryAccess.ts`, `hooks/useSegmentsAutoSave.ts`, `hooks/useHtml5ify.tsx`, `hooks/useKeyboard.ts`, `util.ts`, `util/constants.ts`, `colors.ts`, `styles.ts`, `main.css`, `BottomBar.tsx` (simple-mode parts), `TopMenu.tsx`, `SegmentList.tsx` (header/footer), `mifi.ts`, `whatsNew.ts`, `timelineWheel.ts`, `hooks/useTimelineScroll.ts`, `versions.json` |
| FFmpeg helpers touched by the shell | `src/main/compatPlayer.ts`, the ffprobe/html5ify/fix-duration/decimate parts of `src/renderer/src/ffmpeg.ts`, `src/main/ffmpeg.ts`, `hooks/useFfmpegOperations.ts` (only the pieces the shell invokes) |
| Docs | `docs/cli.md`, `api.md`, `getting-started.md`, `batch.md`, `installation.md`, `requirements.md`, `troubleshooting.md` |
| Strings | `locales/en/translation.json` (932 keys, flat, all strings) — Appendix A |

**Flags and settings named in the task that do not exist in 3.70.3** (verified by grep over `src/`, `docs/`, `package.json`):

- `--no-splash`: no splash screen exists at all. Unknown flags are simply ignored by the app (Electron/Chromium may consume some, e.g. `--no-sandbox`, `--disable-gpu`, `--disable-features=…`, which are documented in `docs/troubleshooting.md`).
- `--ffmpeg-path`: does not exist. FFmpeg directory is overridden with `--settings-json '{customFfPath:"/dir"}'` or in Settings.
- `--port`: does not exist. The flag is `--http-api` (optionally followed by a port number, default 8080).
- `--preview-mode`, `--open-file-video-track`: do not exist.
- Settings `hideWindowOnMacOsClose` and `autoSaveInterval`: do not exist. On macOS closing the window quits the app (`window-all-closed` → `app.quit()` on every platform, unless a quit confirmation cancels it). Project auto-save uses a hard-coded 500 ms debounce (2000 ms in dev builds).

---

## 1. Process architecture and IPC surface

### 1.1 Processes

```rust
struct App {
    main: MainProcess,          // Node/Electron main: config store, window, menu, HTTP server, ffmpeg runner, OS integration
    renderer: RendererProcess,  // React app: all state (see §7), settings mirror, dialogs, keyboard
}
```

- The renderer has `nodeIntegration: true`, `contextIsolation: false`, `webSecurity: !isDev`, and a preload that exposes `window.electron` as a Proxy: `window.electron.method(...args)` ⇒ `ipcRenderer.invoke('__electron_rpc__', method, args)`.
- The renderer also has `@electron/remote`; `remote.require('./index.js')` returns a legacy object with `ffmpeg`, `i18n` (i18next of main), `compatPlayer`, `configStore`, `isLinux`, `isWindows`, `isMac`, `platform`, `arch`, `isDev`, `lossyMode`, `pathToFileURL`, `hasDisabledNetworking`. In Rust this is just "the renderer calls into the app library directly"; keep the API boundaries because they define what is sync vs async.
- `process.mas` (Mac App Store build) and `process.windowsStore` (Microsoft Store build) ⇒ `isStoreBuild`. MAS also implies `isMasBuild`.

### 1.2 RPC methods exposed by main (`__electron_rpc__`, all async)

| method | signature | behaviour |
|---|---|---|
| `pathExists` | `(path: String) -> bool` | `fs.access(path, F_OK)`; false on error |
| `downloadMediaUrl` | `(url: String, out_path: String)` | throws `Error('Networking is disabled')` if networking disabled; runs `ffmpeg` with args (exact order) `['-hide_banner','-loglevel','error','-user_agent','Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36','-i',url,'-c','copy',outPath]` |
| `fileTypeFromFile` | `(path) -> Option<{mime, ext, …}>` | `file-type` package detection (magic bytes) |
| `focusWindow` | `()` | `app.focus({steal: true})`, logs on error |
| `quitApp` | `()` | `setTimeout(1000).then(app.quit())` — the delay lets the HTTP API respond |
| `setProgressBar` | `(v: f64)` | `mainWindow.setProgressBar(v)`; renderer passes `progress ?? -1` (`-1` removes the bar) |
| `sendOsNotification` | `(options: {title, body?})` | `Notification.isSupported()` guard; `new Notification(options).show()`; `failed` event logged |
| `writeClipboardText` / `readClipboardText` | `(String)` / `() -> String` | system clipboard |
| `openExternal` | `(url)` | **no-op + warn log** if networking is disabled; else `shell.openExternal(url)` |

Other IPC handled by main (`ipcMain.handle`): `tryTrashItem(path)` — `stat` first, return silently on `ENOENT`, else `shell.trashItem(path)`; `showItemInFolder(path)` — `shell.showItemInFolder(path)`.

### 1.3 Channel list (exact names)

Renderer → main (`ipcRenderer.send`, fire and forget): `appEvent`, `renderer-ready`, `setAskBeforeClose`, `setLanguage`, `apiActionResponse`.

Main → renderer (`webContents.send`), each registered in `App.tsx` as an action handler (see §7.15 for the complete action table): `openFiles`, `apiAction`, `openFilesDialog`, `openDirDialog`, `promptDownloadMediaUrl`, `closeCurrentFile`, `closeBatch`, `importEdlFile`, `exportEdlFile`, `exportYouTube`, `html5ify`, `fixInvalidDuration`, `decimate`, `toggleSettings`, `extractAllStreams`, `showStreamsSelector`, `createNumSegments`, `createFixedDurationSegments`, `createFixedByteSizedSegments`, `createRandomSegments`, `createSegmentsFromKeyframes`, `reorderSegsByStartTime`, `shuffleSegments`, `combineOverlappingSegments`, `combineSelectedSegments`, `splitCurrentSegment`, `invertAllSegments`, `fillSegmentsGaps`, `shiftAllSegmentTimes`, `alignSegmentTimesToKeyframes`, `clearSegments`, `concatBatch`, `setStartTimeOffset`, `detectBlackScenes`, `detectSilentScenes`, `detectSceneChanges`, `readAllKeyframes`, `toggleLastCommands`, `toggleKeyboardShortcuts`, `openSendReportDialog`, plus every keyboard action name (the renderer registers `ipcRenderer.on(name, …)` for **all** actions, so a menu item and a key binding are the same thing).

`AppEvent` (renderer → main, channel `appEvent`):

```rust
enum AppEvent {
    ExportStart { path: String },
    ExportComplete { paths: Option<Vec<String>> }, // None when export failed
}
```

`ApiActionRequest` (main → renderer, channel `apiAction`; answered on `apiActionResponse` with `{ id }`):

```rust
struct ApiActionRequest { id: u32, action: String, args: Option<Vec<JsonValue>> }
```

### 1.4 Chromium switches set before ready

- `app.commandLine.appendSwitch('enable-blink-features', 'AudioVideoTracks')` (needed for `<video>.videoTracks/audioTracks`).
- `app.commandLine.appendSwitch('disable-features', [existing, 'HardwareMediaKeyHandling', 'MediaSessionService'].filter(Boolean).join(','))` (OS media keys break the player).
- `process.traceDeprecation = true; process.traceProcessWarnings = true;`
- `electronUnhandled({ showDialog: true, logger })` — unhandled rejections/errors show a native dialog and are logged.
- `app.name = 'LosslessCut'` (hence `userData` = `appData/LosslessCut`).
- Windows only: `app.setAppUserModelId('LosslessCut')` so OS notifications show the app title.

---

## 2. Startup sequence and CLI

### 2.1 Argument parsing (`parseCliArgs`)

```ts
function parseCliArgs(rawArgv = process.argv) {
  const ignoreFirstArgs = process.defaultApp ? 2 : 1; // dev (electron .): drop "electron" and "index.js"; prod: drop exe
  const argsWithoutAppName = rawArgv.length > ignoreFirstArgs ? rawArgv.slice(ignoreFirstArgs) : [];
  return yargsParser(argsWithoutAppName, {
    boolean: ['disable-networking'],
    string: ['settings-json', 'config-dir', 'lossy-mode', 'keyboard-action'],
  });
}
```

yargs-parser semantics that matter ([INFERENCE] from yargs-parser defaults, `camel-case-expansion`, `boolean-negation`, `parse-numbers` all on):

- Every `--kebab-case` flag is available both as `argv['kebab-case']` and `argv.kebabCase`. The app reads the camelCase keys: `settingsJson`, `keyboardAction`, `httpApi`, `disableNetworking`, `configDir`, `localesPath`, `lossyMode`.
- Flags declared in `string` are never coerced to numbers. `--http-api` is **not** declared, so `--http-api 8081` → number `8081`; `--http-api` alone → `true`; `--http-api=abc` → `'abc'`. The app does `typeof httpApi === 'number' ? httpApi : 8080`.
- `--disable-networking` is boolean: `--disable-networking` → `true`, `--no-disable-networking` → `false`.
- `--locales-path` is auto-detected (string when given a value).
- Positional arguments land in `argv._` (numeric-looking ones become numbers; the app always does `_.map(String)`).
- Unknown flags (e.g. `--no-splash`) are parsed into `argv` and ignored by the app.

Recognized flags (all others ignored):

| flag | type | consumed where | semantics |
|---|---|---|---|
| `[files…]` (positional) | string[] | `init`, `second-instance` | Files/directories to open. First instance: stored in `filesToOpen` **only if** no `open-file` event had already queued something, sent to the renderer on `renderer-ready`. Relative paths are resolved by the renderer with `path.resolve` against the process cwd. |
| `--settings-json <json\|json5>` | string | `init` | Merged into the config store, see §3.5. Invalid ⇒ **nothing applied**, error logged. |
| `--config-dir <dir>` | string | `configStore.init` | Directory in which `config.json` lives (default: `userData`, or exe-neighbour on Windows, see §3.3). |
| `--disable-networking` | boolean | `setDisableNetworking` | Offline mode: blocks `openExternal`, `downloadMediaUrl`, update check, the "mifi link" fetch. |
| `--http-api [port]` | `true \| number \| string` | `init` | Starts the HTTP API on `127.0.0.1:<port>` (default 8080), see §6. |
| `--keyboard-action <name> [json5 args…]` | string + positionals | `second-instance` only | Sends an action to the running instance. Ignored (warn) in the first instance. |
| `--lossy-mode <json\|json5>` | string | module scope of `index.ts` | `z.object({ videoEncoder: z.enum(['libx264','libx265','libsvtav1']) })` parsed with JSON5; a parse failure throws at startup (uncaught). Result exposed to renderer as `lossyMode` (makes every export re-encode video). |
| `--locales-path <dir>` | string | `i18nCommon.setCustomLocalesPath` | Custom locales root (translators). |

### 2.2 `init()` — exact order

```
init():
  try:
    log 'LosslessCut version' app.getVersion() {isDev}
    await configStore.init({ customConfigDir: argv.configDir })        # §3
    allowMultipleInstances = cfg.allowMultipleInstances
    language = cfg.language
    if (!allowMultipleInstances && !requestSingleInstanceLock({ argv: process.argv })):
        log 'Found running instance, quitting'; app.quit(); return
      # (process.mas ⇒ lock skipped entirely, returns true)
    app.on('second-instance', …)                                         # §2.4
    app.on('window-all-closed', () => app.quit())                        # all platforms incl. macOS
    app.on('activate', () => { if (mainWindow == null) createWindow() })
    ipcMain.on('renderer-ready', () => { rendererReady = true; if (filesToOpen.length) openFiles(filesToOpen) })
    app.on('open-file', (e, path) => { openFilesEventually([path]); e.preventDefault() })   # macOS "Open with"
    ipcMain.on('setAskBeforeClose', (val) => askBeforeClose = val)
    ipcMain.on('setLanguage', (lang) => changeLanguage(lang))
    ipcMain.handle('tryTrashItem' | 'showItemInFolder')                  # §1.2
    ipcMain.on('apiActionResponse', ({id}) => { apiActionRequests.get(id)?.(); delete })
    await readyPromise                                                    # app.whenReady(), captured at module load
    nativeTheme.themeSource = cfg.theme; cfg.onDidChange('theme', t => nativeTheme.themeSource = t)
    nativeTheme.on('updated', () => mainWindow?.setBackgroundColor(getBackgroundColor()))
    log 'CLI arguments' argv
    if (argv.keyboardAction) warn '--keyboard-action only works with an already running instance …ignoring it and its arguments'
    else if (filesToOpen.length === 0) filesToOpen = argv._.map(String)
    setDisableNetworking(argv.disableNetworking)
    if (argv.settingsJson != null) applySettingsJson(argv.settingsJson)  # §3.5
    if (argv.httpApi != null) { port = typeof httpApi === 'number' ? httpApi : 8080; await startHttpServer({port}) }
    if (isDev) installReactDevTools()                                     # dev only
    createWindow()                                                        # §2.5
    await changeLanguage(language)                                        # also rebuilds menu + about panel
    if (!hasDisabledNetworking() && cfg.enableUpdateCheck && !isStoreBuild):
        newVersion = await checkNewVersion(); if (newVersion) updateMenu()   # §11.6 (blocks until the HTTP request finishes)
  catch err: log error 'Failed to initialize' err     # app keeps running possibly without a window
```

Notes:
- `changeLanguage(language)` uses the `language` value read **before** `--settings-json` was applied. The renderer corrects this on mount (it re-reads the store and calls `i18n.changeLanguage` + sends `setLanguage`).
- `openFilesEventually(paths)`: if the renderer is already ready → `webContents.send('openFiles', paths)` immediately, else the paths replace `filesToOpen` (a later call overwrites an earlier queued one).
- `filesToOpen` is not cleared after being sent.

### 2.3 Single instance

- Lock is requested only when `allowMultipleInstances == false` (default) and not a MAS build. `additionalData = { argv: process.argv }` of the **second** instance.
- Second instance: if the lock is not acquired it logs and quits immediately (before touching settings/HTTP).

### 2.4 `second-instance` handler (first instance)

```
focus/restore mainWindow
argv2 = parseCliArgs(additionalData.argv)        # additionalData validated with zod {argv: string[]}; invalid ⇒ return
if (argv2.keyboardAction):
    try   sendApiAction(keyboardAction, parseCliKeyboardActionArgs(keyboardAction, argv2._, workingDirectory))
    catch log error 'Invalid --keyboard-action arguments'
else if (argv2._.length > 0) openFilesEventually(resolveCliFileArgs(argv2._.map(String), workingDirectory))
```

`resolveCliFileArgs(args, cwd)` = `args.map(a => isAbsolute(a) ? a : path.resolve(cwd, a))` — the second instance's cwd is used because that is where the user typed the relative paths.

`parseCliKeyboardActionArgs(action, rawArgs, cwd)`:
1. `args = rawArgs.map(a => JSON5.parse(String(a)))` (throws on invalid JSON5).
2. If `action !== 'openFiles'` return `args`.
3. Else validate `args` against `z.tuple([z.string().array()])`; on success return `[resolveCliFileArgs(args[0], cwd)]`, else return `args` unchanged.

So `LosslessCut --keyboard-action goToTimecodeDirect '{"time": "12.23"}'` → `sendApiAction('goToTimecodeDirect', [{time:'12.23'}])`, and `LosslessCut --keyboard-action openFiles '["a.mp4","b.mp4"]'` resolves both paths relative to the caller's cwd. The command returns immediately (fire-and-forget; `sendApiAction` waits for the renderer's response internally but nothing waits for the promise).

### 2.5 Window creation (`createWindow`)

```rust
struct WindowBounds { x: i32, y: i32, width: u32, height: u32, is_maximized: Option<bool> } // stored in config `windowBounds`
```

`getSavedBounds()`:
- If no saved bounds → `{options: {}, isMaximized: false}` → Electron default size (800×600 [INFERENCE: Electron default]) and default position.
- Else `area = screen.getDisplayMatching(bounds).workArea`; `width = min(bounds.width, area.width)`, `height = min(bounds.height, area.height)`; the saved position is used only if the window lies entirely inside the work area (`x >= area.x && y >= area.y && x+width <= area.x+area.width && y+height <= area.y+area.height`), otherwise it is centered on that display: `round(area.x + (area.width-width)/2)`, same for y.

`new BrowserWindow({ ...savedBounds.options, darkTheme: true, webPreferences: { contextIsolation: false, nodeIntegration: true, webSecurity: !isDev, preload: <preload.cjs> }, backgroundColor: dark ? '#333' : '#fff', minWidth: 300, minHeight: 300 })`; `if (isMaximized) maximize()`.

- `getBackgroundColor()` = `nativeTheme.shouldUseDarkColors ? '#333' : '#fff'` (updated on `nativeTheme 'updated'`).
- Load: dev → `http://localhost:3001`; prod → `loadFile('out/renderer/index.html')` (file URL, so special characters in paths work).
- Window bounds persistence: on `maximize`, `unmaximize`, `resize`, `move` a **500 ms debounced** handler stores `{x,y,width,height,isMaximized}` from `getNormalBounds()` + `isMaximized()` into config `windowBounds`, only while config `storeWindowBounds` is true.
- `closed` → `mainWindow = null`.
- `close` event:
  ```
  if (!askBeforeClose) return;
  choice = dialog.showMessageBoxSync(mainWindow, { type:'question', buttons:['Yes','No'], title:t('Confirm quit'), message:t('Are you sure you want to quit?') })
  if (choice === 1) e.preventDefault();     // 'No'
  ```
  The button labels are the literal English strings `'Yes'`/`'No'` (not translated). `askBeforeClose` is a main-process boolean set by the renderer via `setAskBeforeClose(askBeforeClose && isFileOpened)` — i.e. the confirmation appears only when the setting is on **and** a media file is currently open. There is **no** "work in progress" check for quitting; an export in progress is simply killed with the app.

`quitApp()` (action `quit`) waits 1 s then quits so pending HTTP responses flush.

### 2.6 File association open

- macOS `open-file` event → `openFilesEventually([path])`, `preventDefault()`.
- Windows/Linux: the OS launches a second process with the file as a positional argument → §2.3/§2.4 (handed to the running instance).
- Registered extensions (from `package.json` `build.fileAssociations`, identical for mac and win):
  - Video (`name: 'Video', description: 'Video files', role: 'Viewer'`): `webm mkv flv vob ogv drc gif gifv mng avi mts m2ts ts mov qt wmv yuv rm rmvb asf amv mp4 m4v mpg mp2 mpeg mpe mpv m2v svi 3gp 3g2 mxf roq nsv f4v f4p f4a f4b`
  - Audio (`name: 'Audio', description: 'Audio files', role: 'Viewer'`): `aa aac aax act aiff alac amr ape au awb dct dss dvf flac gsm iklax ivs m4a m4b m4p mmf mp3 mpc msv nmf nsf ogg oga mogg opus ra rf64 sln tta voc vox wav wma wv 8svx cda`
  - Project (`name: 'LosslessCut project', description: 'LosslessCut project', role: 'Editor'`): `llc`. macOS declares UTI `no.mifi.losslesscut.project` conforming to `public.plain-text`.
  - Linux desktop entry (`no.mifi.losslesscut.desktop`): `MimeType=video/mpeg;video/x-mpeg;video/msvideo;video/quicktime;video/x-anim;video/x-avi;video/x-ms-asf;video/x-ms-wmv;video/x-msvideo;video/x-nsv;video/x-flc;video/x-fli;video/x-flv;video/vnd.rn-realvideo;video/mp4;video/mp4v-es;video/mp2t;application/ogg;application/x-ogg;video/x-ogm+ogg;audio/x-vorbis+ogg;application/x-matroska;audio/x-matroska;video/x-matroska;video/webm;`, `StartupWMClass=losslesscut`.

### 2.7 Open dialogs (filters, titles, default path)

`showOpenDialog({ filters, title, defaultPath, properties, message?, buttonLabel? })`:
- Default `filters` = on Windows only `[{ name: t('All Files'), extensions: ['*'] }]`; macOS/Linux get no filter (all files selectable).
- `effectiveDefaultPath = defaultPath || lastDialogDir` where `lastDialogDir` (config) is used only if it currently exists and is a directory.
- After a non-cancelled dialog, `config.lastDialogDir = dirname(filePaths[0])` (errors logged only).

| dialog | properties | title | extra |
|---|---|---|---|
| Open file (`openFilesDialog`, menu File → Open, ⌘/Ctrl+O) | `openFile, multiSelections` | `Open file` | `defaultPath = lastOpenedPathRef` (first path of the previous open, session only) |
| Open folder (`openDirDialog`, menu File → Open folder) | `openDirectory, multiSelections` | `Open folder` | same defaultPath |
| Import project (menu File → Import project …, action `importEdlFile(type)`) | `openFile` | `Import project` | filters per type: csv/csv-frames → `CSV files [csv]`; xmeml → `XML files [xml]`; fcpxml → `FCPXML files [fcpxml]`; cue → `CUE files [cue]`; pbf → `PBF files [pbf]`; edl → `EDL [*]`; dv-analyzer-summary-txt → `DV Analyzer Summary.txt [txt]`; srt → `Subtitles (SRT) [srt]`; llc → `LosslessCut project [llc]`; youtube → no file dialog, a textarea prompt; otio/cutlist → no filter. `defaultPath = type==='llc' ? outDir : dirname(mediaFile)` |
| Export project (`exportEdlFile(type)`, save dialog) | — | `Export project` | default file name `<basename>.<ext>` in out dir; filters: csv/csv-human/csv-frames → `CSV files [csv,txt]`; tsv-human → `TXT files [tsv,txt]`; srt → `Subtitles (SRT) [srt,txt]`; llc → `LosslessCut project [llc,llc]` |
| Working directory (`askForOutDir`) | `openDirectory, createDirectory` | `Where do you want to save output files?` | message `Where do you want to save output files? Make sure there is enough free space in this folder`, button `Select output folder`; result must be exactly one existing directory |
| Input dir permission (`askForInputDir`, MAS sandbox) | `openDirectory, createDirectory` | `Please confirm folder` | message `Press confirm to grant LosslessCut access to write the project file (due to App Sandbox restrictions).`, button `Confirm` |
| Custom FFmpeg dir (`askForFfPath`) | `openDirectory` | `Select custom FFmpeg directory` | |
| Include tracks from other file (`showIncludeExternalStreamsDialog`) | `openFile` | `Include more tracks from other file` | defaultPath = media dir |

### 2.8 Logging (`logger.ts`)

- winston logger, format `"<ISO timestamp> <level>: <util.format(message, ...splat)>"`.
- Transports: console (all levels) + file `app.log` in `app.getPath('userData')` when packaged, else `./app.log` (cwd). File: level `debug`, append, `maxsize 1e6`, `maxFiles 100`, `tailable`.
- Menu Help → Log file opens it (via `devirtualizePath`, see §3.3).

### 2.9 Renderer bootstrap (`index.tsx`, `App` mount effects)

- `console.log('Version', app.getVersion())`; fonts Open Sans 300–800 (+italics), `@radix-ui/themes/styles.css`, `main.css`, `swal2.scss`.
- Root: `<StrictMode><ErrorBoundary><Suspense fallback={<div/>}><App/></Suspense></ErrorBoundary></StrictMode>`. `ErrorBoundary` is a last-resort React error boundary [not read in detail; it is the only crash UI].
- On mount `App`:
  1. `document.ondragover = document.ondragend = dragPreventer` (preventDefault) and `ipcRenderer.send('renderer-ready')` (which releases `filesToOpen` in main).
  2. `document.body 'drop'` → preventDefault (stops Electron opening a new window for dropped files).
  3. `setAskBeforeClose(askBeforeClose && isFileOpened)` whenever either changes.
  4. `setProgressBar(progress ?? -1)` on progress change.
  5. `ffmpegSetCustomFfPath(customFfPath)` on change; `runStartupCheck` (§7.1) on mount and whenever `customFfPath` changes.
  6. `i18n.changeLanguage(language ?? undefined)` + `ipcRenderer.send('setLanguage', language)` when `language` changes.
  7. `loadMifiLink()` once (only `!isStoreBuild && !hasDisabledNetworking()`), result shown on the no-file screen (§11.9).
  8. Keyboard handling (`useKeyboard`, §9.2), `updateKeyboardLayout()` on window focus.
  9. `WhatsNew` component sets `lastAppVersion = appVersion` on mount (after capturing the previous value).

---

## 3. Configuration store

### 3.1 Schema (verbatim from `src/common/types.ts`)

```ts
export const keyboardActionSchema = z.enum(['addSegment', 'togglePlayResetSpeed', 'togglePlayNoResetSpeed', 'reducePlaybackRate', 'reducePlaybackRateMore', 'increasePlaybackRate', 'increasePlaybackRateMore', 'timelineToggleComfortZoom', 'seekPreviousFrame', 'seekNextFrame', 'captureSnapshot', 'captureSnapshotToClipboard', 'setCutStart', 'setCutEnd', 'removeCurrentSegment', 'removeCurrentCutpoint', 'cleanupFilesDialog', 'splitCurrentSegment', 'focusSegmentAtCursor', 'selectSegmentsAtCursor', 'increaseRotation', 'goToTimecode', 'seekBackwards', 'seekBackwards2', 'seekBackwards3', 'seekBackwardsPercent', 'seekBackwardsKeyframe', 'jumpCutStart', 'seekForwards', 'seekForwards2', 'seekForwards3', 'seekForwardsPercent', 'seekForwardsKeyframe', 'jumpCutEnd', 'jumpTimelineStart', 'jumpTimelineEnd', 'jumpFirstSegment', 'jumpPrevSegment', 'jumpSeekFirstSegment', 'jumpSeekPrevSegment', 'timelineZoomIn', 'batchPreviousFile', 'jumpLastSegment', 'jumpNextSegment', 'jumpSeekLastSegment', 'jumpSeekNextSegment', 'timelineZoomOut', 'batchNextFile', 'batchOpenSelectedFile', 'batchOpenPreviousFile', 'batchOpenNextFile', 'undo', 'redo', 'copySegmentsToClipboard', 'toggleFullscreenVideo', 'labelCurrentSegment', 'export', 'toggleKeyboardShortcuts', 'increaseVolume', 'decreaseVolume', 'toggleMuted', 'detectBlackScenes', 'detectSilentScenes', 'detectSceneChanges', 'toggleLastCommands', 'play', 'pause', 'reloadFile', 'html5ify', 'makeCursorTimeZero', 'togglePlayOnlyCurrentSegment', 'toggleLoopOnlyCurrentSegment', 'toggleLoopStartEndOnlyCurrentSegment', 'togglePlaySelectedSegments', 'toggleLoopSelectedSegments', 'editCurrentSegmentTags', 'duplicateCurrentSegment', 'reorderSegsByStartTime', 'invertAllSegments', 'fillSegmentsGaps', 'shiftAllSegmentTimes', 'alignSegmentTimesToKeyframes', 'readAllKeyframes', 'createSegmentsFromKeyframes', 'createFixedDurationSegments', 'createNumSegments', 'createFixedByteSizedSegments', 'createRandomSegments', 'shuffleSegments', 'combineOverlappingSegments', 'combineSelectedSegments', 'clearSegments', 'toggleSegmentsList', 'selectOnlyCurrentSegment', 'deselectAllSegments', 'selectAllSegments', 'toggleCurrentSegmentSelected', 'invertSelectedSegments', 'removeSelectedSegments', 'toggleStreamsSelector', 'extractAllStreams', 'showStreamsSelector', 'showIncludeExternalStreamsDialog', 'captureSnapshotAsCoverArt', 'extractCurrentSegmentFramesAsImages', 'extractSelectedSegmentsFramesAsImages', 'convertFormatBatch', 'convertFormatCurrentFile', 'fixInvalidDuration', 'decimate', 'closeBatch', 'concatBatch', 'toggleKeyframeCutMode', 'toggleCaptureFormat', 'toggleStripAudio', 'toggleStripVideo', 'toggleStripSubtitle', 'toggleStripThumbnail', 'toggleStripCurrentFilter', 'toggleStripAll', 'toggleDarkMode', 'setStartTimeOffset', 'toggleWaveformMode', 'toggleShowThumbnails', 'toggleShowKeyframes', 'toggleSettings', 'openSendReportDialog', 'openFilesDialog', 'openDirDialog', 'exportYouTube', 'closeCurrentFile', 'quit', 'selectAllMarkers', 'generateOverviewWaveform', 'selectSegmentsByLabel', 'selectSegmentsByExpr', 'labelSelectedSegments', 'mutateSegmentsByExpr']);
export type KeyboardAction = z.infer<typeof keyboardActionSchema>;

export const keyBindingSchema = z.object({
  keys: z.string(),            // e.g. "ControlLeft+ShiftLeft+KeyZ", joined by '+', KeyboardEvent.code names
  action: keyboardActionSchema,
});
export type KeyBinding = z.infer<typeof keyBindingSchema>;

export const ffmpegHwAccelSchema = z.enum(['none', 'auto', 'vdpau', 'dxva2', 'd3d11va', 'vaapi', 'qsv', 'videotoolbox']);
export const captureFormatSchema = z.enum(['jpeg', 'png', 'webp']);
export const timecodeFormatSchema = z.enum(['timecodeWithDecimalFraction', 'frameCount', 'seconds', 'timecodeWithFramesFraction']);
export const avoidNegativeTsSchema = z.enum(['make_zero', 'auto', 'make_non_negative', 'disabled']);
export const modifierKeySchema = z.enum(['ctrl', 'shift', 'alt', 'meta']);
export const preserveMetadataSchema = z.enum(['default', 'nonglobal', 'none']);
export const waveformModeSchema = z.enum(['big-waveform', 'waveform']);
export const enableImportChaptersSchema = z.enum(['always', 'never', 'ask']);

export const configSchema = z.object({
  version: z.number(),
  lastAppVersion: z.string(),
  captureFormat: captureFormatSchema,
  enableCustomOutDir: z.boolean(),
  recentCustomOutDirs: z.string().array(),
  keyframeCut: z.boolean(),
  autoMerge: z.boolean(),
  autoDeleteMergedSegments: z.boolean(),
  segmentsToChaptersOnly: z.boolean(),
  enableSmartCut: z.boolean(),
  timecodeFormat: timecodeFormatSchema,
  invertCutSegments: z.boolean(),
  autoExportExtraStreams: z.boolean(),
  exportConfirmEnabled: z.boolean(),
  askBeforeClose: z.boolean(),
  enableImportChapters: enableImportChaptersSchema,
  enableAskForFileOpenAction: z.boolean(),
  playbackVolume: z.number(),
  autoSaveProjectFile: z.boolean(),
  wheelSensitivity: z.number(),
  waveformHeight: z.number(),
  language: z.custom<SupportedLanguage>((v) => typeof v === 'string' && Object.hasOwn(langNames, v)).nullable(),
  ffmpegExperimental: z.boolean(),
  preserveChapters: z.boolean(),
  preserveMetadata: preserveMetadataSchema,
  preserveMetadataOnMerge: z.boolean(),
  preserveMovData: z.boolean(),
  movFastStart: z.boolean(),
  avoidNegativeTs: avoidNegativeTsSchema,
  hideNotifications: z.literal('all').or(z.undefined()),
  hideOsNotifications: z.literal('all').or(z.undefined()),
  autoLoadTimecode: z.boolean(),
  segmentsToChapters: z.boolean(),
  simpleMode: z.boolean(),
  /** todo: rename to cutFileTemplate */
  outSegTemplate: z.string().or(z.undefined()),
  /** todo: rename to cutMergedFileTemplate */
  mergedFileTemplate: z.string().or(z.undefined()),
  /** todo: rename to mergedFileTemplate */
  mergedFilesTemplate: z.string().or(z.undefined()),
  keyboardSeekAccFactor: z.number(),
  keyboardNormalSeekSpeed: z.number(),
  keyboardSeekSpeed2: z.number(),
  keyboardSeekSpeed3: z.number(),
  treatInputFileModifiedTimeAsStart: z.boolean(),
  treatOutputFileModifiedTimeAsStart: z.boolean().nullable().or(z.undefined()),
  outFormatLocked: z.string().or(z.undefined()),
  safeOutputFileName: z.boolean(),
  windowBounds: z.object({ x: z.number(), y: z.number(), width: z.number(), height: z.number(), isMaximized: z.boolean().exactOptional() }).or(z.undefined()),
  storeWindowBounds: z.boolean(),
  enableAutoHtml5ify: z.boolean(),
  keyBindings: keyBindingSchema.array(),
  customFfPath: z.string().or(z.undefined()),
  lastDialogDir: z.string().or(z.undefined()),
  storeProjectInWorkingDir: z.boolean(),
  enableOverwriteOutput: z.boolean(),
  mouseWheelZoomModifierKey: modifierKeySchema,
  mouseWheelFrameSeekModifierKey: modifierKeySchema,
  mouseWheelKeyframeSeekModifierKey: modifierKeySchema,
  segmentMouseModifierKey: modifierKeySchema,
  captureFrameMethod: z.enum(['videotag', 'ffmpeg']),
  captureFrameQuality: z.number(),
  captureFrameFileNameFormat: z.enum(['timestamp', 'index']),
  enableNativeHevc: z.boolean(),
  enableUpdateCheck: z.boolean(),
  cleanupChoices: z.object({
    trashTmpFiles: z.boolean(), askForCleanup: z.boolean(), closeFile: z.boolean(), cleanupAfterExport: z.boolean().or(z.undefined()).exactOptional(),
  }),
  allowMultipleInstances: z.boolean(),
  theme: z.enum(['dark', 'light', 'system']),
  videoFit: z.enum(['contain', 'scale-down', 'cover', 'fill', 'none']),
  preferStrongColors: z.boolean(),
  outputFileNameMinZeroPadding: z.number(),
  cutFromAdjustmentFrames: z.number(),
  cutToAdjustmentFrames: z.number(),
  invertTimelineScroll: z.boolean().or(z.undefined()),
  waveformMode: waveformModeSchema.or(z.undefined()),
  thumbnailsEnabled: z.boolean(),
  keyframesEnabled: z.boolean(),
  reducedMotion: z.enum(['always', 'never', 'user']),
  ffmpegHwaccel: ffmpegHwAccelSchema,
});
export type Config = z.infer<typeof configSchema>;

export interface ApiActionRequest { id: number; action: string; args?: unknown[] | undefined }
export type Html5ifyMode = 'fastest' | 'fast-audio-remux' | 'fast-audio' | 'fast' | 'slow' | 'slow-audio' | 'slowest';
export const openFilesActionArgsSchema = z.tuple([z.string().array()]);
```

Rust sketch (invariants noted):

```rust
#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    pub version: f64,                                   // always 2 (stored, not enforced)
    pub last_app_version: String,                       // set by renderer on every launch (WhatsNew)
    pub capture_format: CaptureFormat,                  // jpeg|png|webp
    pub enable_custom_out_dir: bool,
    pub recent_custom_out_dirs: Vec<String>,            // max 5, most recent first; [0] is the active custom dir when enable_custom_out_dir
    pub keyframe_cut: bool,
    pub auto_merge: bool,
    pub auto_delete_merged_segments: bool,
    pub segments_to_chapters_only: bool,
    pub enable_smart_cut: bool,
    pub timecode_format: TimecodeFormat,
    pub invert_cut_segments: bool,
    pub auto_export_extra_streams: bool,
    pub export_confirm_enabled: bool,
    pub ask_before_close: bool,
    pub enable_import_chapters: EnableImportChapters,   // always|never|ask
    pub enable_ask_for_file_open_action: bool,
    pub playback_volume: f64,                           // 0.0..=1.0
    pub auto_save_project_file: bool,
    pub wheel_sensitivity: f64,
    pub waveform_height: f64,
    pub language: Option<SupportedLanguage>,           // None ⇒ system language
    pub ffmpeg_experimental: bool,
    pub preserve_chapters: bool,
    pub preserve_metadata: PreserveMetadata,            // default|nonglobal|none
    pub preserve_metadata_on_merge: bool,
    pub preserve_mov_data: bool,
    pub mov_fast_start: bool,
    pub avoid_negative_ts: AvoidNegativeTs,              // make_zero|auto|make_non_negative|disabled
    pub hide_notifications: Option<()>,                // Some only when value == "all"
    pub hide_os_notifications: Option<()>,             // Some only when value == "all"
    pub auto_load_timecode: bool,
    pub segments_to_chapters: bool,
    pub simple_mode: bool,
    pub out_seg_template: Option<String>,              // a.k.a. cutFileTemplate
    pub merged_file_template: Option<String>,          // a.k.a. cutMergedFileTemplate
    pub merged_files_template: Option<String>,         // a.k.a. mergedFileTemplate (concat)
    pub keyboard_seek_acc_factor: f64,
    pub keyboard_normal_seek_speed: f64,
    pub keyboard_seek_speed2: f64,
    pub keyboard_seek_speed3: f64,
    pub treat_input_file_modified_time_as_start: bool,
    pub treat_output_file_modified_time_as_start: Option<bool>, // None/null ⇒ "Current time" (disabled)
    pub out_format_locked: Option<String>,
    pub safe_output_file_name: bool,
    pub window_bounds: Option<WindowBounds>,
    pub store_window_bounds: bool,
    pub enable_auto_html5ify: bool,
    pub key_bindings: Vec<KeyBinding>,
    pub custom_ff_path: Option<String>,
    pub last_dialog_dir: Option<String>,
    pub store_project_in_working_dir: bool,
    pub enable_overwrite_output: bool,
    pub mouse_wheel_zoom_modifier_key: ModifierKey,
    pub mouse_wheel_frame_seek_modifier_key: ModifierKey,
    pub mouse_wheel_keyframe_seek_modifier_key: ModifierKey,
    pub segment_mouse_modifier_key: ModifierKey,
    pub capture_frame_method: CaptureFrameMethod,       // videotag|ffmpeg
    pub capture_frame_quality: f64,                     // 0..=1
    pub capture_frame_file_name_format: CaptureFrameFileNameFormat, // timestamp|index
    pub enable_native_hevc: bool,
    pub enable_update_check: bool,
    pub cleanup_choices: CleanupChoices,
    pub allow_multiple_instances: bool,
    pub theme: Theme,                                   // dark|light|system
    pub video_fit: VideoFit,                            // contain|scale-down|cover|fill|none
    pub prefer_strong_colors: bool,
    pub output_file_name_min_zero_padding: f64,
    pub cut_from_adjustment_frames: f64,
    pub cut_to_adjustment_frames: f64,
    pub invert_timeline_scroll: Option<bool>,
    pub waveform_mode: Option<WaveformMode>,            // big-waveform|waveform
    pub thumbnails_enabled: bool,
    pub keyframes_enabled: bool,
    pub reduced_motion: ReducedMotion,                  // always|never|user
    pub ffmpeg_hwaccel: FfmpegHwAccel,                  // none|auto|vdpau|dxva2|d3d11va|vaapi|qsv|videotoolbox
}

#[derive(Clone, Debug, PartialEq)]
pub struct CleanupChoices {
    // in configSchema:
    pub trash_tmp_files: bool,              // default true
    pub ask_for_cleanup: bool,              // default true
    pub close_file: bool,                   // default true
    pub cleanup_after_export: Option<bool>, // default None (falsy)
    // NOT in configSchema (so `--settings-json` rejects them) but still written to config.json by the
    // store at runtime (electron-store performs no schema validation) whenever the cleanup dialog is confirmed:
    pub trash_source_file: Option<bool>,    // default None (falsy)
    pub trash_project_file: Option<bool>,   // default None
    pub delete_if_trash_fails: Option<bool>,// default None
}
```

Invariant: `configStore.set(key, undefined)` **deletes** the key (electron-store cannot store `undefined`); reading a deleted/missing key returns the default. `hide_notifications`/`hide_os_notifications` only have two states: absent or `'all'`.

### 3.2 Defaults (verbatim from `configStore.ts`)

```ts
const defaults: Config = {
  version: 2,
  lastAppVersion: app.getVersion(),
  captureFormat: 'jpeg',
  enableCustomOutDir: false,
  recentCustomOutDirs: [],
  keyframeCut: true,
  autoMerge: false,
  autoDeleteMergedSegments: true,
  segmentsToChaptersOnly: false,
  enableSmartCut: false,
  timecodeFormat: 'timecodeWithDecimalFraction',
  invertCutSegments: false,
  autoExportExtraStreams: true,
  exportConfirmEnabled: true,
  askBeforeClose: false,
  enableImportChapters: 'ask',
  enableAskForFileOpenAction: true,
  playbackVolume: 0.3, // so that we don't shock new users with loud volume
  autoSaveProjectFile: true,
  wheelSensitivity: 0.2,
  waveformHeight: 40,
  language: fallbackLng, // 'en'
  ffmpegExperimental: false,
  preserveChapters: true,
  preserveMetadata: 'default',
  preserveMetadataOnMerge: false,
  preserveMovData: false,
  movFastStart: true,
  avoidNegativeTs: 'make_zero',
  hideNotifications: undefined,
  hideOsNotifications: undefined,
  autoLoadTimecode: false,
  segmentsToChapters: false,
  simpleMode: true,
  outSegTemplate: undefined,
  mergedFileTemplate: undefined,
  mergedFilesTemplate: undefined,
  keyboardSeekAccFactor: 1.03,
  keyboardNormalSeekSpeed: 1,
  keyboardSeekSpeed2: 10,
  keyboardSeekSpeed3: 60,
  treatInputFileModifiedTimeAsStart: true,
  treatOutputFileModifiedTimeAsStart: true,
  outFormatLocked: undefined,
  safeOutputFileName: true,
  windowBounds: undefined,
  enableAutoHtml5ify: true,
  keyBindings: defaultKeyBindings,
  customFfPath: undefined,
  lastDialogDir: undefined,
  storeProjectInWorkingDir: true,
  enableOverwriteOutput: true,
  mouseWheelZoomModifierKey: 'ctrl',
  mouseWheelFrameSeekModifierKey: 'alt',
  mouseWheelKeyframeSeekModifierKey: 'shift',
  segmentMouseModifierKey: 'shift',
  captureFrameMethod: 'videotag', // we don't default to ffmpeg because ffmpeg might choose a frame slightly off
  captureFrameQuality: 0.95,
  captureFrameFileNameFormat: 'timestamp',
  enableNativeHevc: true,
  enableUpdateCheck: true,
  cleanupChoices: {
    trashTmpFiles: true, askForCleanup: true, closeFile: true, cleanupAfterExport: false,
  },
  allowMultipleInstances: false,
  theme: 'dark',
  videoFit: 'contain',
  preferStrongColors: false,
  outputFileNameMinZeroPadding: 1,
  cutFromAdjustmentFrames: 0,
  cutToAdjustmentFrames: 0,
  invertTimelineScroll: undefined,
  storeWindowBounds: true,
  waveformMode: undefined,
  thumbnailsEnabled: false,
  keyframesEnabled: true,
  reducedMotion: 'user',
  ffmpegHwaccel: 'none',
};
```

(`defaultKeyBindings` is reproduced in §9.1.)

### 3.3 Persistence location per OS

`electron-store` default: `<userData>/config.json`, JSON, pretty-printed, written atomically on every `set`. `userData` = `app.getPath('userData')` ([INFERENCE] the app name `LosslessCut` determines the folder name):

| OS | config path | log file |
|---|---|---|
| Windows | `%APPDATA%\LosslessCut\config.json` | same folder, `app.log` |
| Windows (MS Store / MSIX) | `C:\Users\<user>\AppData\Local\Packages\57275mifi.no.LosslessCut_eg8x93dt4dxje\LocalCache\Roaming\LosslessCut\config.json` (virtualized; the app sees `%APPDATA%\LosslessCut`) | same |
| Windows portable | If a `config.json` exists **next to the executable** (`PORTABLE_EXECUTABLE_DIR` env or `dirname(app.getPath('exe'))`), that directory is the store dir. Not for Store builds. | `userData` |
| macOS | `~/Library/Application Support/LosslessCut/config.json` | same |
| macOS (App Store) | `~/Library/Containers/no.mifi.losslesscut/Data/Library/Application Support/LosslessCut/config.json` | same |
| Linux | `$XDG_CONFIG_HOME/LosslessCut/config.json` or `~/.config/LosslessCut/config.json` | same |

`--config-dir <dir>` overrides the store directory on every platform (file still named `config.json`).

`devirtualizePath(path)` (Windows Store only, used for Help → Configuration file / Log file so Explorer/Notepad can open them): if `process.windowsStore && LOCALAPPDATA` and `relative(appData, path)` is a non-escaping relative path → `LOCALAPPDATA/Packages/57275mifi.no.LosslessCut_eg8x93dt4dxje/LocalCache/Roaming/<relative>` if that exists, else the original path.

### 3.4 Store API and init (`configStore.ts`)

```rust
trait ConfigStore {
    fn get<K: ConfigKey>(&self, key: K) -> K::Value;            // default when missing
    fn set<K: ConfigKey>(&mut self, key: K, val: K::Value);     // val === undefined ⇒ delete
    fn onDidChange<K: ConfigKey>(&self, key: K, cb: impl Fn(K::Value)); // fires with the new value (undefined when deleted)
    fn reset(&mut self, key: ConfigKey);                         // set(key, defaults[key])
    fn path(&self) -> PathBuf;                                   // actual config.json path
    async fn init(custom_config_dir: Option<PathBuf>);
}
```

`init`:
1. `customStoragePath = customConfigDir ?? lookForNeighbourConfigFile()` (Windows portable rule above).
2. `tryCreateStore`: up to 5 attempts of `new Store({ defaults, cwd? })`, 2 s pause between attempts (log `'Failed to create config store, retrying'`); after 5 failures throws `Error('Timed out while creating config store')` ([INFERENCE: electron-store without `clearInvalidConfig`] it throws when the existing file is not valid JSON).
3. Migrations (each logs `Migrating …`, all still present in 3.70.3):
   - `enableTransferTimestamps` (legacy key) → delete; `treatOutputFileModifiedTimeAsStart = value ? true : undefined`.
   - `darkMode` → delete; `theme = darkMode ? 'dark' : 'light'`.
   - `cleanupChoices.closeFile == null` → set `closeFile: true`.
   - `customOutDir` → delete; `recentCustomOutDirs = [customOutDir]`, `enableCustomOutDir = true`.
   - Old key-binding format: if any binding has a key `ctrl` (case-insensitive) → backup the config to `config.json.backup-v<appVersion>-1-<Date.now()>` then convert each binding's keys with the map below (`plus`→`shift,=`, `command`→`meta`, `option`→`alt`, `return`→`enter`, `escape`→`esc` first), join with `+`, set `keyBindings`, `version = 2`, log `Migrated config to version 2`. A binding that fails conversion is kept unchanged and logged.
     Old→new map: `esc→Escape, 1..9,0→Digit1..Digit9,Digit0, -→Minus, =→Equal, backspace→Backspace, tab→Tab, q..p→KeyQ..KeyP, [→BracketLeft, ]→BracketRight, enter→Enter, a..l→KeyA..KeyL, ;→Semicolon, '→Quote, `→Backquote, \→Backslash, z..m→KeyZ..KeyM, ,→Comma, .→Period, /→Slash, *→NumpadMultiply, space→Space, capslock→CapsLock, f1..f12→F1..F12 (after `pause`), pause→Pause, f13..f24→F13..F24, (→NumpadParenLeft, )→NumpadParenRight, help→Help, numlock→NumLock, home→Home, up→ArrowUp, pageup→PageUp, left→ArrowLeft, right→ArrowRight, end→End, down→ArrowDown, pagedown→PageDown, ins→Insert, del→Delete, ctrl→ControlLeft, shift→ShiftLeft, alt→AltLeft, meta→MetaLeft`. Keys are compared lower-cased.

### 3.5 `--settings-json` merging

```ts
const settingsJsonSchema = z.string().transform((str, ctx) => { try { return JSON5.parse(str); } catch (err) { ctx.addIssue({ code:'custom', message: err.message }); return z.NEVER; } }).pipe(configSchema.partial().strict());
export const parseSettingsJson = (settingsJson: string) => settingsJsonSchema.safeParse(settingsJson);
```

- JSON or JSON5 string. Must be an object; **every key must be a known config key with a valid value** (`.strict()` rejects unknown keys; `.partial()` allows any subset). Note `version`/`lastAppVersion` are accepted too.
- On success: `for (key, value) in data: configStore.set(key, value)` — i.e. **persisted permanently into config.json** (not a session override), each key written separately. On failure: nothing is applied; log `Invalid --settings-json, ignoring it` + `z.prettifyError(error)`.
- Order inside `init`: applied after the single-instance check, after `filesToOpen` is computed, before the HTTP server and window are created.

### 3.6 Renderer settings state (`useUserSettingsRoot`)

- Each config key is one `useState` initialized lazily from the store (`configStore.get`); non-primitive values are deep-cloned via JSON (electron remote proxy performance).
- Every state change is persisted with `safeSetConfig` → `configStore.set(key, value)`; the very first render (mount) is skipped (`firstUpdateRef`) so React does not write all defaults on start. Errors → `errorToast(t('Unable to save your preferences. Try to disable any anti-virus'))`.
- `keyBindings` is special: `resetKeyBindings()` = `configStore.reset('keyBindings')` then re-read.
- Derived values: `customOutDir = enableCustomOutDir ? recentCustomOutDirs[0] : undefined`; `setCustomOutDir(dir)`: if `dir` → `recentCustomOutDirs = [dir, ...others≠dir].slice(0,5)`, `enableCustomOutDir = true`; else `enableCustomOutDir = false`.
- `darkMode = resolveDarkMode(theme, systemDarkMode)` where `systemDarkMode` tracks `matchMedia('(prefers-color-scheme: dark)')` (main sets `nativeTheme.themeSource = theme`, so `system` follows the OS); `toggleDarkMode()` → `theme = currentlyDark ? 'light' : 'dark'`.
- `prefersReducedMotion = reducedMotion !== 'user' ? reducedMotion === 'always' : systemPreferences.getAnimationSettings().prefersReducedMotion` (system value read once at startup; broadcast on an emitter so sweetalert/toasts re-init without animation classes).
- `springAnimation = prefersReducedMotion ? {duration: 0} : {type:'spring', damping: 50, stiffness: 700}`.
- The settings object is also attached to error reports (§11.4) **minus `keyBindings`**, plus `ffmpegVersion` from the startup check.
- Toggles with toasts (in `App.tsx`): `toggleSimpleMode` → `Advanced view has been enabled. You will now also see non-essential buttons and functions` / `Advanced view disabled. You will now see only the most essential buttons and functions`; `toggleExportConfirmEnabled` → `Export options will be shown before exporting.` / `Export options will not be shown before exporting.`; `toggleSafeOutputFileName` (turning **off**) → info toast `Output file name will not be sanitized, and any special characters will be preserved. This may cause the export to fail and can cause other funny issues. Use at your own risk!`; `toggleKeyframeCut(showMessage)` → `Keyframe cut enabled` + `Will now cut at the nearest keyframe before the desired start cutpoint. This is recommended for most files.` / `Keyframe cut disabled` + `Will now cut at the exact position, but may leave an empty portion at the beginning of the file. You may have to set the cutpoint a few frames before the next keyframe to achieve a precise cut` (timer 7000); `toggleWaveformMode` (from undefined) → `Mini-waveform has been enabled. Click again to enable full-screen waveform`; `toggleShowKeyframes` (turning on while zoomed out) → `Key frames will show on the timeline. You need to zoom in to view them`; `toggleCaptureFormat` cycles jpeg→png→webp→jpeg.
- `effectiveExportMode` = `segmentsToChaptersOnly ? 'segments_to_chapters' : autoMerge && autoDeleteMergedSegments ? 'merge' : autoMerge ? 'merge+separate' : 'separate'`.
- `maxLabelLength = safeOutputFileName ? 100 : 500`.

---

## 4. Settings dialog (`components/Settings.tsx`)

A Radix dialog (`Dialog.Root open={settingsVisible}`), width `60em`, title `Settings`, description `Hover mouse over buttons in the main interface to see which function they have`, close button top-right. Opened by: menu File → Settings (⌘/Ctrl+,), the gear button in the top bar, action `toggleSettings`. It is a two-column `<table>` (`Setting` | `Current setting`, second column `max-width: 15em`), rows animated. "Advanced" rows are shown only when `showAdvancedSettings` is on; `showAdvancedSettings` state initialises to `!simpleMode` (i.e. the simple/advanced view toggle in the main UI drives it at mount, but it can be flipped independently inside the dialog).

Rows in order (`A` = advanced only):

| # | Setting label (key) | Control | Values / behaviour | Used by |
|---|---|---|---|---|
| 1 | `App language` (literal, not translated) | `<select>` | `''` = `System language`; then `langNames` (§12) | `language` |
| 2 | `Show advanced settings` (+ `Advanced settings are currently not visible.` when off) | Switch | toggles `showAdvancedSettings` (dialog-local) | — |
| 3 | `Show export options screen before exporting?` + `This gives you an overview of the export and allows you to customise more parameters before exporting, like changing the output file name.` | Switch | `toggleExportConfirmEnabled` (with toast) | `exportConfirmEnabled` |
| 4 A | `Auto save project file?` | Switch | | `autoSaveProjectFile` |
| 5 A | `Store project file (.llc) in the working directory or next to loaded media file?` | Button (disabled if `!autoSaveProjectFile`): `Store in working directory` 📁 / `Store next to media file` 📄 | `toggleStoreProjectInWorkingDir`: computes the new save path, and if a file is loaded first calls `ensureAccessToSourceDir(path)` (MAS permission prompt; cancel ⇒ no change) | `storeProjectInWorkingDir` |
| 6 A, !MAS | `Custom FFmpeg directory (experimental)` + `This allows you to specify custom FFmpeg and FFprobe binaries to use. Make sure the "ffmpeg" and "ffprobe" executables exist in the same directory, and then select the directory.` | truncated path + button `Using external ffmpeg` / `Using built-in ffmpeg` (opens `askForFfPath`); when set, a `Clear` (×) button | `customFfPath` |
| 7 A, !Store build | `Check for updates on startup?` | Switch | | `enableUpdateCheck` |
| 8 A | `Allow multiple instances of LosslessCut to run concurrently? (experimental)` | Switch | | `allowMultipleInstances` |
| — | header `Options affecting exported files` | | | |
| 9 | `Choose cutting mode: Remove or keep selected segments from video when exporting?` + `Remove`/`Keep` explanation (`The video inside segments will be discarded, while the video surrounding them will be kept.` / `The video inside segments will be kept, while the video outside will be discarded.`) | Button `Keep` / `Remove` (yin-yang icon, danger color when Remove) | `invertCutSegments` |
| 10 | `Working directory` + `This is where working files and exported files are stored.` | truncated path + `OutDirSelector` button `Custom working directory`… / `Same directory as input file`… | §4.1 | `recentCustomOutDirs`, `enableCustomOutDir` |
| 11 A | `Set file modification date/time of output files to:` | select: `Current time` (null) / `Source file's time plus segment start cut time` (true) / `Source file's time minus segment end cut time` (false) | | `treatOutputFileModifiedTimeAsStart` |
| 12 A | `Treat source file modification date/time as:` | select (disabled when #11 is `Current time`): `Start of video` (true) / `End of video` (false) | | `treatInputFileModifiedTimeAsStart` |
| 13 | `Keyframe cut mode` + explanation: `Keyframe cut`: `Cut at the preceding keyframe (not accurate time.) Equiv to`: `ffmpeg -ss N -i input.mp4` / `Normal cut`: `Accurate time but could leave an empty portion at the beginning of the video. Equiv to`: `ffmpeg -i input -ss N` | Switch | `toggleKeyframeCut()` (no toast here) | `keyframeCut` |
| 14 | `Cleanup files after export?` | Button `Change preferences` → cleanup dialog (§7.9) | | `cleanupChoices` |
| 15 A | `Extract unprocessable tracks to separate files or discard them?` + `(data tracks such as GoPro GPS, telemetry etc. are not copied over by default because ffmpeg cannot cut them, thus they will cause the media duration to stay the same after cutting video/audio)` | Button `Extract` / `Discard` | | `autoExportExtraStreams` |
| — | header `Snapshots and frame extraction` | | | |
| 16 | `Snapshot capture format` | button `JPEG`/`PNG`/`WEBP` (cycles) | | `captureFormat` |
| 17 A | `Snapshot capture method` + `FFmpeg capture method might sometimes capture more correct colors, but the captured snapshot might be off by one or more frames, relative to the preview.` | Button `HTML video tag` / `FFmpeg` | | `captureFrameMethod` |
| 18 | `Snapshot capture quality` | range 1..1000 → `quality = clamp(v/1000, 0, 1)`; label `NN%` | | `captureFrameQuality` |
| 19 A | `File names of extracted video frames` + `Note that this only applies when extracting multiple frames. When "Frame number" is selected, frame numbers are relative to the start of the segment (starting from 1).` | Button `Frame timestamp` 🕐 / `Frame number` # | | `captureFrameFileNameFormat` |
| — | header `Keyboard, mouse and input` | | | |
| 20 | `Keyboard & mouse shortcuts` | Button → shortcuts dialog (§9.4) | | |
| 21 | `Segment manipulation mouse modifier key` | select of modifier names | | `segmentMouseModifierKey` |
| 22 | `Mouse wheel zoom modifier key` | select | | `mouseWheelZoomModifierKey` |
| 23 | `Mouse wheel frame seek modifier key` | select | | `mouseWheelFrameSeekModifierKey` |
| 24 | `Mouse wheel keyframe seek modifier key` | select | | `mouseWheelKeyframeSeekModifierKey` |
| 25 | `Timeline trackpad/wheel sensitivity` | Button `Change value` → tuner (0..4, 4 decimals, default 0.2) | | `wheelSensitivity` |
| 26 | `Timeline keyboard seek interval` | tuner (0..120, default 1) | | `keyboardNormalSeekSpeed` |
| 27 | `Timeline keyboard seek interval (longer)` | tuner (0..600, default 10) | | `keyboardSeekSpeed2` |
| 28 | `Timeline keyboard seek interval (longest)` | tuner (0..3600, default 60) | | `keyboardSeekSpeed3` |
| 29 | `Timeline keyboard seek acceleration` | tuner (1..2, default 1.03) | | `keyboardSeekAccFactor` |
| 30 | `Invert timeline trackpad/wheel direction?` | Switch (`checked = invertTimelineScroll ?? false`) | | `invertTimelineScroll` |
| — | header `User interface` | | | |
| 31 A | `Remember window size and position` | Switch | | `storeWindowBounds` |
| 32 A | `Waveform height` | tuner (20..1000, 0 decimals, default 40); opening it also sets `waveformMode = 'waveform'` | | `waveformHeight` |
| 33 A | `Auto load timecode from file as an offset in the timeline?` | Switch | | `autoLoadTimecode` |
| 34 A | `Try to automatically convert to supported format when opening unsupported file?` | Switch | | `enableAutoHtml5ify` |
| 35 | `Theme` | select `System default` / `Dark` / `Light` | | `theme` |
| 36 A | `Video preview scaling` | select `Fit to window` (contain) / `Fit to window, but don't enlarge` (scale-down) / `Fill window (crop)` (cover) / `Stretch to window` (fill) / `Original size` (none) | | `videoFit` |
| 37 | `Prefer strong colors` | Switch | segment colors desaturated 0.2 instead of 0.6 | `preferStrongColors` |
| 38 | `Reduce motion in user interface` | select `System default` (user) / `Yes` (always) / `No` (never) | | `reducedMotion` |
| 39 | `In timecode show` | Button cycling `Millisecond fractions` → `Frame fractions` → `Frame counts` → `Total seconds` → … | | `timecodeFormat` |
| — | header `Prompts and dialogs` | | | |
| 40 | `Show notifications` | Switch (`checked = !hideOsNotifications`); off ⇒ `'all'` | OS notifications | `hideOsNotifications` |
| 41 | `Show informational in-app notifications` | Switch (`checked = !hideNotifications`); off ⇒ `'all'` | toasts via `showNotification` (NOT `errorToast`) | `hideNotifications` |
| 42 | `Ask for confirmation when closing app or file?` | Switch | | `askBeforeClose` |
| 43 A | `Ask about what to do when opening a new file when another file is already already open?` | Switch | | `enableAskForFileOpenAction` |
| 44 A | `Import chapters to segments when opening file` | select `Always` / `Ask` / `Never` | | `enableImportChapters` |
| — A | header `Other` | | | |
| 45 A | `Enable HEVC / H265 hardware decoding (you may need to turn this off if you have problems with HEVC files)` | Switch | | `enableNativeHevc` |
| 46 A | `Enable FFmpeg `-hwaccel auto` flag. This can improve performance segment auto detection and FFmpeg-assisted playback speed.` | Switch (`checked = ffmpegHwaccel === 'auto'`; on ⇒ `'auto'`, off ⇒ `'none'`) | | `ffmpegHwaccel` |

Modifier key display names: `ctrl`→`Ctrl`, `shift`→`Shift`, `alt`→`Alt`, `meta`→`⌘ Cmd` (mac) / `⊞ Win` (Windows) / `Meta` (Linux).

Value tuner dialog (`ValueTuner`, rendered in place of Settings when `tunerVisible != null`): title, value with `decimals`, a `Precise` switch that narrows the slider range to ±1 % of the full range around the current value, a range slider 0..1000 mapping to `min + (v/1000)*(max-min)` clamped, buttons `Default` (reset to default and zoom) and `Done` (primary).

### 4.1 Working directory selector (`OutDirSelector`)

Dialog title `Working directory`, description `This is where working files and exported files are stored.`, a `<select>`:
- `Choose directory…` (magic value) → `askForOutDir(currentOutDir)`; a chosen dir ⇒ `setCustomOutDir(dir)`.
- current custom dir (if any), `Same directory as input file` (value `''` ⇒ `setCustomOutDir(undefined)` after `ensureWritableOutDir`), then the remaining recent dirs (choosing one first runs `ensureWritableOutDir({inputPath, outDir})`, then `setCustomOutDir`).
- Buttons: `Clear recents` (empties `recentCustomOutDirs`), `Done` (primary), close button.
- The top-bar button shows `Working dir set` / `Working dir unset`; dropping a single directory onto it sets it as the working dir.

---

## 5. Native application menu and context menus

Built by `menu.ts` and (re)applied with `Menu.setApplicationMenu` whenever the language changes, the update check finds a new version, or the window is created. Labels are translated with the **main-process** i18next instance; `&` in labels is escaped as `&&`. Items marked "→ `channel`" send that IPC channel to the renderer, where it is handled exactly like the keyboard action of the same name (§7.15).

Top-level menus in order:

1. **macOS only**: `{role: 'appMenu'}` (standard app menu: About LosslessCut, Services, Hide, Quit…).
2. **File** (`File`)
   - `Open` — accelerator `CmdOrCtrl+O` → `openFilesDialog`
   - `Open folder` → `openDirDialog`
   - `Open URL` → `promptDownloadMediaUrl`
   - separator
   - `Close` — `CmdOrCtrl+W` → `closeCurrentFile`
   - `Close batch` → `closeBatch`
   - separator
   - `Import project (LLC)...` → `importEdlFile('llc')`
   - `Export project (LLC)...` → `exportEdlFile('llc')`
   - `Import project` ▸
     - `Times in seconds (CSV)` → `importEdlFile('csv')`
     - `Frame numbers (CSV)` → `importEdlFile('csv-frames')`
     - `Cutlist` → `importEdlFile('cutlist')`
     - `EDL` → `importEdlFile('edl')`
     - `Text chapters / YouTube` → `importEdlFile('youtube')`
     - `DaVinci Resolve / Final Cut Pro XML` → `importEdlFile('xmeml')`
     - `Final Cut Pro FCPX / FCPXML` → `importEdlFile('fcpxml')`
     - `CUE sheet file` → `importEdlFile('cue')`
     - `PotPlayer Bookmarks (.pbf)` → `importEdlFile('pbf')`
     - `Subtitles (SRT)` → `importEdlFile('srt')`
     - `DV Analyzer Summary.txt` → `importEdlFile('dv-analyzer-summary-txt')`
     - `OpenTimelineIO` → `importEdlFile('otio')`
   - `Export project` ▸
     - `Times in seconds (CSV)` → `exportEdlFile('csv')`
     - `Timestamps (CSV)` → `exportEdlFile('csv-human')`
     - `Frame numbers (CSV)` → `exportEdlFile('csv-frames')`
     - `Timestamps (TSV/TXT)` → `exportEdlFile('tsv-human')`
     - `Subtitles (SRT)` → `exportEdlFile('srt')`
     - `Start times as YouTube Chapters` → `exportYouTube`
   - separator
   - `Convert to supported format` → `html5ify`
   - `Fix incorrect duration` → `fixInvalidDuration`
   - `Decimate video` → `decimate`
   - separator, separator (two in a row in the source)
   - `Settings` — `CmdOrCtrl+,` → `toggleSettings`
   - **non-macOS only**: separator, `Exit` — `Ctrl+Q` → `app.quit()` directly (no confirmation).
3. **Edit** (`Edit`): `Undo` (role undo), `Redo` (role redo), separator, `Cut`, `Copy`, `Paste`, `Select All` (standard roles; these target focused inputs — the segment undo/redo is only reachable by keyboard, see `docs/troubleshooting.md`), separator, `Tracks` ▸ `Extract all tracks` → `extractAllStreams`; `Edit tracks / metadata tags` → `showStreamsSelector`.
4. **Segments** (`Segments`): `Create num segments` → `createNumSegments`; `Create fixed duration segments` → `createFixedDurationSegments`; `Create byte sized segments` → `createFixedByteSizedSegments`; `Create random segments` → `createRandomSegments`; `Create segments from keyframes` → `createSegmentsFromKeyframes`; separator; `Reorder segments by start time` → `reorderSegsByStartTime`; `Shuffle segments order` → `shuffleSegments`; separator; `Combine overlapping segments` → `combineOverlappingSegments`; `Combine selected segments` → `combineSelectedSegments`; `Split segment at cursor` → `splitCurrentSegment`; `Invert all segments on timeline` → `invertAllSegments`; `Fill gaps between segments` → `fillSegmentsGaps`; separator; `Shift all segments on timeline` → `shiftAllSegmentTimes`; `Align segment times to keyframes` → `alignSegmentTimesToKeyframes`; separator; `Clear all segments` → `clearSegments`.
5. **View** (`View`): Windows only `Minimize` (role minimize), `Maximize` (role zoom); `Toggle Full Screen` (role togglefullscreen, OS default accelerator); `Reset font size` (role resetZoom); `Increase font size` (role zoomIn); a hidden second `zoomIn` with accelerator `CommandOrControl+=` (for layouts needing Shift for `+`); `Decrease font size` (role zoomOut). These zoom the whole web view.
6. **macOS only**: `{role: 'windowMenu', label: 'Window'}` (Windows/Linux get no Window menu because its Ctrl+W would clash with File → Close).
7. **Tools** (`Tools`): `Merge/concatenate files` → `concatBatch`; `Set custom start offset/timecode` → `setStartTimeOffset`; `Detect black scenes` → `detectBlackScenes`; `Detect silent scenes` → `detectSilentScenes`; `Detect scene changes` → `detectSceneChanges`; `Read all keyframes` → `readAllKeyframes`; `Last ffmpeg commands` → `toggleLastCommands`; separator; `Toggle Developer Tools` (role toggleDevTools).
8. **Help** (`Help`, role help): `How to use` → openExternal(`https://losslesscut.app/go/usage`); `FAQ` → `/go/faq`; `Troubleshooting` → `/go/troubleshooting`; `Keyboard & mouse shortcuts` → `toggleKeyboardShortcuts`; `Learn More` → `https://losslesscut.app/`; separator; `Report an error` → `openSendReportDialog`; `Feature request` → `/go/feature-request`; **non-store builds only** `Donate ❤️` → `/go/thanks`; separator; `Configuration file` → `shell.showItemInFolder(devirtualizePath(configStore.getConfigPath()))`; `Log file` → `shell.openPath(devirtualizePath(logFilePath))`; separator; `Source code` → `https://github.com/mifi/lossless-cut`; `Licenses` → `/go/licenses`; **non-macOS only** `About LosslessCut` (role about).
9. **Non-store builds, only when an update was found**: top-level `New version!` ▸ `Download {{version}}` → `getReleaseUrl(version)` = `https://github.com/mifi/lossless-cut/releases/tag/v<version>`.

Menu accelerators vs. the renderer's key handling ([INFERENCE] from Electron's `WebContents::HandleKeyboardEvent` and the behaviour documented in `docs/troubleshooting.md`): the page receives every keydown **first**; a menu accelerator/role fires only if the page did not call `preventDefault()`. `useKeyboard` prevents the default only when a binding matched with focus on `document.body`. Consequences: ⌘/Ctrl+O, ⌘/Ctrl+W, ⌘/Ctrl+, and (non-mac) Ctrl+Q have no page binding, so they always reach the menu; ⌘/Ctrl+Z / ⌘/Ctrl+Shift+Z with focus on the body are consumed by the page (segment undo/redo) and never reach Edit → Undo/Redo, while inside a text input they perform the native edit (and the menu's Undo/Redo items do nothing for segments — the documented "Undo/redo doesn't work through the top menu" quirk).

Context menus (`contextMenu.ts`), on `webContents 'context-menu'`:
- `props.isEditable` → menu `undo`, `redo`, separator, `cut`, `copy`, `paste`, separator, `selectAll`.
- else if `selectionText.trim() !== ''` → `copy`, separator, `selectAll`.
- else nothing.
Renderer-native popup menus (via `@electron/remote` `Menu.buildFromTemplate(...).popup({window})`) are used for: batch file rows (`Remove`), segment list rows, tracks list (see the Segments/Streams specs). Only the batch one is in scope here.

About panel (`app.setAboutPanelOptions`, refreshed on language change): `applicationName: 'LosslessCut'`, `copyright: '<githubUrl or homepageUrl>\n\nCopyright © 2016-2026 Mikael Finstad ❤️ 🇳🇴'` (`homepageUrl` for store builds), `version: ''`, and `applicationVersion`: Linux → app version; store build → `{{appStoreType}} edition, based on GitHub v{{appVersion}}` with `appStoreType` = `'Microsoft Store'` (windowsStore) or `'App Store'`; otherwise unset.

---

## 6. HTTP API (`--http-api`)

Enabled by `--http-api` (optionally `--http-api <port>`; default `8080`). Started in `init()` **before** the window is created; `server.listen(port, '127.0.0.1')` (IPv4 forced). `startHttpServer` rejects on the first `error` event (e.g. `EADDRINUSE`) → caught by `init`'s catch → logged `Failed to initialize`, **no window is created**. Later server errors are logged `http server error`. Log line on start: `HTTP API listening on http://127.0.0.1:<port>/` (and `HTTP API listening on port <port>` from init).

Middleware, in order:
1. morgan access log to the app log: `:remote-addr :method :url HTTP/:http-version :status - :response-time ms`.
2. Browser/CSRF guard on **every** route (incl. `GET /`):
   ```ts
   export function isRequestAllowed({ host, origin, port }: { host: string|undefined, origin: string|undefined, port: number }) {
     if ((origin != null) || (host == null)) return false;
     const allowedHosts = ['127.0.0.1', 'localhost', '[::1]'];
     const hostLower = host.toLowerCase();
     // a browser omits the port from `Host` when it's the default port for the scheme
     return allowedHosts.some((allowedHost) => hostLower === `${allowedHost}:${port}` || (port === 80 && hostLower === allowedHost));
   }
   ```
   Rejected ⇒ `403` body `Forbidden: the HTTP API can only be called by programs running on this computer, not from a web browser.` and a warn log `Rejecting HTTP API request {host, origin}`. No CORS headers are ever sent (browsers can't use it anyway).

Routes:
- `GET /` → `200` text `See https://losslesscut.app/`.
- `POST /api/action/:action` (body parsed by `express.json()`; malformed JSON ⇒ 400 from express):
  ```ts
  const action = req.params.action; const parameters = req.body;
  await onKeyboardAction(action, [parameters]);   // = sendApiAction(action, [body])
  res.end();                                      // 200, empty body
  ```
  `sendApiAction` allocates `id` (incrementing counter), sends `apiAction {id, action, args:[body]}` to the renderer and **waits** for `apiActionResponse {id}`. The renderer runs the action to completion (for async actions) and always answers in `finally`; unknown actions throw `Action not found: <action>` inside the renderer, are logged there, and the request still ends with 200. If the renderer throws synchronously or the action rejects, nothing is reported to the HTTP client (no error status). If the action never resolves (e.g. a dialog waiting for the user) the request hangs. If `mainWindow` is null the send throws, is caught and logged, and the request ends with 200.
  Body conventions: `openFiles` → JSON array of paths `["/path/a.mp4"]` (validated with `z.tuple([z.string().array()])`); `goToTimecodeDirect` → `{"time":"09:11"}` (validated with `z.tuple([z.object({ time: z.string() })])`, then `parseTimecode` — invalid input violates an invariant and throws); `importEdlFile`/`exportEdlFile` → a JSON string with the type (`"csv"`, `"llc"`, …; anything else → `readEdlFile` throws `Invalid EDL type`, export silently does nothing); `promptDownloadMediaUrl` → first positional string is ignored by the renderer (the URL is always prompted for). Any other action ignores the body. A `null` body (e.g. `curl -X POST` without JSON) makes `args` `[null]` and the action is called with one `null` argument (harmless for actions that take no args).
- `POST /api/await-event/:eventName` (any body): registers a listener on the main-side `appEvent` emitter (fed by the renderer's `ipcRenderer.send('appEvent', …)`), resolves with the first matching event; if the client disconnects first, the waiter is aborted (`await-event aborted` log) and never resolves. Response JSON:
  - `export-start` → `{"eventName":"export-start","path":"<source file path>"}`
  - `export-complete` → `{"eventName":"export-complete","paths":["…"]}` on success; `{"eventName":"export-complete"}` (no `paths`) on failure or when the export was aborted.
  - Emission points (in `onExportConfirm`): `export-start` is emitted first thing after the `filePath` invariant; `export-complete` with paths after the finished dialog is opened; `export-complete` without paths in the `catch`. Quirk: the early returns for `numStreamsToCopy === 0` (`No tracks selected for export`) and `haveInvalidSegs` (`Start time must be before end time`) happen **after** `export-start` and never emit `export-complete`, so an `await-event/export-complete` caller hangs until the next export.

Documented usage (`docs/api.md`): `curl -X POST http://localhost:8080/api/action/export`; `curl -X POST http://localhost:8080/api/action/goToTimecodeDirect --json '{"time": "09:11"}'`; `curl -X POST http://localhost:8080/api/action/openFiles --json '["/path/to/file.mp4"]'`; batch loop: open each `.llc` with `LosslessCut $PROJECT; sleep 5`, then `POST /api/action/export`, `POST /api/action/closeCurrentFile`. Note that by default `export` first opens the export-options dialog (so the POST returns immediately); disable with `--settings-json '{exportConfirmEnabled:false}'` or send `export` twice.

---

## 7. Project lifecycle and the root state machine (`App.tsx`)

### 7.1 FFmpeg startup check

`runStartupCheck({customFfPath, onError})` → `runFfmpegStartupCheck()`:
1. `checkFfExists('ffmpeg')`, `checkFfExists('ffprobe')` = `fs.access(getFfPath(cmd))` (throws `ENOENT` if missing).
2. `ffmpeg -f lavfi -i nullsrc=s=256x256:d=1 -f null -` (non-zero exit throws).
3. `ffprobe -v 0 -of json -show_program_version` → parse `{ program_version: { version: string, copyright?, compiler_ident?, configuration? } }`.

Paths: `getFfPath(cmd)`: `customFfPath/<cmd[.exe]>` if set; packaged → `<resourcesPath>/<cmd[.exe]>`; dev → `ffmpeg/<platform>-<arch>/[lib/]<cmd>`. When ffmpeg runs on Linux without custom path, `LD_LIBRARY_PATH=<resourcesPath>` is set in its env. Error mapping:
- `ENOENT` (non-MAS) → error dialog title `Fatal: FFmpeg executable not found`, message `Make sure that the FFmpeg executable exists:` `\n\n` `<ffmpeg path>` + (customFfPath set ? `\n\nYou have configured a custom FFmpeg directory. You may change or reset it in Settings.` : ``).
- `EPERM`/`EACCES`/`ENOENT` otherwise (non-MAS) → title `Fatal: FFmpeg not accessible`, message `Error code: {{errorCode}}. This could mean that anti-virus or something else is blocking the execution of FFmpeg. Make sure the following file exists and is executable:` `\n\n<path>\n\n` `Read more: {{url}}` with url `https://github.com/mifi/lossless-cut/issues/1114`.
- anything else (incl. MAS) → report dialog with message `FFmpeg is non-functional` and the error.
- Success → `ffmpegInfo` (version shown in error reports). The dialog is the generic `ErrorDialog` (§7.12).

ffprobe used when opening a file (`readFileFfprobeMeta`): args, in order,
`['-of','json','-show_chapters','-show_format','-show_entries','stream','-i',<filePath>,'-hide_banner']`, 30 s timeout (10 s in dev) after which the process is killed. stdout is UTF-8 decoded and `JSON.parse`d (failure → `Error('ffprobe returned malformed data')`). Result type:

```rust
struct FileFfprobeMeta { format: FFprobeFormat, streams: Vec<FFprobeStream /* + guessed_type: Option<"dji-gps-srt"> */>, chapters: Vec<FFprobeChapter> }
```
If ffprobe exits non-zero with a numeric exit code and no `code` → `UnsupportedFileError('Unsupported file')` (shown as `Unsupported file` in the error dialog). Stream `guessedType` is `'dji-gps-srt'` when the file path matches `/DJI_[^/\\]+SRT$/`.

### 7.2 Root state (per file / per launch)

```rust
struct AppState {
    // per project (reset by resetState())
    ffmpeg_command_log: Vec<{ command: String, time: DateTime }>,  // per launch actually (not reset)
    rotation: i32,                       // 360 = unmodified; else 0/90/180/270 (cycles r+90 % 450)
    progress: Option<f64>,               // 0..1
    start_time_offset: f64,              // seconds added to displayed/seek times (autoLoadTimecode, setStartTimeOffset, makeCursorTimeZero)
    file_path: Option<PathBuf>,          // the media file (or html5 "loaded" file never; always the source)
    opened_project_path: Option<PathBuf>,// the .llc the media was opened from, if any
    file_duration: Option<f64>,          // from <video> durationchange
    external_files_meta: FilesMeta,      // extra track source files
    params_by_file: ParamsByFile,
    detected_fps: Option<f64>,
    main_file_meta: Option<{ ffprobe_meta: FileFfprobeMeta, stats: FileStats }>,
    streams_selector_shown: bool, concat_dialog_open: bool, export_confirm_open: bool,
    zoom_unrounded: f64,                 // zoom = floor(zoom_unrounded), 1..=2^14
    shortest_flag: bool, zoom_window_start_time: f64,
    active_video_stream_index: Option<u32>, active_audio_stream_indexes: Set<u32>, active_subtitle_stream_index: Option<u32>,
    hide_compat_player: bool, using_dummy_video: bool, preview_file_path: Option<PathBuf>,
    cache_buster: u32,                   // reloadFile
    current_file_export_count: u32,
    file_format: Option<String>, detected_file_format: Option<String>, // is_custom_format_selected = file_format != detected_file_format
    cut_segments, selected segments, history (Segments spec),
    // per launch
    ffmpeg_info, last_opened_path: Option<PathBuf>, show_right_bar: bool /*default true*/, last_commands_visible, settings_visible,
    tuner_visible: Option<TunerType>, keyboard_shortcuts_visible, mifi_link,
    always_concat_multiple_files: bool (session, set by concat dialog), media_source_quality: usize /*HD,SD,OG index*/,
    export_count: u32, max_keyframes: usize /*10000*/,
    batch_files: Vec<BatchFile>, selected_batch_files: Vec<String>,
    working: Option<WorkingState>, generic_error: Option<GenericError>, generic_dialog: Option<GenericDialogParams>,
    show_advanced_settings: bool /* init !simpleMode */,
}
struct WorkingState { text: String, abort_controller: Option<AbortController> }
struct FileStats { size: u64, atime: f64, mtime: f64, ctime: f64, birthtime: f64 } // ms since epoch
```

Key derived values: `openedBatchPath = openedProjectPath ?? filePath` (what the batch list marks as "open"); `fileDurationNonZero = isDurationValid(fileDuration) ? fileDuration : 1`; `zoomedDuration = fileDuration / zoom`; `comfortZoom = max(fileDuration/100, 1)`; `displayTime = (hoveringTime != null && fileOpen && !playing ? hoveringTime : relevantTime) + startTimeOffset`; `hasVideo/hasAudio` from real video streams / audio streams; `forceBigWaveform = !hasVideo && hasAudio`.

`resetState()` (used when closing and before opening another file) sets: commanded time 0, `video.currentTime = 0`, playback rate 1, clears preview file / dummy video / playing / playback mode / duration / segments history (`history[0] = []`, go to 0) / detected format / rotation 360 / progress / start offset / file path / project path / external meta / params / fps / main meta / copied stream ids / streams selector / zoom 1 / thumbnails / shortest flag / zoom window start 0 / subtitles / active stream selections / hide compat player / export confirm / output playback rate 1 / current file export count 0.

### 7.3 Opening files — `userOpenFiles(paths?)` → `userOpenSingleFile` → `loadMedia`

Entry points: drag&drop on the video area, `openFiles` IPC (startup args / second instance / HTTP `openFiles`), Open file / Open folder dialogs, batch list click/Enter/Shift+Enter, keyboard navigation.

`userOpenFiles(newFilePathsIn)` (wrapped in `withErrorHandling(…, 'Failed to open file')`):
1. Empty list → return. `lastOpenedPathRef = paths[0]`.
2. If exactly one path and `lstat(path).isDirectory()` → `readDirRecursively(dir)`: recursive readdir, skip `.DS_Store` and non-regular files, concurrency 5; empty → `UserFacingError('No files found in folder')`.
3. Every resulting path must be a regular file, else toast `Cannot open anything else than regular files` and abort.
4. If `paths.length > 1 && alwaysConcatMultipleFiles` → `batchLoadPaths(paths)` (replace) + open concat dialog; return.
5. If exactly one path whose basename is `video_ts` (case-insensitive): MAS build ⇒ `mustDisallowVob()` toast `Unfortunately .vob files are not supported in the App Store version of LosslessCut due to Apple restrictions` and return; else `paths = readVideoTs(dir)` = sorted files matching `/^vts_\d+_\d+\.vob$/i` excluding `/^vts_\d+_00\.vob$/i` (none → `UserFacingError('No VTS vob files found in folder')`).
6. If `workingRef.current` (an operation is running) → return silently (the working overlay was briefly set to `Loading file` and cleared in `finally`).
7. Set working `Loading file`. If `getImportProjectType(first)` (extension csv/pbf/edl/cue/xml/fcpxml/otio or name ending `Summary.txt`) → requires an open file (`checkFileOpened` toast `You need to open a media file first`) → `loadEdlFile({path, type, append: true})`; return.
8. Otherwise build the "what do you want to do" options (in this insertion order):
   - `open`: when exactly one file — `Open the file` (no file open) / `Open the file instead of the current one`.
   - (file open, one file) `project` for `.llc`: `Load segments from the new file, but keep the current media`; else `subtitles` for `.srt`: `Convert subtitiles into segments`; and `tracks`: `Include all tracks from the new file`.
   - (file open) `mergeWithCurrentFile`: `Merge/concatenate with current file`.
   - (`batchFiles.length > 0 || paths.length > 1`) `addToBatch`: `Add the file to the batch list`.
   Decision: one option ⇒ take it; several options and `!enableAskForFileOpenAction` ⇒ `addToBatch`; several and `enableAskForFileOpenAction` ⇒ `askForFileOpenAction(options)` (SweetAlert list, text `You opened a new file. What do you want to do?`, one button per option with an arrow icon, plus a `Cancel` button in danger color; closing ⇒ `undefined` ⇒ nothing happens).
   - `open` → `userOpenSingleFile(first)`; `project` → `loadEdlFile({type:'llc'})` (`append` defaults to false, so the project's segments **replace** the current ones while the media stays); `subtitles` → `loadEdlFile({type:'srt'})` (replace); `tracks` → `addStreamSourceFile(path)` + open tracks dialog; `addToBatch` → `batchLoadPaths(paths, append=true)`; `mergeWithCurrentFile` → `batchLoadPaths([currentFile, ...paths])` (replace, deduplicated via a Set) and open the concat dialog if ≥2.

`userOpenSingleFile({path})`:
1. If `isLlcProjectPath(path)` (`.llc`, case-insensitive): `loadLlcProject(path)` (JSON5; v2 schema `z.object({version: 2, mediaFileName?: string, cutSegments: [{start: number, end?: number, name: string, tags?: Record<string,string>, selected?: boolean}]})`, with migration from v1 where `start` may be missing ⇒ 0). No `mediaFileName` ⇒ return silently. `mediaPath = join(dirname(project), mediaFileName)`; must exist (`pathExists`) else toast `The media file referenced by the project file you tried to open does not exist in the same directory as the project file: {{mediaFileName}}`; then `ensureAccessToSourceDir(mediaPath)` (MAS prompt; decline ⇒ return). `projectPath = path; path = mediaPath`.
2. `.vob` on MAS ⇒ toast as above, return.
3. `loadMedia({filePath: path, projectPath})`.

`loadMedia({filePath: fp, projectPath})` — sets working `Loading file` for the whole duration:
1. `getPathReadAccessError(fp)` (`fs.access(R_OK)`): `ENOENT` → toast `The media you tried to open does not exist`; `EACCES`/`EPERM` → `You do not have permission to access this file`; other → `Could not open media due to error {{errorCode}}`; return.
2. `havePermissionToReadFile(fp)` (actually `open(path,'r')`): false → toast `You do not have permission to access this file`; return.
3. `ffprobeMeta = readFileFfprobeMeta(fp)` (§7.1); `fileStats = stat(fp)`.
4. `fileFormatNew = getDefaultOutFormat({filePath, fileMeta})`: `format_name` split by `,`; none → `Error('Unable to determine file format')`; one → it; several → if first is `matroska` or `mov` use `file-type` magic detection: `video/x-matroska`→`matroska`, `video/webm`→`webm`, `video/quicktime`→`mov`, `video/3gpp2`→`3g2`, `video/3gpp`→`3gp`, `audio/x-m4a`|`audio/mp4`→`ipod`, `image/avif`|`image/heif`|`image/heif-sequence`|`image/heic`|`image/heic-sequence`|`video/x-m4v`|`video/mp4`|`image/x-canon-cr3`→`mp4`, else first; then `aac`→`adts`.
5. `timecode = autoLoadTimecode ? getTimecodeFromStreams(streams) : undefined` (first stream with `tags.timecode`, parsed with the stream's fps).
6. `firstVideoStream`/`firstAudioStream`; `copyStreamIdsForPath = { stream.index: shouldCopyStreamByDefault(stream) }` for all streams.
7. `validDuration = isDurationValid(parseFloat(format.duration))` (finite, > 0).
8. `hevcPlaybackSupported = enableNativeHevc && doesPlayerSupportHevcPlayback()` (`navigator.mediaCapabilities.decodingInfo({type:'file', video:{contentType:'video/mp4; codecs="hvc1.1.6.L93.B0"', width:1920, height:1080, bitrate:10000, framerate:30}}).supported` — HEVC Main profile, 1080p30 — cached promise).
9. `cod = ensureWritableOutDir({inputPath: fp, outDir: customOutDir})` (§7.3.1). If `storeProjectInSourceDir` (= `!storeProjectInWorkingDir`) also `ensureAccessToSourceDir(fp)`.
10. `existingHtml5FriendlyFile = findExistingHtml5FriendlyFile(fp, cod)` (§7.7).
11. `needsAutoHtml5ify = !existing && !willPlayerProperlyHandleVideo({streams, hevcPlaybackSupported, isMasBuild}) && validDuration` — `willPlayerProperlyHandleVideo`: no real video streams ⇒ true; MAS with any HLG/BT.2020 stream (`color_space ∈ {bt2020nc, bt2020_ncl, bt2020c, bt2020_cl}` and `color_primaries === 'bt2020'`) ⇒ false; else true iff some real video stream's `codec_name` is **not** in `['prores','mpeg4','mpeg2video','tscc2','dvvideo','mjpeg','ffv1']` (plus `'hevc'` when HEVC playback unsupported).
12. **State updates**: `resetState()`, `clearSegColorCounter()`; if an existing html5ified file was found → `usingDummyVideo = existing.usingDummyVideo`, `previewFilePath = existing.path`; if `needsAutoHtml5ify` → `html5ifyAndLoadWithPreferences(cod, fp, 'fastest', firstVideoStream != null, firstAudioStream != null)` (§7.7, no-op when `enableAutoHtml5ify` is off; note it uses the **new** file's streams, not the derived `hasVideo/hasAudio` which still reflect the previous file at this point); then `projectPath ? loadEdlFile({path: projectPath, type:'llc'}) : tryFindAndLoadProjectFile({chapters, cod})` (§7.4); `if (timecode) startTimeOffset = timecode`; `detectedFps = getStreamFps(firstVideoStream ?? firstAudioStream)` (`avg_frame_rate` `n/d` with `d > 0`; for audio: mp3 → `sample_rate/1152`, aac → `sample_rate/1024`); `mainFileMeta = {ffprobeMeta, stats}`; `copyStreamIdsForPath(fp, defaults)`; `detectedFileFormat = fileFormatNew`; output format: `outFormatLocked` if set, else `mapRecommendedDefaultFormat({sourceFormat, streams})` → `mov` (with info toast `This file contains an audio track that FFmpeg is unable to mux into the MP4 format, so MOV has been auto-selected as the default output format.`) when source is `mp4` and some stream codec is PCM, else the source format.
13. One informational toast at most, priority order: existing preview that is not a dummy → `Loaded existing preview file: {{ fileName}}` (info); else if auto-converted → `File is not natively supported. Preview playback may be slow and of low quality, but the final export will be lossless. You may convert the file from the menu for a better preview.` (13 s); else if `isAudioDefinitelyNotSupported(streams)` (all audio streams are `ac3`/`eac3`/`dts`) → `The audio track is not supported while previewing. You can convert to a supported format from the menu`; else if `!validDuration` → warning toast (10 s) `This file does not have a valid duration. This may cause issues. You can try to fix the file's duration from the File menu`.
14. Last: `file_path = fp`, `opened_project_path = projectPath` (this makes `<video>` load `pathToFileURL(previewFilePath || filePath)` — with `?t=<cacheBuster>` when non-zero — via an effect that on cleanup does `pause(); removeAttribute('src'); load()`).
15. `catch`: `DirectoryAccessDeclinedError` ⇒ return silently (state may already be reset); otherwise `resetState()` and rethrow → error dialog `Failed to open file`.

#### 7.3.1 Directory access (`useDirectoryAccess`)

- `ensureAccessToSourceDir(inputPath)`: dir = dirname(inputPath). Loop: if `checkDirWriteAccess(dir)` (`fs.access(W_OK)`; `EPERM`/`EACCES` ⇒ false, other errors ⇒ true) break. If not MAS build → toast `You have no write access to the directory of this file` and throw `DirectoryAccessDeclinedError`. If MAS → `askForInputDir(dir)` (dialog above); cancel ⇒ throw `DirectoryAccessDeclinedError`; otherwise loop again (the user must pick the same directory).
- `ensureWritableOutDir({inputPath?, outDir})`: if `outDir` set but no longer exists/is not a directory → `setCustomOutDir(undefined)`, `outDir = undefined`. If no `outDir` and no `inputPath` → return `undefined`. `effective = outDir ?? dirname(inputPath)`; if no write access: MAS → `askForOutDir(effective)` (cancel ⇒ throw `DirectoryAccessDeclinedError`) and `setCustomOutDir(chosen)`; non-MAS → toast `You have no write access to the directory of this file, please select a custom working dir`, `setCustomOutDir(undefined)`, throw `DirectoryAccessDeclinedError`. Returns the effective custom out dir (or undefined = source dir).

### 7.4 Project file (.llc) discovery, loading, auto-save

- Path helpers: `getEdlFilePath(fp, cod) = <outDir(cod, fp)>/<basename(fp)>-proj.llc`; `projectFileSavePath = storeProjectInWorkingDir ? getEdlFilePath(filePath, customOutDir) : getEdlFilePath(filePath, undefined)`.
- `tryFindAndLoadProjectFile({chapters, cod})` during `loadMedia`:
  1. `getEdlFilePath(fp, cod)` exists → `loadEdlFile({type:'llc'})` (replace), done.
  2. `getEdlFilePath(fp)` (next to the media) exists → `ensureAccessToSourceDir(fp)` → `loadEdlFile({type:'llc'})`; do **not** fall through to chapters.
  3. Chapters: `edl = tryMapChaptersToEdl(chapters)` (`{start: parseFloat(start_time), end: parseFloat(end_time), name: tags.title}` skipping NaN). If non-empty and (`enableImportChapters === 'always'` or (`'ask'` and `askForImportChapters()` confirms — SweetAlert question `This file has embedded chapters. Do you want to import the chapters as cut-segments?`, confirm `Import chapters`, cancel `Ignore chapters`)) → `loadCutSegments({segments: edl, append: false})`. `'never'` ⇒ nothing.
  - Any other error (not declined access) → `console.error`, toast `Failed to load segments (<err.message>)`, continue opening.
- `loadEdlFile({path, type, append=false})` → `loadCutSegments({ segments: await readEdlFile({type, path, fps: detectedFps}), append })` (no duration clamping). `csv-frames` and `edl` need a known fps (`invariant` otherwise).
- Auto-save (`useSegmentsAutoSave`): debounced 500 ms (2000 dev) on `{cutSegments, projectFileSavePath, filePath}`. Save is skipped when: `!autoSaveProjectFile`, no file, no segments, the only/first segment is the initial segment and still selected, or `mapSaveableSegments` is deep-equal to the last saved value for the same path. When the project path changes (file closed/switched), the previous file's pending state is saved immediately. File content: `JSON5.stringify({ version: 2, mediaFileName: basename(mediaFilePath), cutSegments: mapSaveableSegments(segments) }, null, 2)` (the Segments spec defines `mapSaveableSegments`; it keeps `start`, `end?`, `name`, `tags?`, `selected`). Failure → toast `Unable to save project file`.
- Manual export/import via menu: `tryExportEdlFile(type)` needs an open file and ≥1 selected segment (else silently returns); error text `Failed to export project`. `importEdlFile(type)` needs an open file; dialog (§2.7), then `loadCutSegments({segments, append: true, clampDuration: fileDuration})`; error text `Failed to import project file`.

### 7.5 Duration problems

- `isDurationValid(d)` = finite and `> 0` (NaN, Infinity, 0, negative are invalid). The `<video>` `durationchange` handler only adopts valid durations and calls `maybeCreateFullLengthSegment(duration)`.
- `fixInvalidDuration` (menu File → Fix incorrect duration; action): `runAndReloadFile` with `loadingText = 'Fixing file duration'`, `nameSuffix = 'reformatted'`, `errorText = 'The operation failed'` (default), operation:
  ```
  ffmpeg -hide_banner -i <src> -map_metadata 0 -map 0 -ignore_unknown -c copy -y <outDir>/<basename>-reformatted<ext>
  ```
  where `<ext>` = `getOutFileExtension({outFormat: fileFormat, filePath})` (source extension unless the output format is custom: then `.{getExtensionForFormat(outFormat)}` with `matroska→mkv, ipod→m4a, adts→aac, mpegts→ts`; `mov` output always gets `.mov`). Progress parsed from ffmpeg stderr. Afterwards `transferTimestamps({inPath: src, outPath, duration: undefined, …})` and a success toast `Duration has been fixed`, then `loadMedia({filePath: outPath})`.
- `runAndReloadFile` generic: requires an open file (`checkFileOpened`) and no running operation; sets working text and `progress = 0`; errors go through `withErrorHandling(…, errorText)`; progress/working cleared in `finally`.
- `decimate` (menu File → Decimate video; action): `openDecimateDialog()` (title `Decimate video`, description `Decimate allows you to losslessly extract only the keyframes from a video, discarding all non-keyframes. You can also optionally drop some of the keyframes. This can dramatically speed up playback and is useful for shortening long videos with little motion, such as creating time-lapse videos.`, fields `Keep every nth keyframe. Use the value "1" to keep all keyframes` (default `1`) and `Output video frame rate (frames per second)` (default `20`), both must be numbers `> 0`; `Cancel`/`Confirm`) → `{n, fps}` → `runAndReloadFile` (`Decimating video`, suffix `decimated`):
  ```
  ffmpeg -hide_banner -i <src> -map v:0 -c copy -bsf:v noise=drop=not(key),noise=drop='mod(n\,<n>)',setts=ts='N/<fps>/TB_OUT' -an -ignore_unknown -y <outPath>
  ```
  (`n`/`fps` formatted with `toFixed(6)`.)

### 7.6 Reload, "file changed on disk", closing

- There is no file watcher. If the media becomes unreadable after opening (moved/deleted/replaced), the `<video>` element fires an error: `onVideoError` reads `video.error`:
  - `code === 2` (`PIPELINE_ERROR_READ`) → error toast (10 s) `Failed to read file. Perhaps it has been moved?`.
  - `code === 4` (`MEDIA_ERR_SRC_NOT_SUPPORTED`) **not** starting with `DEMUXER_ERROR_COULD_NOT_PARSE`, or `code === 3` (`PIPELINE_ERROR_DECODE`) — and not already using a preview file, file open, not working → auto-convert: working `Converting to supported format`; invalid duration → `UserFacingError('Invalid duration')` (shown via `toastError`); else if `hasVideo || hasAudio` → `html5ifyAndLoadWithPreferences(customOutDir, filePath, 'fastest', hasVideo, hasAudio)` + the "not natively supported" toast; other failures → `showPlaybackFailedMessage()` = error toast `Unable to playback this file. Try to convert to supported format from the menu`. Nothing happens for other codes.
  - When exporting, a missing source surfaces as `UserFacingError('Source file no longer exists or is not accessible. Please check that it is still in its original location and that you have permission to access it.')` (from `assertFileExists`) → error toast.
  - A stale custom working directory that was deleted is reset to "same as input" on the next `ensureWritableOutDir`.
- `reloadFile` (action): `cacheBuster += 1` → the `<video>` source is reloaded from the original path with a cache-busting query. No re-probe, segments kept.
- `closeCurrentFile` (⌘/Ctrl+W, menu File → Close, action): `closeFileWithConfirm()` — no-op when no file or working; if `askBeforeClose` → confirm dialog (focus on confirm) `Are you sure you want to close the current file?`; then `resetState()` + `clearSegments()`. (Pending auto-save of the previous file is flushed first by the auto-save hook.)
- `closeBatch`: if `askBeforeClose` → confirm `Are you sure you want to close the loaded batch of files?`; then `batchFiles = []`, `selectedBatchFiles = []`. The currently open file stays open.

### 7.7 "Convert to supported format" (html5ify)

Preview-only conversions written next to the source (or in the custom working dir). Naming: `html5ifiedPrefix = 'html5ified-'`, dummy suffix `'dummy'`; `getHtml5ifiedPath(cod, fp, type)` = `<basename>-html5ified-<type>.<ext>` with `ext = 'mp4'` on macOS for `slowest|slow|slow-audio`, else `'mkv'`; the fastest/dummy file is `<basename>-html5ified-dummy.mkv`.

`findExistingHtml5FriendlyFile(fp, cod)`: list `outDir`, keep entries starting with `<basename>-html5ified-`; priority order of suffixes `['slowest','slow-audio','slow','fast-audio-remux','fast-audio','fast','dummy']`, each matched by regex `<suffix>\..*$` against the remainder after the prefix (first entry per suffix); entries matching no suffix are appended last (lowest priority). Returns the first: `{ path, usingDummyVideo: suffix === 'dummy' }`, or `undefined`.

`html5ify({customOutDir, filePath, speed, hasAudio, hasVideo, onProgress})`:
- `speed === 'fastest'` → `html5ifyDummy`: duration via `ffprobe -of json -show_format -i <fp> -hide_banner` (`getDuration`), then
  ```
  ffmpeg -hide_banner -f lavfi -i anullsrc=channel_layout=stereo:sample_rate=44100 -t <duration> -acodec flac -frame_size 4608 -y <out>
  ```
  then `transferTimestamps`. The resulting silent FLAC is loaded by the `<video>` element while the picture is decoded by the FFmpeg-assisted compat player (`compatPlayerEnabled` because `usingDummyVideo`).
- otherwise `audio`/`video` modes: audio = `hq` (slowest) / `lq` (slow-audio, fast-audio) / `copy` (fast-audio-remux) / none; video = `hq` (slowest) / `lq` (slow, slow-audio) / `copy` (others) / none.
  - video `hq`: mac `['-vf','format=yuv420p','-allow_sw','1','-vcodec','h264','-b:v','15M']`; else `['-vf','format=yuv420p','-c:v','libx264','-profile:v','high','-preset:v','slow','-crf','17']`.
  - video `lq`: mac `['-vf','scale=-2:400,format=yuv420p','-allow_sw','1','-sws_flags','lanczos','-vcodec','h264','-b:v','1500k']`; else `['-vf','scale=-2:400,format=yuv420p','-sws_flags','neighbor','-c:v','libx264','-profile:v','baseline','-x264opts','level=3.0','-preset:v','ultrafast','-crf','28']`.
  - video `copy` `['-vcodec','copy']`, none `['-vn']`.
  - audio `hq`: mac `['-acodec','aac_at','-b:a','192k']`, else `['-acodec','flac','-frame_size','4608']`; `lq`: mac `['-acodec','aac_at','-ar','44100','-ac','2','-b:a','96k']`, else `['-acodec','flac','-frame_size','4608','-ar','11025','-ac','2']`; `copy` `['-acodec','copy']`; none `['-an']`.
  - when audio is re-encoded (`hq`/`lq`) the file is re-probed and, if every audio stream has the same channel count and one has an unsupported custom channel layout, `-af <getFixChannelLayoutFilter(...)>` is inserted (Streams spec).
  ```
  ffmpeg -hide_banner [<hwaccel args when video is lq|hq: -hwaccel <ffmpegHwaccel> if != none>] -i <fp> <videoArgs> <audioArgs> [<af args>] -sn -y <out>
  ```
  Then `transferTimestamps`. Every ffmpeg invocation is appended to the Last-commands log.

Flows in the shell (`useHtml5ify`):
1. **Automatic on open** (`loadMedia` step 12): `html5ifyAndLoadWithPreferences(cod, fp, 'fastest', hasVideo, hasAudio)`: if `!enableAutoHtml5ify` return; working `Converting to supported format`; speed = remembered choice (session) or `fastest`; → `html5ifyAndLoad`: `progress = 0`, run, set `previewFilePath`, `usingDummyVideo = (speed === 'fastest')`.
2. **Automatic on playback error** (§7.6): same call with `customOutDir`.
3. **Manual** (menu File → Convert to supported format, action `html5ify` = `userHtml5ifyCurrentFile({ignoreRememberedValue: true})`, action `convertFormatCurrentFile` = `userHtml5ifyCurrentFile()`): if no remembered choice (or ignored) → `askForHtml5ifySpeed({allowedOptions, showRemember: true, initialOption})` with options by streams: audio+video `fastest, fast-audio-remux, fast-audio, fast, slow, slow-audio, slowest`; audio only `fast-audio-remux, slow-audio, slowest`; video only `fastest, fast, slow, slowest`. Labels: `Fastest: FFmpeg-assisted playback`, `Fast: Full quality remux, likely to fail` (fast-audio-remux), `Fast: Remux video, encode audio (fails if unsupported video codec)` (fast-audio), `Fast: Full quality remux (no audio), likely to fail` (fast), `Slow: Low quality encode (no audio)` (slow), `Slow: Low quality encode` (slow-audio), `Slowest: High quality encode` (slowest). Dialog title `Convert to supported format`, description `These options will let you convert files to a format that is supported by the player. You can try different options and see which works with your file. Note that the conversion is for preview only. When you run an export, the output will still be lossless with full quality`, checkbox `Use this for all files until LosslessCut is restarted?` (initially checked iff a remembered value exists), `Cancel`/`OK`. Cancel ⇒ nothing. Remembered choice is stored for the session (`rememberChoice`). Then (if not working) working `Converting to supported format`, `html5ifyAndLoad(customOutDir, filePath, option, hasVideo, hasAudio)`; error text `Failed to convert file. Try a different conversion`.
4. **Batch** (batch panel wand icon, action `convertFormatBatch`): dialog without "remember" and options `fast-audio-remux, fast-audio, fast, slow, slow-audio, slowest`; then working `Batch converting to supported format`, progress `(i + fileProgress) / n`, for each file `ensureWritableOutDir` + `html5ify(…, hasAudio: true, hasVideo: true)` (declined access ⇒ stop silently; other failures collected); failures → toast `Failed to convert files: <paths joined by space>` (sticky, confirm button). Error text `Failed to batch convert to supported format`.

While a preview file is in use: `effectiveFilePath = previewFilePath || filePath` is what the `<video>` plays; the compat player overlay (top-left, 70 % opacity) shows `Rotation preview` (with rotate icon) when a rotation is set, else `FFmpeg-assisted playback`, plus a quality label `HD|SD|OG` (`Select playback quality`, cycles), and a close (×) icon — only when the compat player is not *required* — that calls `handleHideCompatPlayerClick`: `hideCompatPlayer = true`, `previewFilePath = undefined`, `usingDummyVideo = false`. `compatPlayerRequired` = (an explicit video stream or exactly one audio stream is selected and the `<video>` element has no corresponding track: track id = `stream index + 1`) or more than one audio stream selected. `compatPlayerWanted` = (`rotation != 360` && `!hideCompatPlayer`) || `usingDummyVideo`. The compat player is enabled when required or wanted and there is an active video or audio stream. Changing the video/audio stream selection resets `hideCompatPlayer`.

### 7.8 Tracks-related shell entry points

- `extractAllStreams` (menu Edit → Tracks → Extract all tracks): confirm `Please confirm that you want to extract all tracks as separate files` (button `Extract all tracks`); working `Extracting all streams`; success → OS notification `All tracks have been extracted` + finished dialog `All streams have been extracted as separate files`; `RefuseOverwriteError` → `showRefuseToOverwrite`; `UserFacingError` → toast; else toast `Failed to extract all streams`; OS notification `Failed to extract tracks`.
- `extractSingleStream(index)`: same with `Extracting track`, `Track has been extracted` (notification + dialog), `Failed to extract track`.
- `showIncludeExternalStreamsDialog`, `toggleStreamsSelector`, `showStreamsSelector`: open the Tracks dialog (`Tracks`, `Click to select which tracks to keep when exporting:`, width 80em).

### 7.9 Cleanup (`cleanupFilesDialog`, action; trash icon in the bottom bar — advanced view only)

`cleanupFilesDialog`: needs an open file and no running operation. If `cleanupChoices.askForCleanup` → `openCleanupFilesDialog(cleanupChoices)` (the dialog's initial state is the stored value, including `trashSourceFile`/`trashProjectFile`/`deleteIfTrashFails` if they were stored earlier); the full response (if not cancelled) is stored back into `cleanupChoices` and therefore **persists across launches, including the "Trash original source file" choice**. Then `cleanupFiles(choices)`.

Cleanup dialog (`Cleanup files?`, width 80vw, description `What do you want to do after exporting a file or when pressing the "delete source file" button?`, confirm button focused on open):
- `Close currently opened file` (disabled/forced on when trashing source or tmp files: checking `trashSourceFile` or `trashTmpFiles` sets `closeFile = true`).
- `Trash auto-generated files` (preview files), `Trash original source file`, `Trash project LLC file`, `Permanently delete the files if trash fails?` (enabled only if any trash option is on).
- `Show this dialog every time?` (askForCleanup), `Do all of this automatically after exporting a file?` (cleanupAfterExport).
- `Cancel` / `Confirm`.

`cleanupFiles(choices)`:
1. `if (choices.closeFile)`: `batchListRemoveFile(openedBatchPath)` (also removes it from the batch list), then `resetState()` + `clearSegments()` (the project path is captured before the reset).
2. Working `Cleaning up` (abortable). Paths to trash: preview file (if `trashTmpFiles`), project file (if `trashProjectFile`), source file (if `trashSourceFile`). `deleteFiles({paths, deleteIfTrashFails, signal})`: each → `tryTrashItem` IPC (ENOENT ignored); failed ones → if `!deleteIfTrashFails` ask `Unable to move file to trash. Do you want to permanently delete it?` (`Permanently delete` / cancel); then `unlinkWithRetry` (10 retries, 100 ms–2 s backoff, concurrency 5). Error text `Unable to delete file`.
3. Also run automatically after an export when `cleanupChoices.cleanupAfterExport` (after asking, if `askForCleanup`), before the finished dialog.

### 7.10 Drag & drop summary

| drop target | handler |
|---|---|
| video area (`videoContainerRef`) | `preventDefault`, paths via `webUtils.getPathForFile`, `focusWindow`, `userOpenFiles(paths)` |
| batch list panel | `batchLoadPaths(paths, append=true)` (no validation of file type) |
| working-directory button (top bar) | single directory ⇒ `setCustomOutDir(dir)` |
| Tracks dialog drop zone | single file ⇒ `addStreamSourceFile` |
| anywhere else | `document.body drop` → `preventDefault` only; `dragover`/`dragend` always prevented |

The no-file screen is a dashed drop zone (border `gray-3`, `gray-9` while dragging over) with `DROP FILE(S)`, `See <b>Help</b> menu for help`, a line with the two set-cutpoint buttons + their keys + `<modifier>+🖱 to set cutpoints`, and `<SimpleModeButton/> to show advanced view` / `to show simple view`; clicking it opens the file dialog. The `mifiLink` iframe (24em×8em, `loadUrl#dark=true|false`, `pointer-events: none`, click → `openExternal(targetUrl)`) is shown when the link was fetched (§11.9).

### 7.11 Working overlay, progress, abort

`setWorking(WorkingState | true | undefined)`: `true` ⇒ `{text: 'Loading'}`; `undefined` ⇒ clears. `workingRef` mirrors it synchronously (guards against concurrent operations). The overlay (`Working`) covers the whole app: Lottie animation, `<text>...`, `Elapsed: {{seconds}} seconds` (updated every 100 ms, 1 decimal), `(progress*100).toFixed(1) %` when known, and an `Abort` button → `abortWorking()`: kills all running ffmpeg processes (`abortFfmpegs`) and aborts the current `abortController` (only cleanup passes one). Aborted operations are recognised by `isAbortedError` (execa `isCanceled`/`isTerminated` or `AbortError`) and produce no error UI. Background `var(--black-a4)` in dark mode / `white-a4` light; box `black-a6` with blur. The document title becomes `[<pct>% - ]<working text> - <basename> - LosslessCut[ <version>]` (store builds omit the version); the taskbar progress bar is set from `progress`.

### 7.12 Error handling primitives

- `withErrorHandling(operation, errorMsg?)`: catches; `DirectoryAccessDeclinedError` and aborted errors are ignored; `UnsupportedFileError` → `handleError({title: errorMsg, err: t('Unsupported file')})`; otherwise `handleError({title: errorMsg, err})`.
- `handleError({title, err})` → `genericError` → `ErrorDialog`: Radix dialog, width `40em`, title = `title ?? 'Error'` with warning icon, body = `err.message` or `String(err)` (pre-wrap, max height 50vh), `OK` button, close button, `aria-describedby="An error has occurred."`. Works even while other dialogs are open (keyboard-triggered actions included).
- `toastError(err)`: error toast titled `Error` with `message.slice(0, 300)`.
- `UserFacingError(message)`: its message is shown directly as an error toast (no dialog) in export/concat/extract flows.
- SweetAlert toasts (`swal.ts`): position top, width 50vw, timer 5000 ms with progress bar, close button, no confirm button; mouse hover pauses the timer. `errorToast(text)` = `icon:'error'`. `showNotification(opts)` = toast unless `hideNotifications === 'all'`.
- OS notifications (`showOsNotification(text)`): none when `hideOsNotifications === 'all'`; Linux `{title: 'LosslessCut', body: text}` (Linux shows no app name otherwise), other platforms `{title: text}`.
- Export/concat failure dialogs (`showExportFailedDialog`, `showConcatFailedDialog`): SweetAlert `Unable to export this file` / `Unable to merge files` with a suggestion list (`Try one of the following before exporting again:` / `Try each of the following before merging again:`), optional first item `Output file names are not sanitized. Try to enable sanitazion or check your segment labels for invalid characters.` (when `safeOutputFileName` is off), `Change output <b>Format</b> from <b>MP4</b> to <b>MOV</b>` (only when format is mp4), `Select a different output <b>Format</b> (<b>matroska</b> and <b>mp4</b> support most codecs)`, `Disable unnecessary <b>Tracks</b>` / `Disable <b>merge options</b>`, `Try both <b>Normal cut</b> and <b>Keyframe cut</b>` (export only), `Set a different <b>Working directory</b>`, `Try with a <b>Different file</b>`, `See <b>Help</b> menu`, `If nothing helps, you can send an <b>Error report</b>`; buttons `OK` (cancel, focused) and `Report` (confirm) → `Report` opens the error report dialog (§11.4). Other failure helpers: `showDiskFull` (`The output location has no storage space remaining. Please free up some space and try again.`), `showMuxNotSupported` (`At least one codec is not supported by the selected output file format. Try another output format or try to disable one or more tracks.`), `showOutputNotWritable` (`You are not allowed to write the output file. This probably means that the file already exists with the wrong permissions, or you don't have write permissions to the output folder.`), `showRefuseToOverwrite` (warning `Output file already exists, refusing to overwrite. You can turn on overwriting in settings.`).

### 7.13 Generic dialog system (`GenericDialog.tsx`)

One dialog at a time: `showGenericDialog({isAlert?, render, onClose?})` throws `Error('A dialog is already open, cannot open another one')` if one is open (e.g. a pending confirm). `closeGenericDialog()` calls `onClose` then clears. Two Radix roots: normal (`Dialog`, escapable/outside-click closes) and alert (`AlertDialog`). Built-ins:
- `confirmDialog({title='Please confirm', description, confirmButtonText='Confirm', cancelButtonText='Cancel', focusConfirm=false}) -> Promise<bool>` (resolves `false` on close/cancel). Width 40vw.
- `openExportFinishedDialog({filePath, children, width?}) -> Promise<bool>`: title `Success!`, buttons `Close` and primary `Show` (reveals the file in the OS file manager via `showItemInFolder`); resolves true when `Show` pressed.
- `openCutFinishedDialog({filePath, warnings, notices})`: width 60em; list: bold `Export is done!` or `Export finished with warning(s)` (warning color if warnings), each warning (⚠), info `Please test the output file in your desired player/editor before you delete the source file.`, `If output does not look right, see the Help menu.`, each notice (ℹ, primary color).
- `openConcatFinishedDialog`: `Files merged!` / `Files merged with warning(s)`, warnings, `Please test the output files in your desired player/editor before you delete the source files.`, help line, notices.
- `openCleanupFilesDialog` (§7.9), `openShiftSegmentsDialog` (title `Shift segments`, description `Shift all segments on the timeline by this amount. Negative values will be shifted back, while positive value will be shifted forward in time.`, fields `Shift start by` / `Shift end by`, optional leading `-`, parsed with the timecode parser; 0/empty = unset; at least one required), `openDecimateDialog` (§7.5).
- Dialog button order: Windows `rtl` (Cancel left of Confirm visually reversed), others `ltr`.

### 7.14 Export orchestration (shell-level; the ffmpeg algorithms are in the Export spec)

`onExportPress()` (Export button, `E`): if `!exportConfirmEnabled || exportConfirmOpen` → `onExportConfirm()`; else open the export-options dialog (and close the tracks dialog). `onExportConfirm()`:
1. `emit export-start {path: filePath}`; `numStreamsToCopy === 0` → toast `No tracks selected for export`, return (no complete event); `haveInvalidSegs` → toast `Start time must be before end time`, return (no complete event).
2. Close tracks/export dialogs; if working return. Working `Exporting`.
3. Segments-to-chapters mode: overlapping segments → toast `Make sure you have no overlapping segments.`
4. Output file names from the template (default template when merging with delete); template problems → warning + `Fell back to default output file name`.
5. `cutMultiple(...)` (progress via `setProgress`). If merging: progress 0, working `Merging`, `concatCutSegments`, then delete the created segment files when `autoDeleteMergedSegments`.
6. Warnings/notices: `!enableOverwriteOutput` → warning `Overwrite output setting is disabled and some files might be skipped.`; `!exportConfirmEnabled` → notice `Export options are not shown. You can enable export options by clicking the icon right next to the export button.`; iPhone HEVC → warning `There is a known issue with cutting iPhone HEVC videos. The output file may not work in all players.`; problematic avc1 without `ffmpegExperimental` → warning `There is a known problem with this file type, and the output might not be playable. You can work around this problem by enabling the "Experimental flag" under Settings.`; extra streams: working `Extracting {{count}} unprocessable tracks`, success → notice `Unprocessable streams were exported as separate files.`, failure → warning `Unable to export unprocessable streams.`; cutting inside the media (`areWeCutting`) → notice `Cutpoints may be inaccurate.`.
7. Confetti (simple mode, reduced motion off). Cleanup after export (§7.9). Then (unless `hideAllNotifications`) OS notification `Export finished` + `openCutFinishedDialog({filePath: first exported path (merged file if merged), warnings, notices})`. `exportCount`/`currentFileExportCount` incremented; `emit export-complete {paths}`.
8. `catch`: `emit export-complete`; aborted → return; OS notification `Failed to export`; execa errors: out of space → `showDiskFull`, mux not supported → `showMuxNotSupported`; `OutputNotWritableError` → `showOutputNotWritable`; `UserFacingError` → toast; else `handleExportFailed` (failure dialog → optional report).

`userConcatFiles(...)` (concat dialog confirm) mirrors this: working `Merging`, warnings `Fell back to default output file name` (template error), size check warning `The size of the merged output file ({{outputFileTotalSize}}) differs from the total size of source files ({{sourceFilesTotalSize}}) by more than {{maxDiffPercent}}%. This could indicate that there was a problem during the merge.` (>5 % difference), notices `Some extra tracks have been discarded. You can change this option before merging.` (streams excluded) and the overwrite warning; optional `closeBatch()` when `clearBatchFilesAfterConcat`; OS notification `Merge finished` + concat finished dialog; failure: `Failed to merge`, same special cases, else `handleConcatFailed`.

Other shell actions with UI text: `captureSnapshot` → working `Exporting`, finished dialog `Screenshot captured to: <path>`, error `Failed to capture frame`; `captureSnapshotToClipboard` → toast `Screenshot captured clipboard`; `captureSnapshotAsCoverArt` → toast `Current frame has been set as cover art`; frame extraction → working `Extracting frames`, notification `Frames have been extracted`, dialog `Frames extracted to: {{path}}`, failure notification + dialog `Failed to extract frames`; `exportYouTube` → dialog `YouTube Chapters` (text `Copy to YouTube description/comment:`, buttons `Copy to clipboard` / `Close`); `copySegmentsToClipboard` → TSV of selected segments (tab-separated human timestamps) to clipboard; `promptDownloadMediaUrl` → working `Downloading URL`, SweetAlert `Open media from URL` (placeholder `https://example.com/video.m3u8`, long explanation), downloads to `<customOutDir>/downloaded-media-<epoch ms>.mkv` (needs a writable working dir, else toast `Please select a working directory first`), then opens it; error `Failed to download URL`; `goToTimecode` → prompt `Seek to timecode` / `Use + and - for relative seek`; `setStartTimeOffset` → prompt `Set custom start time offset` / `Instead of video apparently starting at 0, you can offset by a specified value. This only applies to the preview inside LosslessCut and does not modify the file in any way. (Useful for viewing/cutting videos according to timecodes)` (negative ⇒ ignored, relative allowed); `makeCursorTimeZero` → `startTimeOffset = -commandedTime`.

### 7.15 Action table (`mainActions`, exposed to keyboard, menu, CLI and HTTP)

"Guard" = early return conditions. `checkFileOpened()` shows toast `You need to open a media file first`.

| action | behaviour |
|---|---|
| `togglePlayNoResetSpeed` | toggle play/pause keeping playback rate |
| `togglePlayResetSpeed` | toggle play/pause; on play reset rate to 1 |
| `togglePlayOnlyCurrentSegment` | play with mode `play-segment-once` |
| `toggleLoopOnlyCurrentSegment` | mode `loop-segment` |
| `toggleLoopStartEndOnlyCurrentSegment` | mode `loop-segment-start-end` |
| `togglePlaySelectedSegments` / `toggleLoopSelectedSegments` | modes `play-selected-segments` / `loop-selected-segments` (rate kept) |
| `play` / `pause` | unconditional |
| `reducePlaybackRate` / `increasePlaybackRate` | if paused → play; else `adjustRate(current, ∓1)` (Player spec) |
| `reducePlaybackRateMore` / `increasePlaybackRateMore` | same with multiplier 2 |
| `timelineToggleComfortZoom` | zoom 1 ⇄ `max(fileDuration/100, 1)` (floor) |
| `seekBackwards`/`seekForwards` | `seekRel(±seekAccelerationRef * keyboardNormalSeekSpeed)`; each repeated keydown multiplies `seekAccelerationRef` by `keyboardSeekAccFactor`; reset on keyup |
| `seekBackwards2`/`seekForwards2`, `seekBackwards3`/`seekForwards3` | same with `keyboardSeekSpeed2` / `keyboardSeekSpeed3` |
| `seekBackwardsPercent` / `seekForwardsPercent` | `seekRel(∓0.01 * zoomedDuration)` |
| `seekBackwardsKeyframe` / `seekForwardsKeyframe` | nearest keyframe before/after `relevantTime ± (1/fps or 0.1)` |
| `seekPreviousFrame` / `seekNextFrame` | one frame step (`fps || 30`) |
| `jumpPrevSegment`/`jumpNextSegment`/`jumpFirstSegment`/`jumpLastSegment` | move current segment index (clamped), no seek |
| `jumpSeekPrevSegment`/`jumpSeekNextSegment`/`jumpSeekFirstSegment`/`jumpSeekLastSegment` | same + seek to segment start |
| `jumpCutStart` / `jumpCutEnd` | seek to current segment start / end |
| `jumpTimelineStart` / `jumpTimelineEnd` | seek 0 / `fileDuration` |
| `timelineZoomIn` / `timelineZoomOut` | `zoomRel(±1)`: `zoom' = clamp(z + rel*(1 + z/10), 1, 2^14)` (unrounded) |
| `batchPreviousFile` / `batchNextFile` | move batch selection (§8) |
| `batchOpenPreviousFile` / `batchOpenNextFile` / `batchOpenSelectedFile` | select and open (§8) |
| `closeBatch` | §7.6 |
| `addSegment` / `removeCurrentSegment` / `removeCurrentCutpoint` / `labelCurrentSegment` / `duplicateCurrentSegment` / `splitCurrentSegment` / `focusSegmentAtCursor` / `selectSegmentsAtCursor` / `editCurrentSegmentTags` / selection actions / `reorderSegsByStartTime` / `invertAllSegments` / `fillSegmentsGaps` / `combineOverlappingSegments` / `combineSelectedSegments` / `create*Segments` / `shuffleSegments` / `alignSegmentTimesToKeyframes` / `clearSegments` / `shiftAllSegmentTimes` / `detect*Scenes` / `readAllKeyframes` / `selectAllMarkers` / `selectSegmentsByLabel` / `selectSegmentsByExpr` / `labelSelectedSegments` / `mutateSegmentsByExpr` / `setCutStart` / `setCutEnd` | Segments spec |
| `undo` / `redo` | segment history back / forward |
| `toggleSegmentsList` | show/hide the right segment panel |
| `toggleStreamsSelector` / `showStreamsSelector` / `extractAllStreams` / `showIncludeExternalStreamsDialog` | §7.8 |
| `toggleStripAudio` / `toggleStripVideo` / `toggleStripSubtitle` / `toggleStripThumbnail` / `toggleStripAll` / `toggleStripCurrentFilter` | Streams spec (track keep/discard toggles; current-filter toggle re-applies the current expression) |
| `export` | §7.14 |
| `captureSnapshot` / `captureSnapshotToClipboard` / `captureSnapshotAsCoverArt` / `extractCurrentSegmentFramesAsImages` / `extractSelectedSegmentsFramesAsImages` | §7.14 |
| `cleanupFilesDialog` | §7.9 |
| `convertFormatCurrentFile` / `convertFormatBatch` / `html5ify` | §7.7 |
| `fixInvalidDuration` / `decimate` | §7.5 |
| `concatBatch` | batch has <2 files → open file dialog; else open concat dialog |
| `toggleKeyframeCutMode` | `toggleKeyframeCut(true)` (with toast) |
| `toggleCaptureFormat` | jpeg→png→webp |
| `toggleDarkMode` | theme dark ⇄ light (relative to the currently effective mode) |
| `setStartTimeOffset` / `goToTimecode` / `makeCursorTimeZero` | §7.14 |
| `increaseVolume` / `decreaseVolume` | `playbackVolume = clamp(v ± 0.07, 0, 1)` (persisted) |
| `toggleMuted` | volume 0 ⇄ previous volume (or 1) |
| `copySegmentsToClipboard` | §7.14 |
| `reloadFile` | §7.6 |
| `quit` | `quitApp()` (1 s delay then quit; subject to the main-process close confirmation) |
| `closeCurrentFile` | §7.6 |
| `exportYouTube` | §7.14 |
| `toggleFullscreenVideo` | `screenfull.toggle(videoContainer, {navigationUI:'hide'})` |
| `openFilesDialog` / `openDirDialog` | §2.7 |
| `toggleSettings` / `toggleKeyboardShortcuts` / `toggleLastCommands` | toggle the respective dialog (`toggleKeyboardShortcuts` only opens; Esc closes) |
| `openSendReportDialog` | §11.4 |
| `toggleWaveformMode` | `waveform` → `big-waveform` → off → `waveform` (no-op for audio-only files) |
| `toggleShowThumbnails` / `toggleShowKeyframes` | toggle the respective setting |
| `generateOverviewWaveform` | working `Generating full overview waveform, this may take a few minutes.` (Player spec) |
| `importEdlFile(type)` / `exportEdlFile(type)` / `promptDownloadMediaUrl()` / `openFiles(paths)` / `goToTimecodeDirect({time})` | argument-taking actions (menu/CLI/HTTP only) |

Every IPC/HTTP invocation is wrapped by `actionWithCatch` → `handleError({err})` (error dialog, title `Error`). In-process key bindings call the functions directly; unhandled rejections reach `electronUnhandled`.

---

## 8. Batch file list

### 8.1 Data model

```rust
struct BatchFile { path: PathBuf, name: String /* basename */ }
batch_files: Vec<BatchFile>,              // order = display and merge order
selected_batch_files: Vec<String>,        // 0..n paths; navigation uses the first (backward) / last (forward) selected path
always_concat_multiple_files: bool,       // session flag from the concat dialog
```

There is **no** per-entry duration, "done" flag, or notes field. The only per-row state is derived: `isOpen = (filePath === path)` where `filePath` passed to the list is `openedBatchPath` (= the `.llc` path if the file was opened from a project, else the media path), and `isSelected`. Entries may be media files **or** `.llc` project files (both are just paths + basename). The list is per launch (not persisted).

### 8.2 Adding

- `batchLoadPaths(newPaths, append?)`:
  - `append`: `unique = newPaths.filter(p => not already in list)`; if none → unchanged; else `selectedBatchFiles = [unique[0]]`, list = `[...existing, ...mapped]`.
  - replace: requires ≥1 path (`invariant`); `selectedBatchFiles = [newPaths[0]]`; list = mapped paths (duplicates allowed).
- Sources: the "what do you want to do" prompt (`Add the file to the batch list`, chosen automatically when another option is impossible/unwanted: `!enableAskForFileOpenAction` with several options), drag&drop onto the panel, the `mergeWithCurrentFile` option (replace with `[current, ...new]`), `alwaysConcatMultipleFiles` (replace, then concat dialog), and the concat dialog's own `openFilesDialog()` when the batch has fewer than 2 files.
- The left panel is shown (`showLeftBar`) iff `batchFiles.length > 0`.

### 8.3 Navigation / opening

- `batchFileJump(direction, alsoOpen)`: empty list → return. If nothing selected → select `batchFiles[0]`. Else take the last selected path when moving forward (first when backward), find its index; if missing → return; `next = batchFiles[index + direction]`; none (end reached) → return. Select `[next.path]`; if `alsoOpen` → `batchOpenSingleFile(next.path)`.
- `batchOpenSelectedFile()`: open the first selected.
- `onBatchFileSelect(path)` (row click): if already selected → open it; else select it. So a single click selects, a second click (or Shift+Enter) opens.
- `batchOpenSingleFile(path)`: no-op while working or when `openedBatchPath === path` (already open). Working `Loading file`, `userOpenSingleFile({path})` (handles `.llc` → media + project segments, §7.3), error text `Failed to open file`.
- Removing: `batchListRemoveFile(path)`: splice; then select the item now at the same index, else the first item, else nothing. Used by the row's × icon/context menu `Remove` and by cleanup when `closeFile` is set.
- `closeBatch` (× icon, menu File → Close batch, action): optional confirmation `Are you sure you want to close the loaded batch of files?` (when `askBeforeClose`), then empty list + selection. Does not close the open media file.
- Keyboard: `Shift+Up` previous, `Shift+Down` next, `Ctrl+Shift+Up`/`Ctrl+Shift+Down` open previous/next, `Shift+Enter` open selected (§9.1).

### 8.4 UI (`BatchFilesList`)

- Left panel, width `240` (`leftBarWidth`), `resize: horizontal`, background `var(--gray-4)`, right border `1px solid var(--gray-7)`; slides in from the left (`x: -width → 0`, spring animation / instant when reduced motion) and out on close.
- Header (right-aligned, font `.8em`): `Batch file list` + ` (N)` when non-empty; icons: wand (`Convert to supported format...` → `convertFormatBatch`), sort (`Sort items`), merge (`Merge/concatenate files...` → `concatBatch`; white icon on `primaryColor` with `.5em` radius; gets the `export-animation` bounce in simple mode), × (`Close batch` → `closeBatch`).
- Sort button: natural sort (`localeCompare(…, 'en-US', {numeric: true})`) by name; first click ascending, then toggles descending/ascending (icon `FaSortAlphaUp`/`FaSortAlphaDown`).
- Rows (`BatchFile`, drag-sortable via dnd-kit, pointer activation after 10 px, vertical only, 150 ms ease-in-out transition): font 13px, padding `.2em .2em .2em .4em`; file icon (primary text color when selected); `<index+1>.`; name in a right-to-left overflow container so the end of long names stays visible (the text itself is LTR); × icon (danger color) → remove; `title` = full path; `role="button"`, `tabIndex=-1`, click blurs. Selected ⇒ background `var(--gray-7)`; open ⇒ `border-right: .3em solid primaryColor`. Native context menu on a row: `Remove`.
- Drop target for files (§7.10).

---

## 9. Keyboard shortcuts

### 9.1 Format and defaults

`keyBindingSchema = z.object({ keys: z.string(), action: keyboardActionSchema })`. `keys` is a `+`-joined list of **`KeyboardEvent.code`** values (physical keys, layout independent), e.g. `ControlLeft+ShiftLeft+KeyZ`. Default bindings (verbatim, in order; order matters for conflict resolution):

```
ShiftLeft+Equal            addSegment
Space                       togglePlayResetSpeed
KeyK                        togglePlayNoResetSpeed
KeyJ                        reducePlaybackRate
ShiftLeft+KeyJ              reducePlaybackRateMore
KeyL                        increasePlaybackRate
ShiftLeft+KeyL              increasePlaybackRateMore
KeyZ                        timelineToggleComfortZoom
ShiftLeft+KeyZ              makeCursorTimeZero
Comma                       seekPreviousFrame
Period                      seekNextFrame
KeyC                        captureSnapshot
ControlLeft+AltLeft+KeyC    copySegmentsToClipboard
MetaLeft+AltLeft+KeyC       copySegmentsToClipboard
ShiftLeft+KeyC              captureSnapshotToClipboard
KeyI                        setCutStart
KeyO                        setCutEnd
Backspace                   removeCurrentCutpoint
KeyD                        cleanupFilesDialog
KeyB                        splitCurrentSegment
KeyR                        increaseRotation
KeyG                        goToTimecode
KeyT                        toggleStripAll
ShiftLeft+KeyT              toggleStripCurrentFilter
ArrowLeft                   seekBackwards
ControlLeft+ShiftLeft+ArrowLeft   seekBackwards2
ControlLeft+ArrowLeft       seekBackwardsPercent
MetaLeft+ArrowLeft          seekBackwardsPercent
AltLeft+ArrowLeft           seekBackwardsKeyframe
ShiftLeft+ArrowLeft         jumpCutStart
ArrowRight                  seekForwards
ControlLeft+ShiftLeft+ArrowRight  seekForwards2
ControlLeft+ArrowRight      seekForwardsPercent
MetaLeft+ArrowRight         seekForwardsPercent
AltLeft+ArrowRight          seekForwardsKeyframe
ShiftLeft+ArrowRight        jumpCutEnd
ControlLeft+Home            jumpTimelineStart
ControlLeft+End             jumpTimelineEnd
PageUp                      jumpFirstSegment
ArrowUp                     jumpPrevSegment
ShiftLeft+AltLeft+PageUp    jumpSeekFirstSegment
ShiftLeft+AltLeft+ArrowUp   jumpSeekPrevSegment
ControlLeft+ArrowUp         timelineZoomIn
MetaLeft+ArrowUp            timelineZoomIn
ShiftLeft+ArrowUp           batchPreviousFile
ControlLeft+ShiftLeft+ArrowUp   batchOpenPreviousFile
PageDown                    jumpLastSegment
ArrowDown                   jumpNextSegment
ShiftLeft+AltLeft+PageDown  jumpSeekLastSegment
ShiftLeft+AltLeft+ArrowDown jumpSeekNextSegment
ControlLeft+ArrowDown       timelineZoomOut
MetaLeft+ArrowDown          timelineZoomOut
ShiftLeft+ArrowDown         batchNextFile
ControlLeft+ShiftLeft+ArrowDown batchOpenNextFile
ShiftLeft+Enter             batchOpenSelectedFile
ControlLeft+KeyZ            undo
MetaLeft+KeyZ               undo
ControlLeft+ShiftLeft+KeyZ  redo
MetaLeft+ShiftLeft+KeyZ     redo
KeyF                        toggleFullscreenVideo
Enter                       labelCurrentSegment
KeyE                        export
ShiftLeft+Slash             toggleKeyboardShortcuts
AltLeft+ArrowUp             increaseVolume
AltLeft+ArrowDown           decreaseVolume
KeyM                        toggleMuted
```

Actions with **no** default binding are still invokable via menu/HTTP/CLI and can be bound in the dialog. Default keys are based on US QWERTY physical positions (so `Shift+Slash` is `?` on US keyboards). Note the macOS-specific alternates (`MetaLeft+…`) exist alongside `ControlLeft+…` on all platforms; there is no platform-dependent binding table. Menu accelerators (`CmdOrCtrl+O/W/,`, `Ctrl+Q`) fire only when the page left the key event unhandled (see §5).

### 9.2 Runtime matching (`useKeyboard`)

- Pure modifier keydowns (`ShiftLeft/Right`, `ControlLeft/Right`, `AltLeft/Right`, `MetaLeft/Right`) are ignored.
- Index: for every binding, each key in `keys.split('+')` maps to the binding; on a key event, candidates = bindings containing `e.code`; the **first** binding (array order) for which every modifier family matches is chosen:
  ```ts
  // whether a key binding's modifiers (e.g. both ControlLeft and ControlRight) match whether that modifier is pressed
  const modifierMatches = (modifiers: Set<string>, bindingKeys: Set<string>, pressed: boolean) => modifiers.isDisjointFrom(bindingKeys) !== pressed;
  // match = modifierMatches(controlModifiers, kbKeys, e.ctrlKey) && …(shiftModifiers, e.shiftKey) && …(altModifiers, e.altKey) && …(metaModifiers, e.metaKey)
  ```
  i.e. a binding containing any Control key requires `ctrlKey`, a binding without any Control key requires `!ctrlKey` — Left/Right are interchangeable, and extra held modifiers make the binding **not** match (except that the physical side is irrelevant). Conflict resolution is therefore "first binding in the list wins".
- Dispatch (`onKeyDown2`):
  1. `exportConfirmOpen`: `Escape` closes the export dialog (preventDefault + stopPropagation); any other action than `export` is swallowed; `export` proceeds.
  2. `Escape` (not already prevented, not while composing IME) on an element inside the app but outside a `[role="dialog"], [role="alertdialog"]` → blur the element (so shortcuts work again) and return.
  3. Only when `e.target === document.body` continue (inputs, buttons, selects, dialogs keep their keys). Clicking the video or empty areas refocuses the body.
  4. If a binding matched → run the action, `preventDefault` + `stopPropagation`; if `e.altKey` remember `altActionRef` so that the following Alt keyup is `preventDefault`ed (stops the menu/Alt accelerator on Windows/Linux).
- Keyup: the matched binding's action is looked up in `keyUpActions` (the six seek actions reset the acceleration factor to 1). Alt keyup after an alt-action is consumed (see above).
- `keyboardLayoutMap` = `navigator.keyboard.getLayoutMap()`, refreshed on window focus and when the shortcuts dialog opens; used only for display.

### 9.3 Display names

`getKeyDisplayName(code, map)`: `MetaLeft/Right` → `⌘ Cmd` / `⊞ Win` / `Meta`; otherwise `map.get(code) ?? US table ?? code`. US table: letters `KeyA..KeyZ` → `A..Z`, digits → `0..9`, `Minus -`, `Equal =`, brackets `[` `]`, `Semicolon ;`, `Quote '`, `Backquote `` ` ``, `Backslash \`, `Comma ,`, `Period .`, `Slash /`, `F1..F24`, `NumpadParenLeft (`, `NumpadParenRight )`, `PageUp PgUp`, `PageDown PgDn`, arrows `↑ ← → ↓`, `Escape Esc`, `ControlLeft/Right Ctrl`, `ShiftLeft/Right Shift`, `AltLeft/Right Alt`. Tooltips of buttons show `Title (Keys)` via `useActionTitle` (first binding of that action, formatted with `+`).

### 9.4 Keyboard shortcuts dialog (`KeyboardShortcuts.tsx`)

Radix dialog width `40em`, title `Keyboard & mouse shortcuts`, close button; Esc closes (the `toggleKeyboardShortcuts` action only opens it). Contents:
- Search box (autofocused, placeholder `Search`): filters actions by action id, display name or category (case-insensitive substring).
- Actions grouped by category (translation strings): uncategorised first (`toggleLastCommands`, `toggleKeyboardShortcuts`), then `Playback`, `Playback/preview segments only`, `Seeking`, `Segments and cut points`, `Tracks`, `Timeline/zoom operations`, `Output actions`, `Batch file list`, `Other operations` (grouping order = first appearance in the table below). Each row: optional leading cut-point button (for `jumpCutStart`, `jumpCutEnd`, `setCutStart`, `setCutEnd`), display name, small grey action id with tooltip `API action name: {{action}}` and a hammer button that closes the dialog and runs the action, the list of bindings (each rendered as key caps joined by small `+`, with a trash button titled `Remove key binding` → confirm `Are you sure?`), `No binding` when none, and a `+` button titled `Bind new key to action`.
- Extra rows per category: `Timeline/zoom operations`: `Pan timeline` — `Mouse scroll/wheel up/down`; `Seek one frame` — `<mouseWheelFrameSeekModifierKey>` + wheel; `Seek one key frame` — `<mouseWheelKeyframeSeekModifierKey>` + wheel; `Zoom in/out timeline` — `<mouseWheelZoomModifierKey>` + wheel. `Segments and cut points`: `Manipulate segments on timeline` — `<segmentMouseModifierKey>` + `Mouse click and drag`.
- `Reset` button (hidden while searching): two consecutive confirmations with the same text `Are you sure you want to reset all keyboard bindings?` → `resetKeyBindings()` (store `reset('keyBindings')`, reload).
- Stale bindings whose `action` is not a known action are deleted automatically when the dialog opens (logged `Auto deleting N invalid key binding(s)`).
- Bind dialog (`CreateBinding`): title `Bind new key to action`, `Action: <name>`, `Please press your desired key combination. Make sure it doesn't conflict with any other binding or system hotkeys.`, captures `keydown` on the document (`e.preventDefault(); e.stopPropagation()`), accumulating pressed `code`s (unique, in press order). `fixKeys(keys)`: `uniq`; must contain exactly one non-modifier key, else `[]` (invalid); output order = modifiers first (Shift, Ctrl, Alt, Meta order) then the key sorted. Shows `Combination is invalid` when keys were pressed but the combination is invalid; an `ESC` button adds `Escape` (until pressed); `Start over` clears; `Save` (primary) disabled when invalid. On save the stored string is `keysDown.join('+')` (press order, **not** the normalised order). If an existing binding has the identical `keys` string → confirm `Combination is already bound to "{{alreadyBoundKey}}". Do you want to replace the existing binding?` (button `Replace`); confirm replaces (removes the old one), cancel aborts. Two bindings with the same physical keys but different strings (e.g. `KeyC+ShiftLeft` vs `ShiftLeft+KeyC`) are both stored; the earlier one wins at runtime.

Action names (translation key) and categories, in dialog order:

| category | action → name |
|---|---|
| — | `toggleLastCommands` → `Last ffmpeg commands`; `toggleKeyboardShortcuts` → `Keyboard & mouse shortcuts` |
| Playback | `togglePlayResetSpeed` → `Play/pause`; `togglePlayNoResetSpeed` → `Play/pause (no reset speed)`; `play` → `Play`; `pause` → `Pause`; `increasePlaybackRate` → `Speed up playback`; `reducePlaybackRate` → `Slow down playback`; `increasePlaybackRateMore` → `Speed up playback more`; `reducePlaybackRateMore` → `Slow down playback more`; `increaseVolume` → `Increase audio volume`; `decreaseVolume` → `Decrease audio volume`; `toggleMuted` → `Mute preview`; `reloadFile` → `Reload current media`; `html5ify` → `Convert to supported format`; `makeCursorTimeZero` → `Make cursor time zero` |
| Playback/preview segments only | `togglePlayOnlyCurrentSegment` → `Play current segment once`; `toggleLoopOnlyCurrentSegment` → `Loop current segment`; `toggleLoopStartEndOnlyCurrentSegment` → `Loop beginning and end of current segment`; `togglePlaySelectedSegments` → `Play selected segments in order`; `toggleLoopSelectedSegments` → `Loop selected segments in order` |
| Seeking | `seekPreviousFrame` → `Step backward 1 frame`; `seekNextFrame` → `Step forward 1 frame`; `seekBackwards` → `Backward seek`; `seekForwards` → `Forward seek`; `seekBackwards2` → `Backward seek (longer)`; `seekForwards2` → `Forward seek (longer)`; `seekBackwards3` → `Backward seek (longest)`; `seekForwards3` → `Forward seek (longest)`; `seekBackwardsKeyframe` → `Seek previous keyframe`; `seekForwardsKeyframe` → `Seek next keyframe`; `seekBackwardsPercent` → `Seek backward 1% of timeline at current zoom`; `seekForwardsPercent` → `Seek forward 1% of timeline at current zoom`; `jumpCutStart` → `Jump to current segment's start time`; `jumpCutEnd` → `Jump to current segment's end time`; `jumpTimelineStart` → `Jump to start of video`; `jumpTimelineEnd` → `Jump to end of video`; `goToTimecode` → `Seek to timecode` |
| Segments and cut points | `addSegment` → `Add cut segment`; `removeCurrentCutpoint` → `Remove current segment cutpoint`; `removeCurrentSegment` → `Remove current segment`; `setCutStart` → `Start current segment at current time`; `setCutEnd` → `End current segment at current time`; `labelCurrentSegment` → `Label current segment`; `editCurrentSegmentTags` → `Edit current segment tags`; `splitCurrentSegment` → `Split segment at cursor`; `focusSegmentAtCursor` → `Focus segment at cursor`; `selectSegmentsAtCursor` → `Select segments at cursor`; `duplicateCurrentSegment` → `Duplicate current segment`; `jumpPrevSegment` → `Jump to previous segment`; `jumpSeekPrevSegment` → `Jump & seek to previous segment`; `jumpNextSegment` → `Jump to next segment`; `jumpSeekNextSegment` → `Jump & seek to next segment`; `jumpFirstSegment` → `Jump to first segment`; `jumpSeekFirstSegment` → `Jump & seek to first segment`; `jumpLastSegment` → `Jump to last segment`; `jumpSeekLastSegment` → `Jump & seek to last segment`; `reorderSegsByStartTime` → `Reorder segments by start time`; `invertAllSegments` → `Invert all segments on timeline`; `fillSegmentsGaps` → `Fill gaps between segments`; `shiftAllSegmentTimes` → `Shift all segments on timeline`; `alignSegmentTimesToKeyframes` → `Align segment times to keyframes`; `createSegmentsFromKeyframes` → `Create segments from keyframes`; `createFixedDurationSegments` → `Create fixed duration segments`; `createNumSegments` → `Create num segments`; `createFixedByteSizedSegments` → `Create byte sized segments`; `createRandomSegments` → `Create random segments`; `detectBlackScenes` → `Detect black scenes`; `detectSilentScenes` → `Detect silent scenes`; `detectSceneChanges` → `Detect scene changes`; `shuffleSegments` → `Shuffle segments order`; `combineOverlappingSegments` → `Combine overlapping segments`; `combineSelectedSegments` → `Combine selected segments` (uncategorised!); `clearSegments` → `Clear all segments`; `toggleSegmentsList` → `Show sidebar`; `selectOnlyCurrentSegment` → `Select only this segment`; `toggleCurrentSegmentSelected` → `Toggle current segment selected`; `deselectAllSegments` → `Deselect all segments`; `selectAllSegments` → `Select all segments`; `selectAllMarkers` → `Select all markers`; `selectSegmentsByLabel` → `Select segments by label`; `selectSegmentsByExpr` → `Select segments by expression`; `labelSelectedSegments` → `Label selected segments`; `invertSelectedSegments` → `Invert selected segments`; `removeSelectedSegments` → `Remove selected segments`; `mutateSegmentsByExpr` → `Edit segments by expression` |
| Tracks | `toggleStreamsSelector` → `Edit tracks / metadata tags`; `extractAllStreams` → `Extract all tracks`; `showStreamsSelector` → `Edit tracks / metadata tags`; `showIncludeExternalStreamsDialog` → `Include more tracks from other file` |
| Timeline/zoom operations | `timelineZoomIn` → `Zoom in timeline`; `timelineZoomOut` → `Zoom out timeline`; `timelineToggleComfortZoom` → `Toggle zoom between 1x and a calculated comfortable zoom level` |
| Output actions | `export` → `Export segment(s)`; `captureSnapshot` → `Capture snapshot`; `captureSnapshotAsCoverArt` → `Set current frame as cover art`; `captureSnapshotToClipboard` → `Capture snapshot to clipboard`; `exportYouTube` → `Start times as YouTube Chapters`; `extractCurrentSegmentFramesAsImages` → `Extract frames from current segment as image files`; `extractSelectedSegmentsFramesAsImages` → `Extract frames from selected segments as image files`; `cleanupFilesDialog` → `Delete source file`; `convertFormatBatch` → `Batch convert files to supported format`; `convertFormatCurrentFile` → `Convert current file to supported format`; `fixInvalidDuration` → `Fix incorrect duration`; `decimate` → `Decimate video` |
| Batch file list | `batchPreviousFile` → `Previous file`; `batchOpenPreviousFile` → `Open previous file`; `batchNextFile` → `Next file`; `batchOpenNextFile` → `Open next file`; `batchOpenSelectedFile` → `Open selected file`; `closeBatch` → `Close batch`; `concatBatch` → `Merge/concatenate files` |
| Other operations | `toggleKeyframeCutMode` → `Cut mode`; `toggleCaptureFormat` → `Capture frame format`; `toggleStripAudio` → `Keep or discard audio tracks`; `toggleStripVideo` → `Keep or discard video tracks`; `toggleStripSubtitle` → `Keep or discard subtitle tracks`; `toggleStripThumbnail` → `Keep or discard thumbnail tracks`; `toggleStripAll` → `Keep or discard all tracks`; `toggleStripCurrentFilter` → `Toggle tracks using current filter`; `increaseRotation` → `Change rotation`; `setStartTimeOffset` → `Set custom start offset/timecode`; `undo` → `Undo`; `redo` → `Redo`; `copySegmentsToClipboard` → `Copy selected segments times to clipboard`; `toggleWaveformMode` → `Show waveform`; `generateOverviewWaveform` → `Load overview`; `toggleShowThumbnails` → `Show thumbnails`; `toggleShowKeyframes` → `Show keyframes`; `readAllKeyframes` → `Read all keyframes`; `toggleFullscreenVideo` → `Toggle full screen video` (hard-coded English, not translated); `toggleSettings` → `Settings`; `toggleDarkMode` → `Toggle dark mode`; `openSendReportDialog` → `Report an error`; `openFilesDialog` → `Open`; `openDirDialog` → `Open folder`; `closeCurrentFile` → `Close current file`; `quit` → `Quit LosslessCut` |

Not in the dialog (argument-taking, not bindable): `goToTimecodeDirect`, `importEdlFile`, `exportEdlFile`, `promptDownloadMediaUrl`, `openFiles`.

### 9.5 Mouse wheel / trackpad (settings `mouseWheel*ModifierKey`, `wheelSensitivity`, `invertTimelineScroll`)

Wheel events on the video area and timeline → `normalizeWheel` (pixel deltas; `deltaMode` lines ×40, pages ×800) → `getTimelineWheelAction`:

```ts
const getZoomAction = (delta, factor = 1) => delta === 0 ? {type:'none'} : {type:'zoom', amount: -delta * wheelSensitivity * 0.4 * factor};
if (isPinch) return getZoomAction(pixelY, 5);                       // ctrlKey set but ctrl not physically held (trackpad pinch)
if (isPressed(mouseWheelZoomModifierKey)) return getZoomAction(mod === 'shift' && pixelY === 0 ? pixelX : pixelY);
const delta = pixelX + pixelY; if (delta === 0) return {type:'none'};
const direction = invertTimelineScroll ? 1 : -1; const unit = direction * delta > 0 ? 1 : -1;
if (isPressed(mouseWheelFrameSeekModifierKey)) return {type:'frameSeek', direction: unit};
if (isPressed(mouseWheelKeyframeSeekModifierKey)) return {type:'keyframeSeek', direction: unit};
return {type:'seek', amount: direction * delta * wheelSensitivity * 0.2};
```
`zoom` → `zoomRel(amount)`; `frameSeek` → one-frame step; `keyframeSeek` → nearest keyframe; `seek` → `seekRel(amount)`. Wheel up (negative delta) always zooms in. Pinch detection tracks the real ctrl state via captured key/pointer events (unknown ⇒ treated as held, i.e. not a pinch). `segmentMouseModifierKey` (default `shift`) is the modifier for moving/resizing segments by mouse (Segments/Player spec).

---

## 10. Theming and layout

### 10.1 Theme model

- `theme ∈ {dark, light, system}` (default `dark`). Main sets `nativeTheme.themeSource = theme` (so `prefers-color-scheme` follows the forced theme) and the window background (`#333` dark / `#fff` light).
- `darkMode = theme === 'system' ? systemPrefersDark : theme === 'dark'`.
- Root `<div id="app-root" class="dark-theme? no-animations?">` with inline `color: var(--gray-12); background: var(--gray-1); color-scheme: only dark | only light; display:flex; flex-direction:column; height:100vh; transition: background .5s`. Radix `<Theme appearance={darkMode ? 'dark' : 'light'} accentColor="cyan">`. SweetAlert container also gets `dark-theme` when dark.
- The Radix color scales are imported for both modes; dark values apply under `.dark, .dark-theme`. Palette (Radix Colors 3.0.0, exact sRGB hex):

| scale | light | dark |
|---|---|---|
| gray 1..12 | `#fcfcfc #f9f9f9 #f0f0f0 #e8e8e8 #e0e0e0 #d9d9d9 #cecece #bbbbbb #8d8d8d #838383 #646464 #202020` | `#111111 #191919 #222222 #2a2a2a #313131 #3a3a3a #484848 #606060 #6e6e6e #7b7b7b #b4b4b4 #eeeeee` |
| cyan 1..12 | `#fafdfe #f2fafb #def7f9 #caf1f6 #b5e9f0 #9ddde7 #7dcedc #3db9cf #00a2c7 #0797b9 #107d98 #0d3c48` | `#0b161a #101b20 #082c36 #003848 #004558 #045468 #12677e #11809c #00a2c7 #23afd0 #4ccce6 #b6ecf7` |
| red 9 / 11 | `#e5484d` / `#ce2c31` | `#e5484d` / `#ff9592` |
| orange 9 / 10 | `#f76b15` / `#ef5f00` | `#f76b15` / `#ff801f` |
| green 11 | `#218358` | `#3dd68c` |

Semantic colors (`colors.ts`): `primaryColor = var(--cyan-9)`, `primaryTextColor = var(--cyan-11)`, `dangerColor = var(--red-11)`, `warningColor = var(--orange-9)`, `saveColor = var(--green-11)`, `controlsBackground = var(--gray-4)` (top bar, bottom bar, batch panel), `timelineBackground = var(--gray-2)`, `darkModeTransition = 'background .5s'`. Alpha scales (`black-a1..a12` = rgba(0,0,0,.025,.05,.1,.15,.2,.3,.4,.5,.6,.7,.8,.9); `white-a*` same with white [INFERENCE from Radix Colors 3.0.0]): dialog overlay `black-a9` (dark: `black-a8`), dialog content background `white-a11` (dark: `black-a4`), borders `black-a2/3` (dark `white-a3/4`), working overlay `white-a4` / dark `black-a4`, loader box `black-a6`. Fonts: `Open Sans, Noto Sans SemiCondensed, Noto Sans, sans-serif`, 16px. `kbd` style: gray-11 text on gray-4, 1px gray-8 border, 3px radius, 11px. The `.no-user-select` wrapper disables text selection outside inputs/textareas. Reduced motion: root class `no-animations` disables all CSS transitions/animations; motion library `reducedMotion` config; confetti disabled; spring replaced by `{duration: 0}`.

Segment colors: `getSegColor(index).desaturate(preferStrongColors ? 0.2 : 0.6)` (Segments spec for the palette); buttons in the segment list use `.desaturate(0.3).lightness(darkMode ? 45 : 55)`.

### 10.2 Window layout regions (top → bottom)

```
┌ TopMenu (controlsBackground, padding .3em, flex, wrap) ──────────────────────────────┐
│ [Tracks (n/m)] [filter] [Filter tracks] …… [Working dir set/unset] [format select] [lock] [export mode] [🌙/☀] [⚙] │
├ middle row (flexGrow 1, overflow hidden) ────────────────────────────────────────────┤
│ │ BatchFilesList (240px, when batch non-empty) │ video container (relative, flex 1) │ SegmentList (220px, when showRightBar && file open) │
├ bottom (controlsBackground, flexShrink 0) ───────────────────────────────────────────┤
│ Timeline (waveform/thumbnails/keyframes/segments)                                       │
│ BottomBar: row 1 transport controls; row 2 mode/toggles/timecode/export                 │
└───────────────────────────────────────────────────────────────────────────────────────┘
```

- **TopMenu**: `Tracks (numStreamsToCopy/numStreamsTotal)` button (opens tracks dialog) — only with a file; filter button (re-apply current tracks filter, only while a filter is set) and `Filter tracks` button; working directory button (`Working dir set`/`Working dir unset`, opens `OutDirSelector`); output format `<select>` (`OutputFormatSelect`, max width 100px); lock/unlock output format icon (`Lock/unlock output format`, advanced mode only, when a custom format is selected or locked: toggles `outFormatLocked` between the current format and undefined); `ExportModeButton` (`Export mode`: `Separate files`, `Merge cuts`, `Merge & Separate`, `Segments to chapters`, 140px); dark-mode toggle (advanced only, `Toggle dark mode`); settings gear (`Settings`).
- **Middle**: the video container is the only region that goes fullscreen. Inside it: `<video class="video">` (`objectFit: videoFit`, native controls hidden, subtitle `<track>` rendered from the active subtitle), the FFmpeg-assisted player canvas when enabled (§7.7), the big waveform (`bigWaveformEnabled`), the compat-player overlay (top-left), and bottom-right controls: `VolumeControl` (with mute toggle), `PlaybackStreamSelector` (shown when there are video streams, audio streams, or subtitles while not in compat mode), and the `Show sidebar` hamburger icon when the segment list is hidden. The no-file drop zone replaces all that when no file is open.
- **BottomBar**: row 1 (transport): [waveform / thumbnails / keyframes toggles — advanced] … [jump to start, prev-segment chip, jump-to-cut-start — advanced] `set start` button [start time input — advanced] `prev keyframe` [frame back — advanced] **play/pause** [frame forward — advanced] `next keyframe` [end time input — advanced] `set end` button [jump-to-cut-end, next-segment chip, jump to end — advanced] …. Row 2: `InvertCutModeButton` (yin-yang), `SimpleModeButton` (baby icon, `Toggle advanced view`) with text label in simple mode, [advanced: zoom label `Nx` (click = comfort zoom), zoom select (`Zoom`, `Zoom Nx`, options `zoomOptions`), playback rate `x.x`, FPS `change FPS` control + effective fps, rotation button (`Set output rotation. Current: <N°|Don't modify>`)], timecode display `HH:MM:SS.mmm` + `<frames>f` (+ `<pct>%` when zoomed), [advanced: trash icon `Close file and clean up`], camera (`Capture frame`) when video [+ capture format button, advanced], play-selected toggle, export-confirm warning triangle + toggle (toggle only when `!simpleMode || !exportConfirmEnabled`), `ExportButton` (`Export`/`Export selection`, bouncing animation in simple mode).
- Resizable panels: batch panel `resize: horizontal` (CSS); the segment list receives a fixed `width` prop (220) [the SegmentList's own resizing, if any, belongs to the Segments spec]. Keyboard `toggleSegmentsList` hides/shows the right panel; its header has a `Close sidebar` button.

### 10.3 Simple mode vs advanced view

`simpleMode` (default **true**) is a persisted setting toggled by the baby icon (`SimpleModeButton`, bottom bar and no-file screen) with a toast. Hidden in simple mode: waveform/thumbnails/keyframes toggles, jump/seek chips and jump-to-start/end/cut-start/cut-end buttons, cut time inputs, frame-step buttons, zoom controls, playback-rate/FPS display and change-FPS, rotation button, cleanup trash button, capture-format button, export-confirm toggle (only shown when the confirm screen is off), the dark-mode button, the output-format lock button, the segment-list "change segment order" and "label segment" buttons, the "advanced" rows in Settings (the Settings dialog's `showAdvancedSettings` initial value), advanced options in the export dialog (`showAdvanced = !simpleMode`), extra template variables and the sanitize toggle in the file-name editor, some concat-dialog options. Extra in simple mode: bouncing `export-animation` on the Export button and the batch merge icon, confetti after export/snapshot, and when labeling a segment that has only a start time, `suggestedEnd = min(start + 10, fileDuration)` is proposed (Segments spec). The Settings dialog always exposes `Show advanced settings` independently of `simpleMode`.

### 10.4 Fullscreen video

`toggleFullscreenVideo` (key `F`, double-click on the video): `screenfull.toggle(videoContainer, {navigationUI: 'hide'})` — only the middle container, so top bar, timeline, bottom bar, batch and segment panels are not visible; a thin red progress line (`height: .1em`, `var(--red-9)`, width = `calculateTimelinePercent(playerTime, fileDuration)`) is drawn at the bottom of the container while fullscreen. The `<video>` is blurred on focus capture so keyboard shortcuts (which require focus on `document.body`) keep working in fullscreen. The menu item View → Toggle Full Screen is Electron's window fullscreen (different).

### 10.5 Dialog styling

Dialogs are centered (`top/left 50%`, translate −50 %), `max-width: 90vw`, `max-height: 85vh`, `overflow: auto`, padding `1.7em`, border-radius `.5em`, `backdrop-filter: blur(2em)`, title `1.3em` weight 500 with bottom border, overlay fade 500 ms, content scale/fade 150 ms (`cubic-bezier(0.16,1,0.3,1)`). Button row right-aligned (Windows: `direction: rtl` → visually reversed order). Primary buttons: white on `primaryColor`, border `primaryTextColor`. Close button top-right (`Close`).

---

## 11. Notifications, reports, logs, updates, links

### 11.1 Toast and OS notification rules — see §7.12. Toasts fire unless `hideNotifications === 'all'`; `errorToast` ignores that setting.

### 11.2 Document title — §7.11.

### 11.3 Progress bar — taskbar overlay via `setProgressBar(progress ?? -1)`.

### 11.4 "Send problem report" (`reporting.tsx`; menu Help → Report an error, action `openSendReportDialog`, the `Report` button of export/merge failure dialogs, FFmpeg startup failures)

A SweetAlert (not Radix, so it works even if the React tree is broken): title `Send problem report`, close button only, HTML body:
- Store builds: `Please send us an email where you describe what you were doing.` + `losslesscut@mifi.no` (mailto link).
- Otherwise: `If you're having a problem or question about LosslessCut, please first check the links in the <b>Help</b> menu. If you cannot find any resolution, you may ask a question in <span>GitHub discussions</span> or on <span>Discord.</span>` (links: `/go/discussions`, `/go/discord`) and `If you believe that you found a bug in LosslessCut, you may <span>report a bug</span>.` (`/go/bug-report`).
- `Include the following text:` + copy-to-clipboard button; non-store: `You might want to redact any sensitive information like paths.` (small).
- Editable monospace block containing: optional message line, `err.stack` or `String(err)` (or `No error occurred.`), blank line, `App state:`, then pretty JSON:
  ```rust
  struct Report {
      err: Option<ExecaErrorInfo>,   // only for execa errors: code, isTerminated, failed, timedOut, isCanceled, exitCode, signal, signalDescription
      state: JsonValue,              // App: all settings except keyBindings + ffmpegVersion + filePath, fileFormat, externalFilesMeta, mainStreams, copyStreamIdsByFile, cutSegments [{start,end}], mainFileFormat, rotation, shortestFlag, effectiveExportMode (concat: + reportState)
      appPath: String, platform: String, arch: String, version: String, isWindowsStoreBuild: bool, isMasBuild: bool,
  }
  ```
Nothing is sent automatically; the user copies the text.

### 11.5 Last ffmpeg commands (`LastCommands.tsx`, menu Tools → Last ffmpeg commands, action `toggleLastCommands`)

Dialog width `200em` (clamped to 90vw), title `Last ffmpeg commands`, description `The last executed ffmpeg commands will show up here after you run operations. You can copy them to clipboard and modify them to your needs before running on your command line.`. Entries newest first: copy button, local time `HH:mm:ss`, command line (monospace, `white-space: pre`). `Clear` button empties the log. Logging is per launch (not persisted). Command formatting (`getFfCommandLine('ffmpeg', args)`): `ffmpeg ` + args shell-escaped — Windows: quote with `"` when containing whitespace or `"&<>^|`, doubling inner quotes; other OS: quote with `'` when containing anything other than `[\w-]`, inner quotes as `'\''`. Only `ffmpeg` (not `ffprobe`) invocations that go through `appendFfmpegCommandLog` are logged (export, merge, html5ify, fix duration, decimate, extraction, frame capture, scene detection, …).

### 11.6 Update checker

Runs **once per launch**, at the end of `init()` (after the window was created and the language set — the `await` blocks the rest of init, not the window), only if `!hasDisabledNetworking() && enableUpdateCheck && !isStoreBuild`. There is no interval and no manual check.

```
GET https://losslesscut.app/go/latest-release   (redirects to https://api.github.com/repos/mifi/lossless-cut/releases/latest)
headers: accept: application/vnd.github+json, X-GitHub-Api-Version: 2022-11-28
!response.ok ⇒ throw Error(`HTTP ${status}`)
body.tag_name → strip leading /^v?/ → newestVersion
return semver.lt(app.getVersion(), newestVersion) ? newestVersion : undefined
errors → log 'Failed to check github version', return undefined (no user-visible error); no explicit timeout
```

If a newer version is found: a top-level menu `New version!` with item `Download {{version}}` opening `https://github.com/mifi/lossless-cut/releases/tag/v<version>`. Nothing else (no toast, no download). The check result is not persisted.

### 11.7 What's new dialog (`WhatsNew.tsx`)

On mount: `initialLastAppVersion` = stored `lastAppVersion` (default: current version), then `lastAppVersion = appVersion`. Shows (default-open Radix dialog, width 60em, title `What's new in LosslessCut?`) when `initialLastAppVersion !== appVersion` and there is at least one matching entry in the bundled `versions.json` (list of `{version, highlightsMd?}`): versions `v` with `semver.gt(v, initialLastAppVersion) && semver.lte(v, appVersion)`, each with platform-filtered highlights (`filterHighlightsForPlatform`: list items `- (Windows) …`, `- (macOS) …`, `- (Linux) …`, `- (Microsoft Store) …`, `- (Mac App Store) …` are kept only for the current platform; indented continuation lines follow their item; a version whose highlights become empty is dropped), sorted newest first. Per version: heading `v<version>` (hidden on MAS when there is exactly one version), buttons `All release notes` (`getReleaseUrl(version)`) and `All code changes` (`https://github.com/mifi/lossless-cut/compare/v<prev>...v<version>`, prev = next-older matching version or `initialLastAppVersion`), then the markdown (inline `code` gets the `highlighted` class). Close button. Versions in 3.70.3's `versions.json`: 3.64.0 (no highlights), 3.66.1, 3.67.0, 3.67.1, 3.67.2, 3.68.0, 3.69.0, 3.70.0, 3.70.1, 3.70.2, 3.70.3 (highlights reproduced in Appendix B).

### 11.8 About panel — §5. `appName = 'LosslessCut'`, `copyrightYear = 2026`.

### 11.9 Network requests made by the app (complete list)

1. Update check (§11.6) — GitHub API via `losslesscut.app/go/latest-release`.
2. `loadMifiLink()` → `GET https://losslesscut.mifi.no/config.json` (via `ky`), once per launch, only `!isStoreBuild && !hasDisabledNetworking()`; the JSON `{loadUrl?, targetUrl?}` renders an iframe on the no-file screen (§7.10). Failures are silent.
3. `checkAppPath()` (BottomBar mount): store-clone detection for Store builds only — Windows Store: the app path segment after `WindowsApps/` must start with `57275mifi.no.LosslessCut_`; other store builds: `document.title` must contain `LosslessCut`. Otherwise it calls `https://losslesscut-analytics.mifi.no/<payload.length>/<base64(payload)>` (`payload` = `msstore-app-id:<segment>` or `store-app-title:<title>`) and shows the response `{invalid, title, text}` as a 60 s error toast when `invalid`. Non-store builds make no request.
4. `downloadMediaUrl` (user-initiated ffmpeg download), `openExternal` links.
No usage analytics, crash reporting or telemetry of any other kind exist.

### 11.10 Links

```ts
githubUrl = 'https://github.com/mifi/lossless-cut'
supportEmail = 'losslesscut@mifi.no'
discordInviteUrl = 'https://discord.gg/fhnEREfUJ3'
websiteUrl = 'https://losslesscut.app'
homepageUrl = 'https://losslesscut.app/'
getReleaseUrl(v) = `${githubUrl}/releases/tag/v${v}`
compareReleasesUrl(a,b) = `${githubUrl}/compare/v${a}...v${b}`
getAppLinkUrl(name) = `https://losslesscut.app/go/${name}`
appLinkTargets = {
  usage: '/docs/getting-started#your-first-cut', faq: '/docs/faq', troubleshooting: '/docs/troubleshooting',
  'file-name-template': '/docs/file-name-template',
  'select-segments-by-expression': '/docs/expressions#select-segments-by-expression',
  'edit-segments-by-expression': '/docs/expressions#edit-segments-by-expression',
  'select-tracks-by-expression': '/docs/expressions#select-tracks-by-expression',
  'privacy-policy': '/privacy-policy',
  licenses: `${githubUrl}/releases/latest/download/licenses.txt`,
  'latest-release': 'https://api.github.com/repos/mifi/lossless-cut/releases/latest',
  discussions: `${githubUrl}/discussions`, 'bug-report': `${githubUrl}/issues`,
  'feature-request': `${githubUrl}/issues/new?template=3-feature.yml`,
  thanks: 'https://mifi.no/thanks/', discord: discordInviteUrl,
}
```
Hard-coded URLs elsewhere: FFmpeg access help `https://github.com/mifi/lossless-cut/issues/1114`; `discordUrl`, `discussionsUrl`, `publicBugReportUrl`, `exportedFileNameTemplateHelpUrl`, `selectSegmentByExpressionHelpUrl`, `editSegmentByExpressionHelpUrl`, `changeEnabledStreamsExpressionHelpUrl` are the `/go/` forms.

---

## 12. Internationalisation

- Library: i18next (+`i18next-fs-backend` in main and renderer, `react-i18next`). Options: `fallbackLng: 'en'`, `keySeparator: false`, `nsSeparator: false` (keys are whole English sentences), namespace `translation`, interpolation `escapeValue: false` (renderer). Missing keys fall back to English.
- Language choice: config `language` (`null`/absent ⇒ system language). Initial detection = `app.getLocale()` (Electron locale code) → `mapLang` (Weblate folder codes): `de-AT/CH/DE/LI→de`; `es-419/AR/CL/CO/CR/ES/HN/MX/PE/US/UY/VE→es`; `fr-CA/CH/FR→fr`; `nb,no→nb_NO`; `zh,zh-CN→zh_Hans`; `zh-TW,zh-HK→zh_Hant`; `pt-BR→pt_BR`; `pt-PT→pt`; `it-CH,it-IT→it`; otherwise unchanged.
- Switching: Settings → `App language` → `language` persisted → renderer `i18n.changeLanguage(language ?? undefined)` and IPC `setLanguage` → main `changeLanguage` → main i18next `changeLanguage`, `updateMenu()` (rebuilds the native menu), `app.setAboutPanelOptions(...)`. Errors are logged (`Failed to set language`). No restart needed.
- Selectable languages (`langNames`, key → native name; `sv` is intentionally commented out): `en` English, `cs` Čeština, `de` Deutsch, `es` Español, `fr` Français, `it` Italiano, `nl` Nederlands, `nb` Norsk (bokmål), `nn` Norsk (nynorsk), `pl` Polski, `pt` Português, `pt-BR` Português do Brasil, `sl` Slovenščina, `sk` Slovenčina, `fi` Suomi, `ru` Русский, `uk` Українська, `tr` Türkçe, `vi` Tiếng Việt, `ja` 日本語, `zh-TW` 繁體中文, `zh-CN` 简体中文, `ko` 한국어, `ta` தமிழ், `lt` Lietuvių, `hu` Magyar. (The repo also ships folders `ar eo et fa he id ro si sr` which are not selectable.)
- Locale files: `<locales root>/<mapped lang>/translation.json` where the root is `--locales-path` if given, else `<resourcesPath>/locales` when packaged, else `./locales` in dev. `addPath` (`…/<lang>/translation.missing.json`) is configured but saving is disabled.
- Main and renderer run separate i18next instances with the same options; the menu, about panel and the quit confirmation use the main instance.
- Not translated (literal English): the `Yes`/`No` quit buttons, `App language`, `Search` placeholder, `Toggle full screen video` action name, `Numpad…` etc. key names.

---

## 13. Differential test surface

Pure functions that can run without Electron/DOM (or with trivially injectable `app`), suitable for generating JSON fixtures from the TS and comparing against the Rust port:

| name | file | signature | depends on |
|---|---|---|---|
| `parseSettingsJson` | `src/main/util.ts` | `(settingsJson: string) => SafeParseReturnType<{…partial Config}>` — JSON5 parse + `configSchema.partial().strict()` | zod, json5, `langNames` |
| `resolveCliFileArgs` | `src/main/util.ts` | `(args: string[], cwd: string) => string[]` | `path` |
| `parseCliKeyboardActionArgs` | `src/main/util.ts` | `(action: string, rawArgs: unknown[], cwd: string) => unknown[]` (throws on bad JSON5) | json5, zod |
| `isRequestAllowed` | `src/main/httpServerUtil.ts` | `({host?: string, origin?: string, port: number}) => boolean` | — |
| `devirtualizePath` | `src/main/devirtualizePath.ts` | `(path: string) => string` (needs `process.windowsStore`, `LOCALAPPDATA`, `app.getPath('appData')`) | fs `existsSync` |
| `configSchema` (parse) | `src/common/types.ts` | `zod` schema; `safeParse(json)` for any config object | zod, `langNames` |
| `keyBindingSchema`, `keyboardActionSchema`, `openFilesActionArgsSchema`, `ffmpegHwAccelSchema`, `captureFormatSchema`, `timecodeFormatSchema`, `avoidNegativeTsSchema`, `modifierKeySchema`, `preserveMetadataSchema`, `waveformModeSchema`, `enableImportChaptersSchema` | `src/common/types.ts` | zod schemas | zod |
| `defaults` + `defaultKeyBindings` | `src/main/configStore.ts` | the literal objects (needs `app.getVersion()` for `lastAppVersion`) | — |
| legacy key-binding migration map | `src/main/configStore.ts` | `keysOrig: string[] → newKeys string` (map + aliases) | — |
| `mapLang` | `src/common/i18n.ts` | `(lng: ElectronLanguageKey) => string` | — |
| `langNames` | `src/common/i18n.ts` | constant object | — |
| `appLinkTargets`, `getAppLinkUrl`, `getReleaseUrl`, `compareReleasesUrl` | `src/common/websiteUrls.ts`, `src/common/constants.ts` | string builders | — |
| `getFfCommandLine` / `escapeCliArg` | `src/main/ffmpeg.ts` | `(cmd: 'ffmpeg'\|'ffprobe', args: readonly string[]) => string` | `isWindows` |
| `getHwaccelArgs`, `formatFfmpegNumber`, `parseFfprobeDuration` | `src/common/util.ts` | see §7 | — |
| `getOutDir`, `getOutPath`, `getSuffixedFileName`, `getSuffixedOutPath`, `getDownloadMediaOutPath`, `getFileDir` | `src/renderer/src/util.ts` | path builders | `path` |
| `getExtensionForFormat`, `getOutFileExtension` | `src/renderer/src/util.ts` | `(format)` / `({isCustomFormatSelected?, outFormat, filePath}) => string` | `path.extname` |
| `resolvePathIfNeeded` | `src/renderer/src/util.ts` | `(p) => isAbsolute(p) ? p : resolve(p)` | `path` |
| `findExistingHtml5FriendlyFile` | `src/renderer/src/util.ts` | `(fp, cod) => Promise<{path, usingDummyVideo}\|undefined>` (reads a directory; the suffix-priority part is pure and worth extracting) | fs |
| `getHtml5ifiedPath` | `src/renderer/src/util.ts` | `(cod, fp, type) => path` | `isMac` |
| `isDurationValid` | `src/renderer/src/segments.ts` | `(d?: number) => boolean` | — |
| `calcShouldShowWaveform`, `calcShouldShowKeyframes` | `src/renderer/src/util.ts` | `(zoomedDuration?) => boolean` (`< ffmpegExtractWindow*8 = 480 s`) | constants |
| `splitKeyboardKeys`, `shiftModifiers`, `controlModifiers`, `altModifiers`, `metaModifiers`, `allModifiers` | `src/renderer/src/util.ts` | constants / `keys.split('+')` | — |
| `modifierMatches` | `src/renderer/src/hooks/useKeyboard.ts` | `(modifiers: Set<string>, bindingKeys: Set<string>, pressed: boolean) => boolean` | — |
| binding lookup | `src/renderer/src/hooks/useKeyboard.ts` | `(keyBindings, code, {ctrl, shift, alt, meta}) => KeyBinding \| undefined` (the `find` in `handleKeyEvent`; extract to test) | `modifierMatches` |
| `fixKeys` | `src/renderer/src/components/KeyboardShortcuts.tsx` | `(keys: string[]) => string[]` (uniq, exactly one non-modifier, modifier order) | lodash `uniq`, `orderBy` |
| `getKeyDisplayName`, `formatKeybinding`, `getMetaKeyName`, `keyCodeToDisplayName` | `src/renderer/src/util.ts` | `(code, keyboardLayoutMap?) => string\|undefined` | `isMac`, `isWindows`, i18n |
| `getModifierKeyNames`, `getModifier` | `src/renderer/src/hooks/useTimelineScroll.ts` | `() => {ctrl, shift, alt, meta}` / `(ModifierKey) => string` | i18n, platform |
| `getTimelineWheelAction` | `src/renderer/src/timelineWheel.ts` | `({pixelX, pixelY, modifiers, isPinch, wheelSensitivity, mouseWheelZoomModifierKey, mouseWheelFrameSeekModifierKey, mouseWheelKeyframeSeekModifierKey, invertTimelineScroll}) => WheelAction` | — |
| `normalizeWheel` | `src/renderer/src/hooks/normalizeWheel.ts` | `(WheelEvent-like) => {spinX, spinY, pixelX, pixelY}` | — |
| `getEnableImportChaptersOptions` | `src/renderer/src/util.ts` | `() => {always, ask, never}` | i18n |
| `setDocumentTitle` parts | `src/renderer/src/util.ts` | title string builder `(filePath?, working?, progress?)` | `isStoreBuild`, `appVersion` |
| `calculateTimelinePos`, `calculateTimelinePercent` | `src/renderer/src/util.ts` | `(time?, fileDuration?) => number\|undefined` / percent string | — |
| `filenamify` | `src/renderer/src/util.ts` | `(name) => name` replacing `[^\p{L}\p{N} ._-]` with `_` | — |
| `checkFileSizes` | `src/renderer/src/util.ts` | `(inputSize, outputSize) => string\|undefined` (>5 %) | `pretty-bytes`, i18n |
| `getImportProjectType` | `src/renderer/src/util.ts` | `(filePath) => EdlFileType\|undefined` | — |
| `isLlcProjectPath`, `loadLlcProject` (schema part: `llcProjectV1Schema`/`llcProjectV2Schema` + v1→v2 conversion), `saveLlcProject` payload builder | `src/renderer/src/edlStore.ts`, `types.ts` | `(path) => bool`; `(json) => LlcProject`; `({savePath, mediaFilePath, cutSegments}) => JSON5 string` | zod, json5 |
| `mapRecommendedDefaultFormat`, `mapInputToOutputFormat`, `determineSourceFileFormat` (file-type branch injectable), `tryMapChaptersToEdl`, `getStreamFps`, `parseTimecode`, `getTimecodeFromStreams`, `isIphoneHevc`, `isProblematicAvc1`, `readFileFfprobeMeta` (post-processing) | `src/renderer/src/ffmpeg.ts` | see §7.3 | zod, `smpte-timecode`, `pcmAudioCodecs` |
| `willPlayerProperlyHandleVideo`, `isAudioDefinitelyNotSupported`, `getRealVideoStreams`, `getAudioStreams`, `getSubtitleStreams`, `isStreamThumbnail`, `shouldCopyStreamByDefault`, `canHtml5PlayerPlayStreams` (with a fake element) | `src/renderer/src/util/streams.ts` | predicates | — |
| `readVideoTs` filter, `readDirRecursively` (fs) | `src/renderer/src/util.ts` | `(dir) => Promise<string[]>` | fs |
| `getSegColor` | `src/renderer/src/util/colors.ts` | `(seg?: {segColorIndex}) => ColorInstance` | `color` |
| `filterHighlightsForPlatform` | `src/renderer/src/whatsNew.ts` | `(highlightsMd: string, platform: WhatsNewPlatform) => string\|undefined` | — |
| WhatsNew version selection | `src/renderer/src/components/WhatsNew.tsx` | `(versions, initialLastAppVersion, appVersion, platform) => matching versions` (extract) | `semver` |
| `parseFfmpegProgressLine` | `src/main/progress.ts` | `(line, {duration?, customMatcher?}) => number\|undefined` (Export spec) | — |
| `getFfPath` | `src/main/ffmpeg.ts` | `(cmd, {customFfPath, isPackaged, resourcesPath, platform, arch, isWindows, isLinux}) => string` | path |
| `getAboutPanelOptions` | `src/main/aboutPanel.ts` | `() => {applicationName, copyright, version, applicationVersion?}` | `app.getVersion`, i18n, store flags |
| menu template | `src/main/menu.ts` | structure with `click` callbacks replaced by their IPC channel name (snapshot test of labels/accelerators) | i18n, platform, `isStoreBuild`, `newVersion` |
| `getSavedBounds` math | `src/main/index.ts` | `(bounds, workArea) => {x, y, width, height}` | — |
| dialog helpers | `src/renderer/src/dialogs/index.tsx` | `parseBytesHuman`, random-segment range `parse`, `createNumSegments(totalDuration, n)`, `createRandomSegments` (seeded RNG needed) | — |
| `adjustRate` | `src/renderer/src/util/rate-calculator.ts` | `(rate, dir, multiplier?) => number` (Player spec) | — |
| `parseCliArgs` | `src/main/index.ts` | `(argv: string[], {defaultApp: boolean}) => argv object` — yargs-parser behaviour fixture | yargs-parser |
| `lossyModeSchema` | `src/main/index.ts` | zod `{videoEncoder: enum}` + JSON5 | zod, json5 |
| `transferTimestamps.calculateTime` | `src/renderer/src/util.ts` | `({fileTime, cutFrom, cutTo, duration, treatInput…, treatOutput…}) => seconds` (extract the inner function) | — |
| `actionTitle` | `src/renderer/src/hooks/useActionTitle.ts` | `(title, bindingKeys, layoutMap) => string` (via `formatKeybinding`) | — |
| `BatchFile` natural sort comparator | `src/renderer/src/components/BatchFilesList.tsx` | `(a, b) => a.name.localeCompare(b.name, 'en-US', {numeric: true})` | ICU |
| `getKeyboardAction`-level pure action math: `zoomRel`, `comfortZoom`, `getNewJumpIndex`, `batchFileJump` selection logic | `App.tsx` | extract as pure helpers | — |

---

## Appendix A — Exhaustive English strings (`locales/en/translation.json`, 932 keys)

Flat JSON object; **key = English text** for every entry (both columns are identical by design; keys are passed to `t()`/`<Trans>` directly). `|` inside text is escaped as `\|`, newlines as `\n`. Plural keys end in `_one`/`_other`. `<0>…</0>` style tags are `<Trans>` component placeholders. Keys not in this file but shown in the UI (hard-coded English): `Yes`, `No`, `App language`, `Search`, `Toggle full screen video`, `ESC`, `UNBOUND`, `HD`, `SD`, `OG`, `DROP FILE(S)` (this one is translated: see table), key names such as `Ctrl`, `Shift`.

| key | text |
|---|---|
| ``"{{property}}" must be a number`` | ``"{{property}}" must be a number`` |
| ``"{{property}}" must be a string`` | ``"{{property}}" must be a string`` |
| ``"{{property}}" must be an object of strings`` | ``"{{property}}" must be an object of strings`` |
| ``"ffmpeg" experimental flag`` | ``"ffmpeg" experimental flag`` |
| ``(data tracks such as GoPro GPS, telemetry etc. are not copied over by default because ffmpeg cannot cut them, thus they will cause the media duration to stay the same after cutting video/audio)`` | ``(data tracks such as GoPro GPS, telemetry etc. are not copied over by default because ffmpeg cannot cut them, thus they will cause the media duration to stay the same after cutting video/audio)`` |
| ``(detected)`` | ``(detected)`` |
| ``{{appStoreType}} edition, based on GitHub v{{appVersion}}`` | ``{{appStoreType}} edition, based on GitHub v{{appVersion}}`` |
| ``{{durationMsFormatted}} ms`` | ``{{durationMsFormatted}} ms`` |
| ``{{frameCount}} frames`` | ``{{frameCount}} frames`` |
| ``{{numFrames}} frames_one`` | ``{{numFrames}} frames`` |
| ``{{numFrames}} frames_other`` | ``{{numFrames}} frames`` |
| ``{{selectedSegments}} of {{nonFilteredSegments}} segments selected`` | ``{{selectedSegments}} of {{nonFilteredSegments}} segments selected`` |
| ``<0></0> <2></2>, <4></4> <6></6> or <8><0><0></0></0></8>+<10></10> to set cutpoints`` | ``<0></0> <2></2>, <4></4> <6></6> or <8><0><0></0></0></8>+<10></10> to set cutpoints`` |
| ``<0></0> to show advanced view`` | ``<0></0> to show advanced view`` |
| ``<0></0> to show simple view`` | ``<0></0> to show simple view`` |
| ``<p>If you're having a problem or question about LosslessCut, please first check the links in the <1>Help</1> menu. If you cannot find any resolution, you may ask a question in <3>GitHub discussions</3> or on <5>Discord.</5></p><p>If you believe that you found a bug in LosslessCut, you may <1>report a bug</1>.</p>`` | ``<p>If you're having a problem or question about LosslessCut, please first check the links in the <1>Help</1> menu. If you cannot find any resolution, you may ask a question in <3>GitHub discussions</3> or on <5>Discord.</5></p><p>If you believe that you found a bug in LosslessCut, you may <1>report a bug</1>.</p>`` |
| ``⊞ Win`` | ``⊞ Win`` |
| ``⌘ Cmd`` | ``⌘ Cmd`` |
| ``1st, 2nd and 3rd track`` | ``1st, 2nd and 3rd track`` |
| ``A mismatch was detected in at least one file. You may proceed, but the resulting file might not be playable.`` | ``A mismatch was detected in at least one file. You may proceed, but the resulting file might not be playable.`` |
| ``A segment may result in an unexpectedly long output file length after exporting, because your video file doesn't have any keyframes near the start time of the segment you're trying to cut.`` | ``A segment may result in an unexpectedly long output file length after exporting, because your video file doesn't have any keyframes near the start time of the segment you're trying to cut.`` |
| ``Abort`` | ``Abort`` |
| ``About LosslessCut`` | ``About LosslessCut`` |
| ``Accurate time but could leave an empty portion at the beginning of the video. Equiv to`` | ``Accurate time but could leave an empty portion at the beginning of the video. Equiv to`` |
| ``Action:`` | ``Action:`` |
| ``Actual`` | ``Actual`` |
| ``Add a tag to every even segment`` | ``Add a tag to every even segment`` |
| ``Add cut segment`` | ``Add cut segment`` |
| ``Add metadata`` | ``Add metadata`` |
| ``Add number suffix to label`` | ``Add number suffix to label`` |
| ``Add segment`` | ``Add segment`` |
| ``Add segment tag`` | ``Add segment tag`` |
| ``Add the file to the batch list`` | ``Add the file to the batch list`` |
| ``Adjusting the output FPS and cutting at the same time will cause incorrect cuts. Consider instead doing it in two separate steps.`` | ``Adjusting the output FPS and cutting at the same time will cause incorrect cuts. Consider instead doing it in two separate steps.`` |
| ``Advanced options`` | ``Advanced options`` |
| ``Advanced settings are currently not visible.`` | ``Advanced settings are currently not visible.`` |
| ``Advanced view disabled. You will now see only the most essential buttons and functions`` | ``Advanced view disabled. You will now see only the most essential buttons and functions.`` |
| ``Advanced view has been enabled. You will now also see non-essential buttons and functions`` | ``Advanced view has been enabled. You will now also see non-essential buttons and functions.`` |
| ``Align segment times to keyframes`` | ``Align segment times to keyframes`` |
| ``Aligning segments to keyframes`` | ``Aligning segments to keyframes`` |
| ``All code changes`` | ``All code changes`` |
| ``All Files`` | ``All Files`` |
| ``All other formats:`` | ``All other formats:`` |
| ``All release notes`` | ``All release notes`` |
| ``All segments match this expression.`` | ``All segments match this expression.`` |
| ``All streams have been extracted as separate files`` | ``All streams have been extracted as separate files`` |
| ``All tracks have been extracted`` | ``All tracks have been extracted`` |
| ``Allow multiple instances of LosslessCut to run concurrently? (experimental)`` | ``Allow multiple instances of LosslessCut to run concurrently (experimental)`` |
| ``Alt`` | ``Alt`` |
| ``Always`` | ``Always`` |
| ``Always open this dialog when opening multiple files`` | ``Always open this dialog when opening multiple files`` |
| ``An error has occurred.`` | ``An error has occurred.`` |
| ``API action name: {{action}}`` | ``API action name: {{action}}`` |
| ``Apple devices (QuickTime, Safari, iOS) require the "{{tag}}" codec tag to play HEVC in MP4/MOV.`` | ``Apple devices (QuickTime, Safari, iOS) require the "{{tag}}" codec tag to play HEVC in MP4/MOV.`` |
| ``Apply change`` | ``Apply change`` |
| ``Apply filter`` | ``Apply filter`` |
| ``Apply to all other tracks of this type`` | ``Apply to all other tracks of this type`` |
| ``Are you sure you want to close the current file?`` | ``Are you sure you want to close the current file?`` |
| ``Are you sure you want to close the loaded batch of files?`` | ``Are you sure you want to close the loaded batch of files?`` |
| ``Are you sure you want to quit?`` | ``Are you sure you want to quit?`` |
| ``Are you sure you want to reset all keyboard bindings?`` | ``Are you sure you want to reset all keyboard bindings?`` |
| ``Are you sure?`` | ``Are you sure?`` |
| ``Ask`` | ``Ask`` |
| ``Ask about what to do when opening a new file when another file is already already open?`` | ``Ask about what to do when opening a new file when another file is already open`` |
| ``Ask for confirmation when closing app or file?`` | ``Ask for confirmation when closing app or file`` |
| ``Aspect ratio`` | ``Aspect ratio`` |
| ``At least one codec is not supported by the selected output file format. Try another output format or try to disable one or more tracks.`` | ``At least one codec is not supported by the selected output file format. Try another output format or try to disable one or more tracks.`` |
| ``At least one resulting file name contains invalid character(s): {{invalidChars}}`` | ``At least one resulting file name contains invalid character(s): {{invalidChars}}`` |
| ``At least one resulting file name ends with a whitespace character or a dot, which is not allowed.`` | ``At least one resulting file name ends with a whitespace character or a dot, which is not allowed.`` |
| ``At least one resulting file name has no length`` | ``At least one resulting file name has no length`` |
| ``At least one resulting file name is the same as the input path`` | ``At least one resulting file name is the same as the input path`` |
| ``At least one resulting file will have a too long path`` | ``At least one resulting file will have a too long path`` |
| ``attachment`` | ``attachment`` |
| ``audio`` | ``audio`` |
| ``Audio track`` | ``Audio track`` |
| ``Audio tracks`` | ``Audio tracks`` |
| ``Auto load timecode from file as an offset in the timeline?`` | ``Auto load timecode from file as an offset in the timeline`` |
| ``Auto merge segments into one file after export, but keep exported per-segment files too`` | ``Auto merge segments into one file after export, but keep exported per-segment files too`` |
| ``Auto merge segments to one file after export`` | ``Auto merge segments to one file after export`` |
| ``Auto save project file?`` | ``Auto save project file`` |
| ``Backward seek`` | ``Backward seek`` |
| ``Backward seek (longer)`` | ``Backward seek (longer)`` |
| ``Backward seek (longest)`` | ``Backward seek (longest)`` |
| ``Batch convert files to supported format`` | ``Batch convert files to supported format`` |
| ``Batch converting to supported format`` | ``Batch converting to supported format`` |
| ``Batch file list`` | ``Batch file list`` |
| ``Bind new key to action`` | ``Bind new key to action`` |
| ``Bitrate`` | ``Bitrate`` |
| ``Both`` | ``Both`` |
| ``Bottom`` | ``Bottom`` |
| ``Cancel`` | ``Cancel`` |
| ``Cannot find any keyframe after the desired start cut point`` | ``Cannot find any keyframe after the desired start cut point`` |
| ``Cannot find any keyframe within 60 seconds of frame {{time}}`` | ``Cannot find any keyframe within 60 seconds of frame {{time}}`` |
| ``Cannot open anything else than regular files`` | ``Cannot open anything else than regular files`` |
| ``Capture every single frame as an image`` | ``Capture every single frame as an image`` |
| ``Capture exactly one image every nth frame`` | ``Capture exactly one image every nth frame`` |
| ``Capture exactly one image every nth second`` | ``Capture exactly one image every nth second`` |
| ``Capture frame`` | ``Capture frame`` |
| ``Capture frame format`` | ``Capture frame format`` |
| ``Capture frames that differ the most from the previous frame`` | ``Capture frames that differ the most from the previous frame`` |
| ``Capture snapshot`` | ``Capture snapshot`` |
| ``Capture snapshot to clipboard`` | ``Capture snapshot to clipboard`` |
| ``Capture the best image every nth second`` | ``Capture the best image every nth second`` |
| ``Center segments around start time`` | ``Center segments around start time`` |
| ``Change FPS`` | ``Change FPS`` |
| ``Change order of segment`` | ``Change order of segment`` |
| ``Change output <1>Format</1> from <3>MP4</3> to <5>MOV</5>`` | ``Change output <1>Format</1> from <3>MP4</3> to <5>MOV</5>`` |
| ``Change preferences`` | ``Change preferences`` |
| ``Change rotation`` | ``Change rotation`` |
| ``Change segment order`` | ``Change segment order`` |
| ``Change value`` | ``Change value`` |
| ``Chapters`` | ``Chapters`` |
| ``Check compatibility`` | ``Check compatibility`` |
| ``Check for updates on startup?`` | ``Check for updates on startup`` |
| ``Choose cutting mode: Remove or keep selected segments from video when exporting?`` | ``Choose cutting mode: Remove or keep selected segments from video when exporting`` |
| ``Choose directory`` | ``Choose directory`` |
| ``Cleaning up`` | ``Cleaning up`` |
| ``Cleanup files after export?`` | ``Cleanup files after export`` |
| ``Cleanup files?`` | ``Cleanup files`` |
| ``Clear`` | ``Clear`` |
| ``Clear all segments`` | ``Clear all segments`` |
| ``Clear batch file list after merge`` | ``Clear batch file list after merge`` |
| ``Clear recents`` | ``Clear recents`` |
| ``Click to select which tracks to keep when exporting:`` | ``Click to select which tracks to keep when exporting:`` |
| ``Click to toggle track inclusion when exporting`` | ``Click to toggle track inclusion when exporting`` |
| ``Close`` | ``Close`` |
| ``Close batch`` | ``Close batch`` |
| ``Close current file`` | ``Close current file`` |
| ``Close currently opened file`` | ``Close currently opened file`` |
| ``Close file and clean up`` | ``Close file and clean up`` |
| ``Close sidebar`` | ``Close sidebar`` |
| ``Codec`` | ``Codec`` |
| ``Codec tag`` | ``Codec tag`` |
| ``Codec tag should be 4 characters`` | ``Codec tag should be 4 characters`` |
| ``Combination is already bound to "{{alreadyBoundKey}}". Do you want to replace the existing binding?`` | ``Combination is already bound to "{{alreadyBoundKey}}". Do you want to replace the existing binding?`` |
| ``Combination is invalid`` | ``Combination is invalid`` |
| ``Combine overlapping segments`` | ``Combine overlapping segments`` |
| ``Combine selected segments`` | ``Combine selected segments`` |
| ``Common audio formats:`` | ``Common audio formats:`` |
| ``Common subtitle formats:`` | ``Common subtitle formats:`` |
| ``Common video/audio formats:`` | ``Common video/audio formats:`` |
| ``Configuration file`` | ``Configuration file`` |
| ``Confirm`` | ``Confirm`` |
| ``Confirm quit`` | ``Confirm quit`` |
| ``Convert current file to supported format`` | ``Convert current file to supported format`` |
| ``Convert markers to segments`` | ``Convert markers to segments`` |
| ``Convert segments to markers`` | ``Convert segments to markers`` |
| ``Convert subtitiles into segments`` | ``Convert subtitles into segments`` |
| ``Convert to supported format`` | ``Convert to supported format`` |
| ``Converting to supported format`` | ``Converting to supported format`` |
| ``Copy`` | ``Copy`` |
| ``Copy from`` | ``Copy from`` |
| ``Copy selected segments times to clipboard`` | ``Copy selected segments times to clipboard`` |
| ``Copy to clipboard`` | ``Copy to clipboard`` |
| ``Copy to YouTube description/comment:`` | ``Copy to YouTube description/comment:`` |
| ``Copyright`` | ``Copyright`` |
| ``Could not open media due to error {{errorCode}}`` | ``Could not open media due to error {{errorCode}}`` |
| ``Create byte sized segments`` | ``Create byte sized segments`` |
| ``Create chapters from merged segments? (slow)`` | ``Create chapters from merged segments (slow)`` |
| ``Create fixed duration segments`` | ``Create fixed duration segments`` |
| ``Create num segments`` | ``Create num segments`` |
| ``Create random segments`` | ``Create random segments`` |
| ``Create segments from keyframes`` | ``Create segments from keyframes`` |
| ``Create segments from subtitles`` | ``Create segments from subtitles`` |
| ``Crop`` | ``Crop`` |
| ``CSV files`` | ``CSV files`` |
| ``Ctrl`` | ``Ctrl`` |
| ``CUE files`` | ``CUE files`` |
| ``CUE sheet file`` | ``CUE sheet file`` |
| ``Current frame has been set as cover art`` | ``Current frame has been set as cover art`` |
| ``Current setting`` | ``Current setting`` |
| ``Current time`` | ``Current time`` |
| ``Custom FFmpeg directory (experimental)`` | ``Custom FFmpeg directory (experimental)`` |
| ``Custom working directory`` | ``Custom working directory`` |
| ``Cut`` | ``Cut`` |
| ``Cut at the preceding keyframe (not accurate time.) Equiv to`` | ``Cut at the preceding keyframe (not accurate time.) Equiv to`` |
| ``Cut mode`` | ``Cut mode`` |
| ``Cutlist`` | ``Cutlist`` |
| ``Cutpoints may be inaccurate.`` | ``Cutpoints may be inaccurate.`` |
| ``Dark`` | ``Dark`` |
| ``Data`` | ``Data`` |
| ``DaVinci Resolve / Final Cut Pro XML`` | ``DaVinci Resolve / Final Cut Pro XML`` |
| ``Decimate allows you to losslessly extract only the keyframes from a video, discarding all non-keyframes. You can also optionally drop some of the keyframes. This can dramatically speed up playback and is useful for shortening long videos with little motion, such as creating time-lapse videos.`` | ``Decimate allows you to losslessly extract only the keyframes from a video, discarding all non-keyframes. You can also optionally drop some of the keyframes. This can dramatically speed up playback and is useful for shortening long videos with little motion, such as creating time-lapse videos.`` |
| ``Decimate video`` | ``Decimate video`` |
| ``Decimating video`` | ``Decimating video`` |
| ``Decrease audio volume`` | ``Decrease audio volume`` |
| ``Decrease font size`` | ``Decrease font size`` |
| ``Decrease segment order`` | ``Decrease segment order`` |
| ``Default`` | ``Default`` |
| ``Defaults to same format as input file. You can losslessly change the file format (container) of the file with this option. Not all formats support all codecs. Matroska/MP4/MOV support the most common codecs. Sometimes it's even impossible to export to the same output format as input.`` | ``Defaults to same format as input file. You can losslessly change the file format (container) of the file with this option. Not all formats support all codecs. Matroska/MP4/MOV support the most common codecs. Sometimes it's even impossible to export to the same output format as input.`` |
| ``Delete`` | ``Delete`` |
| ``Delete source file`` | ``Delete source file`` |
| ``deleted`` | ``deleted`` |
| ``Depending on your specific file/player, you may have to try different options for best results.`` | ``Depending on your specific file/player, you may have to try different options for best results.`` |
| ``Deselect all segments`` | ``Deselect all segments`` |
| ``Detect black scenes`` | ``Detect black scenes`` |
| ``Detect scene changes`` | ``Detect scene changes`` |
| ``Detect silent scenes`` | ``Detect silent scenes`` |
| ``Detecting black scenes`` | ``Detecting black scenes`` |
| ``Detecting scene changes`` | ``Detecting scene changes`` |
| ``Detecting silent scenes`` | ``Detecting silent scenes`` |
| ``Disable <1>merge options</1>`` | ``Disable <1>merge options</1>`` |
| ``Disable unnecessary <1>Tracks</1>`` | ``Disable unnecessary <1>Tracks</1>`` |
| ``Disables shifting of timestamp.`` | ``Disables shifting of timestamp.`` |
| ``Discard`` | ``Discard`` |
| ``Discard or extract unprocessable tracks to separate files?`` | ``Discard or extract unprocessable tracks to separate files?`` |
| ``Discard selected segments`` | ``Discard selected segments`` |
| ``Disposition`` | ``Disposition`` |
| ``Divide timeline into a number of equal length segments`` | ``Divide timeline into a number of equal length segments`` |
| ``Divide timeline into a number of segments with an approximate byte size`` | ``Divide timeline into a number of segments with an approximate byte size`` |
| ``Divide timeline into a number of segments with the specified length`` | ``Divide timeline into a number of segments with the specified length`` |
| ``Divide timeline into segments with randomized durations and gaps between segments, in a range specified in seconds with the correct format.`` | ``Divide timeline into segments with randomized durations and gaps between segments, in a range specified in seconds with the correct format.`` |
| ``Do all of this automatically after exporting a file?`` | ``Do all of this automatically after exporting a file?`` |
| ``Do you want to align segment times to the nearest, previous or next keyframe?`` | ``Do you want to align segment times to the nearest, previous or next keyframe?`` |
| ``Do you want to align the segment start or end timestamps to keyframes?`` | ``Do you want to align the segment start or end timestamps to keyframes?`` |
| ``Don't cut the file, but instead export an unmodified original which has chapters generated from segments`` | ``Don't cut the file, but instead export an unmodified original which has chapters generated from segments`` |
| ``Don't modify`` | ``Don't modify`` |
| ``Donate`` | ``Donate`` |
| ``Done`` | ``Done`` |
| ``Download {{version}}`` | ``Download {{version}}`` |
| ``Downloading URL`` | ``Downloading URL`` |
| ``DROP FILE(S)`` | ``DROP FILE(S)`` |
| ``Duplicate current segment`` | ``Duplicate current segment`` |
| ``Duplicate segment`` | ``Duplicate segment`` |
| ``Duration`` | ``Duration`` |
| ``Duration has been fixed`` | ``Duration has been fixed`` |
| ``DV Analyzer Summary.txt`` | ``DV Analyzer Summary.txt`` |
| ``Edit`` | ``Edit`` |
| ``Edit current segment tags`` | ``Edit current segment tags`` |
| ``Edit file metadata`` | ``Edit file metadata`` |
| ``Edit segment tags`` | ``Edit segment tags`` |
| ``Edit segments by expression`` | ``Edit segments by expression`` |
| ``Edit track {{trackNum}} metadata`` | ``Edit track {{trackNum}} metadata`` |
| ``Edit track metadata`` | ``Edit track metadata`` |
| ``Edit tracks / metadata tags`` | ``Edit tracks / metadata tags`` |
| ``EDL`` | ``EDL`` |
| ``Elapsed: {{seconds}} seconds`` | ``Elapsed: {{seconds}} seconds`` |
| ``empty`` | ``empty`` |
| ``Enable`` | ``Enable`` |
| ``Enable "{{filterName}}" bitstream filter.`` | ``Enable "{{filterName}}" bitstream filter.`` |
| ``Enable experimental ffmpeg features flag?`` | ``Enable experimental ffmpeg features flag`` |
| ``Enable FFmpeg `-hwaccel auto` flag. This can improve performance segment auto detection and FFmpeg-assisted playback speed.`` | ``Enable FFmpeg `-hwaccel auto` flag. This can improve performance segment auto detection and FFmpeg-assisted playback speed.`` |
| ``Enable HEVC / H265 hardware decoding (you may need to turn this off if you have problems with HEVC files)`` | ``Enable HEVC / H265 hardware decoding (you may need to turn this off if you have problems with HEVC files)`` |
| ``Enable MOV Faststart?`` | ``Enable MOV Faststart`` |
| ``Enables shifting when required by the target format.`` | ``Enables shifting when required by the target format.`` |
| ``Enabling this will allow faster playback of the exported file. This makes processing use 3 times as much export I/O, which is negligible for small files but might slow down exporting of large files.`` | ``Enabling this will allow faster playback of the exported file. This makes processing use 3 times as much export I/O, which is negligible for small files but might slow down exporting of large files.`` |
| ``End`` | ``End`` |
| ``End current segment at current time`` | ``End current segment at current time`` |
| ``End of video`` | ``End of video`` |
| ``English language tracks`` | ``English language tracks`` |
| ``Enter a decimal number between 0 and 1 (sane values are 0.3 - 0.5)`` | ``Enter a decimal number between 0 and 1 (sane values are 0.3 - 0.5)`` |
| ``Enter a JavaScript expression which will be evaluated for each segment. Segments for which the expression evaluates to "true" will be selected. <1>View available syntax.</1>`` | ``Enter a JavaScript expression which will be evaluated for each segment. Segments for which the expression evaluates to "true" will be selected. <1>View available syntax.</1>`` |
| ``Enter a JavaScript expression which will be evaluated for each selected segment. Returned properties will be edited. <1>View available syntax.</1>`` | ``Enter a JavaScript expression which will be evaluated for each selected segment. Returned properties will be edited. <1>View available syntax.</1>`` |
| ``Enter a JavaScript filter expression which will be evaluated for each track of the current file. Tracks for which the expression evaluates to "true" will be selected or deselected. You may also the <1></1> keyboard action to run this filter.`` | ``Enter a JavaScript filter expression which will be evaluated for each track of the current file. Tracks for which the expression evaluates to "true" will be selected or deselected. You may also the <1></1> keyboard action to run this filter.`` |
| ``Enter JavaScript expression`` | ``Enter JavaScript expression`` |
| ``Enter parameters`` | ``Enter parameters`` |
| ``Enter the max number of seconds between each image (decimal)`` | ``Enter the max number of seconds between each image (decimal)`` |
| ``Enter the number of frames between each image (integer)`` | ``Enter the number of frames between each image (integer)`` |
| ``Enter the number of seconds between each image (decimal)`` | ``Enter the number of seconds between each image (decimal)`` |
| ``Enter value`` | ``Enter value`` |
| ``Error`` | ``Error`` |
| ``Error code: {{errorCode}}. This could mean that anti-virus or something else is blocking the execution of FFmpeg. Make sure the following file exists and is executable:`` | ``Error code: {{errorCode}}. This could mean that anti-virus or something else is blocking the execution of FFmpeg. Make sure the following file exists and is executable:`` |
| ``Examples`` | ``Examples`` |
| ``Existing files will be overwritten without warning!`` | ``Existing files will be overwritten without warning!`` |
| ``Exit`` | ``Exit`` |
| ``Expand segments +5 sec`` | ``Expand segments +5 sec`` |
| ``Expected`` | ``Expected`` |
| ``Export`` | ``Export`` |
| ``Export {{ num }} segments`` | ``Export {{ num }} segments`` |
| ``Export each segment to a separate file`` | ``Export each segment to a separate file`` |
| ``Export each track as individual files`` | ``Export each track as individual files`` |
| ``Export finished`` | ``Export finished`` |
| ``Export finished with warning(s)_one`` | ``Export finished with a warning`` |
| ``Export finished with warning(s)_other`` | ``Export finished with warnings`` |
| ``Export is done!`` | ``Export is done!`` |
| ``Export mode`` | ``Export mode`` |
| ``Export mode for {{segments}} segments`` | ``Export mode for {{segments}} segments`` |
| ``Export options`` | ``Export options`` |
| ``Export options are not shown. You can enable export options by clicking the icon right next to the export button.`` | ``Export options are not shown. You can enable export options by clicking the icon right next to the export button.`` |
| ``Export options screen is disabled, and you will not see any important notices or warnings.`` | ``Export options screen is disabled, and you will not see any important notices or warnings.`` |
| ``Export options will be shown before exporting.`` | ``Export options will be shown before exporting.`` |
| ``Export options will not be shown before exporting.`` | ``Export options will not be shown before exporting.`` |
| ``Export project`` | ``Export project`` |
| ``Export project (LLC)...`` | ``Export project (LLC)…`` |
| ``Export segment(s)`` | ``Export segments`` |
| ``Export selection`` | ``Export selection`` |
| ``Export+merge`` | ``Export+merge`` |
| ``Exporting`` | ``Exporting`` |
| ``Exporting whole file without cutting, because there are no segments to export.`` | ``Exporting whole file without cutting, because there are no segments to export.`` |
| ``Expression did not lead to a string`` | ``Expression did not lead to a string`` |
| ``Expression failed: {{errorMessage}}`` | ``Expression failed: {{errorMessage}}`` |
| ``Extract`` | ``Extract`` |
| ``Extract all tracks`` | ``Extract all tracks`` |
| ``Extract frames from current segment as image files`` | ``Extract frames from current segment as image files`` |
| ``Extract frames from selected segments as image files`` | ``Extract frames from selected segments as image files`` |
| ``Extract frames of the current segment as images`` | ``Extract frames of the current segment as images`` |
| ``Extract frames of the selected segments as images`` | ``Extract frames of the selected segments as images`` |
| ``Extract segment frames as image files`` | ``Extract segment frames as image files`` |
| ``Extract this track as file`` | ``Extract this track as file`` |
| ``Extract unprocessable tracks to separate files or discard them?`` | ``Extract unprocessable tracks to separate files or discard them`` |
| ``Extracting {{count}} unprocessable tracks_one`` | ``Extracting one unprocessable track`` |
| ``Extracting {{count}} unprocessable tracks_other`` | ``Extracting {{count}} unprocessable tracks`` |
| ``Extracting all streams`` | ``Extracting all streams`` |
| ``Extracting frames`` | ``Extracting frames`` |
| ``Extracting track`` | ``Extracting track`` |
| ``Extraneous`` | ``Extraneous`` |
| ``Failed to batch convert to supported format`` | ``Failed to batch convert to supported format`` |
| ``Failed to capture frame`` | ``Failed to capture frame`` |
| ``Failed to convert file. Try a different conversion`` | ``Failed to convert file. Try a different conversion.`` |
| ``Failed to convert files:`` | ``Failed to convert files:`` |
| ``Failed to detect black scenes`` | ``Failed to detect black scenes`` |
| ``Failed to detect scene changes`` | ``Failed to detect scene changes`` |
| ``Failed to detect silent scenes`` | ``Failed to detect silent scenes`` |
| ``Failed to download URL`` | ``Failed to download URL`` |
| ``Failed to export`` | ``Failed to export`` |
| ``Failed to export project`` | ``Failed to export project`` |
| ``Failed to extract all streams`` | ``Failed to extract all streams`` |
| ``Failed to extract frames`` | ``Failed to extract frames`` |
| ``Failed to extract track`` | ``Failed to extract track`` |
| ``Failed to extract tracks`` | ``Failed to extract tracks`` |
| ``Failed to find any prev frame`` | ``Failed to find any prev frame`` |
| ``Failed to find any prev keyframe`` | ``Failed to find any prev keyframe`` |
| ``Failed to find next keyframe`` | ``Failed to find next keyframe`` |
| ``Failed to import project file`` | ``Failed to import project file`` |
| ``Failed to include track`` | ``Failed to include track`` |
| ``Failed to load segments`` | ``Failed to load segments`` |
| ``Failed to load subtitles from track {{index}}`` | ``Failed to load subtitles from track {{index}}`` |
| ``Failed to merge`` | ``Failed to merge`` |
| ``Failed to open file`` | ``Failed to open file`` |
| ``Failed to read file. Perhaps it has been moved?`` | ``Failed to read file. Perhaps it has been moved?`` |
| ``FAQ`` | ``FAQ`` |
| ``Fast: Full quality remux (no audio), likely to fail`` | ``Fast: Full quality remux (no audio), likely to fail`` |
| ``Fast: Full quality remux, likely to fail`` | ``Fast: Full quality remux, likely to fail`` |
| ``Fast: Remux video, encode audio (fails if unsupported video codec)`` | ``Fast: Remux video, encode audio (fails if unsupported video codec)`` |
| ``Fastest: FFmpeg-assisted playback`` | ``Fastest: FFmpeg-assisted playback`` |
| ``Fatal: FFmpeg executable not found`` | ``Fatal: FFmpeg executable not found`` |
| ``Fatal: FFmpeg not accessible`` | ``Fatal: FFmpeg not accessible`` |
| ``FCPXML files`` | ``FCPXML files`` |
| ``Feature request`` | ``Feature request`` |
| ``Fell back to default output file name`` | ``Fell back to default output file name`` |
| ``FFmpeg`` | ``FFmpeg`` |
| ``FFmpeg capture method might sometimes capture more correct colors, but the captured snapshot might be off by one or more frames, relative to the preview.`` | ``FFmpeg capture method might sometimes capture more correct colors, but the captured snapshot might be off by one or more frames, relative to the preview.`` |
| ``FFmpeg is non-functional`` | ``FFmpeg is non-functional`` |
| ``FFmpeg-assisted playback`` | ``FFmpeg-assisted playback`` |
| ``File`` | ``File`` |
| ``File compatibility check is not enabled, so the merge operation might not produce a valid output. Enable "Check compatibility" below to check file compatibility before merging.`` | ``File compatibility check is not enabled, so the merge operation might not produce a valid output. Enable "Check compatibility" below to check file compatibility before merging.`` |
| ``File info`` | ``File info`` |
| ``File is not natively supported. Preview playback may be slow and of low quality, but the final export will be lossless. You may convert the file from the menu for a better preview.`` | ``File is not natively supported. Preview playback may be slow and of low quality, but the final export will be lossless. You may convert the file from the menu for a better preview.`` |
| ``File names of extracted video frames`` | ``File names of extracted video frames`` |
| ``Files merged with warning(s)_one`` | ``Files merged with a warning`` |
| ``Files merged with warning(s)_other`` | ``Files merged with warnings`` |
| ``Files merged!`` | ``Files merged!`` |
| ``Fill gaps between segments`` | ``Fill gaps between segments`` |
| ``Fill window (crop)`` | ``Fill window (crop)`` |
| ``Filter tracks`` | ``Filter tracks`` |
| ``Final Cut Pro FCPX / FCPXML`` | ``Final Cut Pro FCPX / FCPXML`` |
| ``Fit to window`` | ``Fit to window`` |
| ``Fit to window, but don't enlarge`` | ``Fit to window, but don't enlarge`` |
| ``Fix incorrect duration`` | ``Fix incorrect duration`` |
| ``Fixing file duration`` | ``Fixing file duration`` |
| ``Focus segment at cursor`` | ``Focus segment at cursor`` |
| ``For the ipod format, it is recommended to activate this option`` | ``For the ipod format, it is recommended to activate this option`` |
| ``For the ipod format, it is recommended to deactivate this option`` | ``For the ipod format, it is recommended to deactivate this option`` |
| ``Forward seek`` | ``Forward seek`` |
| ``Forward seek (longer)`` | ``Forward seek (longer)`` |
| ``Forward seek (longest)`` | ``Forward seek (longest)`` |
| ``Frame counts`` | ``Frame counts`` |
| ``Frame fractions`` | ``Frame fractions`` |
| ``Frame number`` | ``Frame number`` |
| ``Frame numbers (CSV)`` | ``Frame numbers (CSV)`` |
| ``Frame timestamp`` | ``Frame timestamp`` |
| ``Frames extracted to: {{path}}`` | ``Frames extracted to: {{path}}`` |
| ``Frames have been extracted`` | ``Frames have been extracted`` |
| ``Generating full overview waveform, this may take a few minutes.`` | ``Generating full overview waveform, this may take a few minutes.`` |
| ``Go`` | ``Go`` |
| ``GPS track`` | ``GPS track`` |
| ``Height`` | ``Height`` |
| ``Help`` | ``Help`` |
| ``Hover mouse over buttons in the main interface to see which function they have`` | ``Hover mouse over buttons in the main interface to see which function they have`` |
| ``How to use`` | ``How to use`` |
| ``HTML video tag`` | ``HTML video tag`` |
| ``If nothing helps, you can send an <1>Error report</1>`` | ``If nothing helps, you can send an <1>Error report</1>`` |
| ``If output does not look right, see the Help menu.`` | ``If output does not look right, see the Help menu.`` |
| ``If this is checked, all audio/video/subtitle/data tracks will be included. This may not always work for all file types. If not checked, only default streams will be included.`` | ``If this is checked, all audio/video/subtitle/data tracks will be included. This may not always work for all file types. If not checked, only default streams will be included.`` |
| ``Ignore chapters`` | ``Ignore chapters`` |
| ``Import chapters`` | ``Import chapters`` |
| ``Import chapters to segments when opening file`` | ``Import chapters to segments when opening file`` |
| ``Import project`` | ``Import project`` |
| ``Import project (LLC)...`` | ``Import project (LLC)…`` |
| ``Import text chapters / YouTube`` | ``Import text chapters / YouTube`` |
| ``In timecode show`` | ``In timecode show`` |
| ``Include all tracks from the new file`` | ``Include all tracks from the new file`` |
| ``Include all tracks?`` | ``Include all tracks`` |
| ``Include more tracks from other file`` | ``Include more tracks from other file`` |
| ``Include the following text:`` | ``Include the following text:`` |
| ``Increase audio volume`` | ``Increase audio volume`` |
| ``Increase font size`` | ``Increase font size`` |
| ``Increase segment order`` | ``Increase segment order`` |
| ``Input has {{numStreamsTotal}} tracks`` | ``Input has {{numStreamsTotal}} tracks`` |
| ``Instead of video apparently starting at 0, you can offset by a specified value. This only applies to the preview inside LosslessCut and does not modify the file in any way. (Useful for viewing/cutting videos according to timecodes)`` | ``Instead of video apparently starting at 0, you can offset by a specified value. This only applies to the preview inside LosslessCut and does not modify the file in any way. (Useful for viewing/cutting videos according to timecodes).`` |
| ``Invalid character(s) found in key`` | ``Invalid character found in key`` |
| ``Invalid date, use e.g. {{example}} or {{now}}`` | ``Invalid date, use e.g. {{example}} or {{now}}`` |
| ``Invalid duration`` | ``Invalid duration`` |
| ``Invalid EDL data found`` | ``Invalid EDL data found`` |
| ``Invalid input`` | ``Invalid input`` |
| ``Invalid number entered`` | ``Invalid number entered`` |
| ``Invalid start or end value. Must contain a number of seconds`` | ``Invalid start or end value. Must contain a number of seconds.`` |
| ``Invalid timecode format`` | ``Invalid timecode format`` |
| ``Invert all segments on timeline`` | ``Invert all segments on timeline`` |
| ``Invert segment selection`` | ``Invert segment selection`` |
| ``Invert selected segments`` | ``Invert selected segments`` |
| ``Invert timeline trackpad/wheel direction?`` | ``Invert timeline trackpad/wheel direction`` |
| ``It's generally recommended to set this to one of: {{values}}`` | ``It's generally recommended to set this to one of: {{values}}`` |
| ``Jump & seek to first segment`` | ``Jump & seek to first segment`` |
| ``Jump & seek to last segment`` | ``Jump & seek to last segment`` |
| ``Jump & seek to next segment`` | ``Jump & seek to next segment`` |
| ``Jump & seek to previous segment`` | ``Jump & seek to previous segment`` |
| ``Jump to current segment's end time`` | ``Jump to current segment's end time`` |
| ``Jump to current segment's start time`` | ``Jump to current segment's start time`` |
| ``Jump to end of video`` | ``Jump to end of video`` |
| ``Jump to end time`` | ``Jump to end time`` |
| ``Jump to first segment`` | ``Jump to first segment`` |
| ``Jump to last segment`` | ``Jump to last segment`` |
| ``Jump to next segment`` | ``Jump to next segment`` |
| ``Jump to previous segment`` | ``Jump to previous segment`` |
| ``Jump to start of video`` | ``Jump to start of video`` |
| ``Jump to start time`` | ``Jump to start time`` |
| ``kbit/s`` | ``kbit/s`` |
| ``Keep`` | ``Keep`` |
| ``Keep every nth keyframe. Use the value "1" to keep all keyframes`` | ``Keep every nth keyframe. Use the value "1" to keep all keyframes`` |
| ``Keep or discard all tracks`` | ``Keep or discard all tracks`` |
| ``Keep or discard audio tracks`` | ``Keep or discard audio tracks`` |
| ``Keep or discard subtitle tracks`` | ``Keep or discard subtitle tracks`` |
| ``Keep or discard thumbnail tracks`` | ``Keep or discard thumbnail tracks`` |
| ``Keep or discard video tracks`` | ``Keep or discard video tracks`` |
| ``Keep selected segments`` | ``Keep selected segments`` |
| ``Keep?`` | ``Keep`` |
| ``Keeping {{numStreamsToCopy}} tracks`` | ``Keeping {{numStreamsToCopy}} tracks`` |
| ``Key frames will show on the timeline. You need to zoom in to view them`` | ``Key frames will show on the timeline. You need to zoom in to view them.`` |
| ``Keyboard & mouse shortcuts`` | ``Keyboard & mouse shortcuts`` |
| ``Keyboard, mouse and input`` | ``Keyboard, mouse and input`` |
| ``Keyframe cut`` | ``Keyframe cut`` |
| ``Keyframe cut disabled`` | ``Keyframe cut disabled`` |
| ``Keyframe cut enabled`` | ``Keyframe cut enabled`` |
| ``Keyframe cut mode`` | ``Keyframe cut mode`` |
| ``Label current segment`` | ``Label current segment`` |
| ``Label segment`` | ``Label segment`` |
| ``Label selected segments`` | ``Label selected segments`` |
| ``Language`` | ``Language`` |
| ``Language should be a 3-letter ISO 639-2 code`` | ``Language should be a 3-letter ISO 639-2 code`` |
| ``Last ffmpeg commands`` | ``Last ffmpeg commands`` |
| ``Learn more`` | ``Learn more`` |
| ``Learn More`` | ``Learn More`` |
| ``Left`` | ``Left`` |
| ``Less than 2 frames found`` | ``Less than 2 frames found`` |
| ``Licenses`` | ``Licenses`` |
| ``Light`` | ``Light`` |
| ``Load overview`` | ``Load overview`` |
| ``Load segments from the new file, but keep the current media`` | ``Load segments from the new file, but keep the current media`` |
| ``Loaded existing preview file: {{ fileName }}`` | ``Loaded existing preview file: {{ fileName }}`` |
| ``Loading`` | ``Loading`` |
| ``Loading file`` | ``Loading file`` |
| ``Loading subtitle`` | ``Loading subtitle`` |
| ``Lock/unlock output format`` | ``Lock/unlock output format`` |
| ``Log file`` | ``Log file`` |
| ``Longest`` | ``Longest`` |
| ``Loop beginning and end of current segment`` | ``Loop beginning and end of current segment`` |
| ``Loop current segment`` | ``Loop current segment`` |
| ``Loop selected segments in order`` | ``Loop selected segments in order`` |
| ``Lossless rotation might not work with this file format. You may try changing to MP4`` | ``Lossless rotation might not work with this file format. You may try changing to MP4.`` |
| ``LosslessCut project`` | ``LosslessCut project`` |
| ``Losslessly change the display aspect ratio of this track at the container level.`` | ``Losslessly change the display aspect ratio of this track at the container level.`` |
| ``Losslessly change the sample aspect ratio (SAR) of this track with a bitstream filter.`` | ``Losslessly change the sample aspect ratio (SAR) of this track with a bitstream filter.`` |
| ``Losslessly crop pixels from each edge.`` | ``Losslessly crop pixels from each edge.`` |
| ``Losslessly download a whole media file from the specified URL, mux it into an mkv file and open it in LosslessCut. This can be useful if you need to download a video from a website, e.g. a HLS streaming video. For example in Chrome you can open Developer Tools and view the network traffic, find the playlist (e.g. m3u8) and copy paste its URL here.`` | ``Losslessly download a whole media file from the specified URL, mux it into an mkv file and open it in LosslessCut. This can be useful if you need to download a video from a website, e.g. a HLS streaming video. For example in Chrome you can open Developer Tools and view the network traffic, find the playlist (e.g. m3u8) and copy paste its URL here.`` |
| ``Lossy mode`` | ``Lossy mode`` |
| ``Make cursor time zero`` | ``Make cursor time zero`` |
| ``Make sure that the FFmpeg executable exists:`` | ``Make sure that the FFmpeg executable exists:`` |
| ``Make sure you have no overlapping segments.`` | ``Make sure you have no overlapping segments.`` |
| ``Manipulate segments on timeline`` | ``Manipulate segments on timeline`` |
| ``Manually input current segment's end time`` | ``Manually input current segment's end time`` |
| ``Manually input current segment's start time`` | ``Manually input current segment's start time`` |
| ``Markers`` | ``Markers`` |
| ``Markers are segments without an end time and will not be exported. Convert markers to segments by setting their end time.`` | ``Markers are segments without an end time and will not be exported. Convert markers to segments by setting their end time.`` |
| ``Markers:`` | ``Markers:`` |
| ``Max length`` | ``Max length`` |
| ``Maximize`` | ``Maximize`` |
| ``Merge & Separate`` | ``Merge & Separate`` |
| ``Merge cuts`` | ``Merge cuts`` |
| ``Merge files`` | ``Merge files`` |
| ``Merge finished`` | ``Merge finished`` |
| ``Merge options`` | ``Merge options`` |
| ``Merge/concatenate files`` | ``Merge/concatenate files`` |
| ``Merge/concatenate with current file`` | ``Merge/concatenate with current file`` |
| ``Merged output file name:`` | ``Merged output file name:`` |
| ``Merging`` | ``Merging`` |
| ``Meta`` | ``Meta`` |
| ``Metadata`` | ``Metadata`` |
| ``Millisecond fractions`` | ``Millisecond fractions`` |
| ``Mini-waveform has been enabled. Click again to enable full-screen waveform`` | ``Mini-waveform has been enabled. Click again to enable full-screen waveform`` |
| ``Minimize`` | ``Minimize`` |
| ``Minimum change between two frames to be considered a new scene. A value between 0.3 and 0.5 is generally a sane choice.`` | ``Minimum change between two frames to be considered a new scene. A value between 0.3 and 0.5 is generally a sane choice.`` |
| ``Minimum numeric padded length`` | ``Minimum numeric padded length`` |
| ``Mismatches detected`` | ``Mismatches detected`` |
| ``More settings`` | ``More settings`` |
| ``Mouse click and drag`` | ``Mouse click and drag`` |
| ``Mouse scroll/wheel up/down`` | ``Mouse scroll/wheel up/down`` |
| ``Mouse wheel frame seek modifier key`` | ``Mouse wheel frame seek modifier key`` |
| ``Mouse wheel keyframe seek modifier key`` | ``Mouse wheel keyframe seek modifier key`` |
| ``Mouse wheel zoom modifier key`` | ``Mouse wheel zoom modifier key`` |
| ``MP4/MOV may not keep these keys unless "{{option}}" is enabled: {{keys}}`` | ``MP4/MOV may not keep these keys unless "{{option}}" is enabled: {{keys}}`` |
| ``Mute preview`` | ``Mute preview`` |
| ``Mute preview? (will not affect output)`` | ``Mute preview (will not affect output)?`` |
| ``N/A`` | ``N/A`` |
| ``Nearest keyframe`` | ``Nearest keyframe`` |
| ``Never`` | ``Never`` |
| ``New version!`` | ``New version!`` |
| ``Next file`` | ``Next file`` |
| ``Next keyframe`` | ``Next keyframe`` |
| ``No`` | ``No`` |
| ``No binding`` | ``No binding`` |
| ``No file is loaded`` | ``No file is loaded`` |
| ``No files found in folder`` | ``No files found in folder`` |
| ``No GPS points found`` | ``No GPS points found`` |
| ``No rows found`` | ``No rows found`` |
| ``No segment to split. Please move cursor over the segment you want to split`` | ``No segment to split. Please move cursor over the segment you want to split.`` |
| ``No segments match this expression.`` | ``No segments match this expression.`` |
| ``No segments to export.`` | ``No segments to export.`` |
| ``No tracks match this expression.`` | ``No tracks match this expression.`` |
| ``No tracks selected for export`` | ``No tracks selected for export`` |
| ``No valid segments found`` | ``No valid segments found`` |
| ``No VTS vob files found in folder`` | ``No VTS vob files found in folder`` |
| ``Non-global`` | ``Non-global`` |
| ``None`` | ``None`` |
| ``Normal cut`` | ``Normal cut`` |
| ``Not all formats support all track types, and LosslessCut is unable to properly cut some track types, so you may have to sacrifice some tracks by disabling them in order to get correct result.`` | ``Not all formats support all track types, and LosslessCut is unable to properly cut some track types, so you may have to sacrifice some tracks by disabling them in order to get correct result.`` |
| ``Note that also other settings from the normal export dialog apply to this merge function. For more information about all options, see the export dialog.`` | ``Note that also other settings from the normal export dialog apply to this merge function. For more information about all options, see the export dialog.`` |
| ``Note that depending on input parameters, up to {{estimatedMaxNumFiles}} files may be produced!`` | ``Note that depending on input parameters, up to {{estimatedMaxNumFiles}} files may be produced!`` |
| ``Note that this is not supported in all video players.`` | ``Note that this is not supported in all video players.`` |
| ``Note that this only applies when extracting multiple frames. When "Frame number" is selected, frame numbers are relative to the start of the segment (starting from 1).`` | ``Note that this only applies when extracting multiple frames. When "Frame number" is selected, frame numbers are relative to the start of the segment (starting from 1).`` |
| ``Note: Keyframe cut is recommended for most common files`` | ``Note: Keyframe cut is recommended for most common files`` |
| ``Now`` | ``Now`` |
| ``Offset`` | ``Offset`` |
| ``OK`` | ``OK`` |
| ``One frame back`` | ``One frame back`` |
| ``One frame forward`` | ``One frame forward`` |
| ``Open`` | ``Open`` |
| ``Open file`` | ``Open file`` |
| ``Open folder`` | ``Open folder`` |
| ``Open link in browser`` | ``Open link in browser`` |
| ``Open media from URL`` | ``Open media from URL`` |
| ``Open next file`` | ``Open next file`` |
| ``Open previous file`` | ``Open previous file`` |
| ``Open selected file`` | ``Open selected file`` |
| ``Open the file`` | ``Open the file`` |
| ``Open the file instead of the current one`` | ``Open the file instead of the current one`` |
| ``Open URL`` | ``Open URL`` |
| ``OpenTimelineIO`` | ``OpenTimelineIO`` |
| ``Options`` | ``Options`` |
| ``Options affecting exported files`` | ``Options affecting exported files`` |
| ``Original size`` | ``Original size`` |
| ``Other`` | ``Other`` |
| ``Other operations`` | ``Other operations`` |
| ``Output actions`` | ``Output actions`` |
| ``Output container format:`` | ``Output container format:`` |
| ``Output file already exists, refusing to overwrite. You can turn on overwriting in settings.`` | ``Output file already exists, refusing to overwrite. You can turn on overwriting in settings.`` |
| ``Output file name is the same as the source file name. This increases the risk of accidentally overwriting or deleting source files!`` | ``Output file name is the same as the source file name. This increases the risk of accidentally overwriting or deleting source files!`` |
| ``Output file name template`` | ``Output file name template`` |
| ``Output file name template results in duplicate file names (you are trying to export multiple files with the same name). You can fix this for example by adding the "{{segNumVariable}}" variable.`` | ``Output file name template results in duplicate file names (you are trying to export multiple files with the same name). You can fix this for example by adding the "{{segNumVariable}}" variable.`` |
| ``Output file name will not be sanitized, and any special characters will be preserved. This may cause the export to fail and can cause other funny issues. Use at your own risk!`` | ``Output file name will not be sanitized, and any special characters will be preserved. This may cause the export to fail and can cause other funny issues. Use at your own risk!`` |
| ``Output file names are not sanitized. Try to enable sanitazion or check your segment labels for invalid characters.`` | ``Output file names are not sanitized. Try to enable sanitazion or check your segment labels for invalid characters.`` |
| ``Output name(s):_one`` | ``Output file name:`` |
| ``Output name(s):_other`` | ``Output file names:`` |
| ``Output video frame rate (frames per second)`` | ``Output video frame rate (frames per second)`` |
| ``Overwrite existing files`` | ``Overwrite existing files`` |
| ``Overwrite files when exporting, if a file with the same name as the output file name exists?`` | ``Overwrite files when exporting, if a file with the same name as the output file name exists`` |
| ``Overwrite output setting is disabled and some files might have been skipped.`` | ``Overwrite output setting is disabled and some files might have been skipped.`` |
| ``Pan timeline`` | ``Pan timeline`` |
| ``Parameter`` | ``Parameter`` |
| ``Parameters`` | ``Parameters`` |
| ``Paste`` | ``Paste`` |
| ``Paste or type a YouTube chapters description or textual chapter description`` | ``Paste or type a YouTube chapters description or textual chapter description`` |
| ``Pause`` | ``Pause`` |
| ``PBF files`` | ``PBF files`` |
| ``Permanently delete`` | ``Permanently delete`` |
| ``Permanently delete the files if trash fails?`` | ``Permanently delete the files if trash fails`` |
| ``Play`` | ``Play`` |
| ``Play current segment once`` | ``Play current segment once`` |
| ``Play selected segments in order`` | ``Play selected segments in order`` |
| ``Play/pause`` | ``Play/pause`` |
| ``Play/pause (no reset speed)`` | ``Play/pause (no reset speed)`` |
| ``Playback`` | ``Playback`` |
| ``Playback rate`` | ``Playback rate`` |
| ``Playback/preview segments only`` | ``Playback/preview segments only`` |
| ``Please confirm`` | ``Please confirm`` |
| ``Please confirm folder`` | ``Please confirm folder`` |
| ``Please confirm that you want to extract all tracks as separate files`` | ``Please confirm that you want to extract all tracks as separate files`` |
| ``Please enter a JavaScript expression.`` | ``Please enter a JavaScript expression.`` |
| ``Please enter a number from 1 to {{n}} to be the new order for the current segment`` | ``Please enter a number from 1 to {{n}} to be the new order for the current segment`` |
| ``Please enter a valid number.`` | ``Please enter a valid number.`` |
| ``Please input a valid duration. Example: {{example}}`` | ``Please input a valid duration. Example: {{example}}`` |
| ``Please input a valid format.`` | ``Please input a valid format.`` |
| ``Please input a valid number of segments`` | ``Please input a valid number of segments`` |
| ``Please input a valid size. Example: {{example}}`` | ``Please input a valid size. Example: {{example}}`` |
| ``Please press your desired key combination. Make sure it doesn't conflict with any other binding or system hotkeys.`` | ``Please press your desired key combination. Make sure it doesn't conflict with any other binding or system hotkeys.`` |
| ``Please select a working directory first`` | ``Please select a working directory first`` |
| ``Please send us an email where you describe what you were doing.`` | ``Please send us an email where you describe what you were doing.`` |
| ``Please test the output file in your desired player/editor before you delete the source file.`` | ``Please test the output file in your desired player/editor before you delete the source file.`` |
| ``Please test the output files in your desired player/editor before you delete the source files.`` | ``Please test the output files in your desired player/editor before you delete the source files.`` |
| ``PotPlayer Bookmarks (.pbf)`` | ``PotPlayer Bookmarks (.pbf)`` |
| ``Precise`` | ``Precise`` |
| ``Prefer strong colors`` | ``Prefer strong colors`` |
| ``Preserve all MOV/MP4 metadata tags (e.g. EXIF, GPS position etc.) from source file? Note that some players have trouble playing back files where all metadata is preserved, like iTunes and other Apple software`` | ``Preserve all MOV/MP4 metadata tags (e.g. EXIF, GPS position etc.) from source file? Note that some players have trouble playing back files where all metadata is preserved, like iTunes and other Apple software.`` |
| ``Preserve all MP4/MOV metadata?`` | ``Preserve all MP4/MOV metadata`` |
| ``Preserve chapters`` | ``Preserve chapters`` |
| ``Preserve metadata`` | ``Preserve metadata`` |
| ``Preserve original metadata when merging? (slow)`` | ``Preserve original metadata when merging (slow)`` |
| ``Press confirm to grant LosslessCut access to write the project file (due to App Sandbox restrictions).`` | ``Press confirm to grant LosslessCut access to write the project file (due to App Sandbox restrictions).`` |
| ``Preview`` | ``Preview`` |
| ``Previous file`` | ``Previous file`` |
| ``Previous keyframe`` | ``Previous keyframe`` |
| ``Prompts and dialogs`` | ``Prompts and dialogs`` |
| ``Quit LosslessCut`` | ``Quit LosslessCut`` |
| ``Read all keyframes`` | ``Read all keyframes`` |
| ``Read more`` | ``Read more`` |
| ``Read more: {{url}}`` | ``Read more: {{url}}`` |
| ``Reading all keyframes`` | ``Reading all keyframes`` |
| ``Redo`` | ``Redo`` |
| ``Reduce motion in user interface`` | ``Reduce motion in user interface`` |
| ``Reload current media`` | ``Reload current media`` |
| ``Remember window size and position`` | ``Remember window size and position`` |
| ``Remove`` | ``Remove`` |
| ``Remove current segment`` | ``Remove current segment`` |
| ``Remove current segment cutpoint`` | ``Remove current segment cutpoint`` |
| ``Remove cutpoint from segment {{segmentNumber}}`` | ``Remove cutpoint from segment {{segmentNumber}}`` |
| ``Remove key binding`` | ``Remove key binding`` |
| ``Remove segment`` | ``Remove segment`` |
| ``Remove selected segments`` | ``Remove selected segments`` |
| ``Reorder segments by start time`` | ``Reorder segments by start time`` |
| ``Replace`` | ``Replace`` |
| ``Report`` | ``Report`` |
| ``Report an error`` | ``Report an error`` |
| ``Report error`` | ``Report error`` |
| ``Reset`` | ``Reset`` |
| ``Reset all changes`` | ``Reset all changes`` |
| ``Reset all changes to files and tracks?`` | ``Reset all changes to files and tracks?`` |
| ``Reset font size`` | ``Reset font size`` |
| ``Resulting segment file names_one`` | ``Resulting file name`` |
| ``Resulting segment file names_other`` | ``Resulting file names`` |
| ``Right`` | ``Right`` |
| ``Rotation preview`` | ``Rotation preview`` |
| ``Same directory as input file`` | ``Same directory as input file`` |
| ``Sanitize file names`` | ``Sanitize file names`` |
| ``Save`` | ``Save`` |
| ``Save output to path:`` | ``Save output to path:`` |
| ``Screenshot captured clipboard`` | ``Screenshot captured to clipboard`` |
| ``Screenshot captured to:`` | ``Screenshot captured to:`` |
| ``See <1>Help</1>`` | ``See <1>Help</1>`` |
| ``See <1>Help</1> menu for help`` | ``See <1>Help</1> menu for help`` |
| ``Seek backward 1% of timeline at current zoom`` | ``Seek backward 1% of timeline at current zoom`` |
| ``Seek forward 1% of timeline at current zoom`` | ``Seek forward 1% of timeline at current zoom`` |
| ``Seek next keyframe`` | ``Seek next keyframe`` |
| ``Seek one frame`` | ``Seek one frame`` |
| ``Seek one key frame`` | ``Seek one key frame`` |
| ``Seek previous keyframe`` | ``Seek previous keyframe`` |
| ``Seek to timecode`` | ``Seek to timecode`` |
| ``Seeking`` | ``Seeking`` |
| ``Segment duration less than 5 seconds`` | ``Segment duration less than 5 seconds`` |
| ``Segment label (exact)`` | ``Segment label (exact)`` |
| ``Segment label (regexp)`` | ``Segment label (regexp)`` |
| ``Segment label (starts with)`` | ``Segment label (starts with)`` |
| ``Segment manipulation mouse modifier key`` | ``Segment manipulation mouse modifier key`` |
| ``Segment mode: "{{mode1}}" will create segments bounding the black sections. "{{mode2}}" will create segments that start/stop at the center of each black section.`` | ``Segment mode: "{{mode1}}" will create segments bounding the black sections. "{{mode2}}" will create segments that start/stop at the center of each black section.`` |
| ``Segment mode: "{{mode1}}" will create segments bounding the silent sections. "{{mode2}}" will create segments that start/stop at the center of each silent section.`` | ``Segment mode: "{{mode1}}" will create segments bounding the silent sections. "{{mode2}}" will create segments that start/stop at the center of each silent section.`` |
| ``Segment start time must precede end time`` | ``Segment start time must precede end time`` |
| ``Segment start to previous keyframe and end to next keyframe`` | ``Segment start to previous keyframe and end to next keyframe`` |
| ``Segment starts after 01:00`` | ``Segment starts after 01:00`` |
| ``Segment tag value`` | ``Segment tag value`` |
| ``Segment tags`` | ``Segment tags`` |
| ``Segments`` | ``Segments`` |
| ``Segments and cut points`` | ``Segments and cut points`` |
| ``Segments to chapters`` | ``Segments to chapters`` |
| ``Segments to chapters mode is active, this means that the file will not be cut. Instead chapters will be created from the segments.`` | ``Segments to chapters mode is active, this means that the file will not be cut. Instead chapters will be created from the segments.`` |
| ``Segments to export:`` | ``Segments to export:`` |
| ``Segments total:`` | ``Segments total:`` |
| ``Select a different output <1>Format</1> (<3>matroska</3> and <5>mp4</5> support most codecs)`` | ``Select a different output <1>Format</1> (<3>matroska</3> and <5>mp4</5> support most codecs)`` |
| ``Select All`` | ``Select All`` |
| ``Select all markers`` | ``Select all markers`` |
| ``Select all segments`` | ``Select all segments`` |
| ``Select custom FFmpeg directory`` | ``Select custom FFmpeg directory`` |
| ``Select next segment`` | ``Select next segment`` |
| ``Select only this segment`` | ``Select only this segment`` |
| ``Select output folder`` | ``Select output folder`` |
| ``Select playback quality`` | ``Select playback quality`` |
| ``Select previous segment`` | ``Select previous segment`` |
| ``Select segments`` | ``Select segments`` |
| ``Select segments at cursor`` | ``Select segments at cursor`` |
| ``Select segments by expression`` | ``Select segments by expression`` |
| ``Select segments by label`` | ``Select segments by label`` |
| ``Send problem report`` | ``Send problem report`` |
| ``Separate files`` | ``Separate files`` |
| ``Set a different <1>Working directory</1>`` | ``Set a different <1>Working directory</1>`` |
| ``Set current frame as cover art`` | ``Set current frame as cover art`` |
| ``Set custom start offset/timecode`` | ``Set custom start offset/timecode`` |
| ``Set custom start time offset`` | ``Set custom start time offset`` |
| ``Set file modification date/time of output files to:`` | ``Set file modification date/time of output files to:`` |
| ``Set minimum silence duration that will be converted into a segment.`` | ``Set minimum silence duration that will be converted into a segment.`` |
| ``Set noise tolerance. Can be specified in dB (in case "dB" is appended to the specified value) or amplitude ratio. Default is -60dB, or 0.001.`` | ``Set noise tolerance. Can be specified in dB (in case "dB" is appended to the specified value) or amplitude ratio. Default is -60dB, or 0.001.`` |
| ``Set output rotation. Current: `` | ``Set output rotation. Current: `` |
| ``Set the minimum detected black duration expressed in seconds. It must be a non-negative floating point number.`` | ``Set the minimum detected black duration expressed in seconds. It must be a non-negative floating point number.`` |
| ``Set the threshold for considering a picture "black".`` | ``Set the threshold for considering a picture "black".`` |
| ``Set the threshold for considering a pixel "black".`` | ``Set the threshold for considering a pixel "black".`` |
| ``Setting`` | ``Setting`` |
| ``Settings`` | ``Settings`` |
| ``Shift`` | ``Shift`` |
| ``Shift all end times`` | ``Shift all end times`` |
| ``Shift all segments on the timeline by this amount. Negative values will be shifted back, while positive value will be shifted forward in time.`` | ``Shift all segments on the timeline by this amount. Negative values will be shifted back, while positive value will be shifted forward in time.`` |
| ``Shift all segments on timeline`` | ``Shift all segments on timeline`` |
| ``Shift all start times`` | ``Shift all start times`` |
| ``Shift by seconds`` | ``Shift by seconds`` |
| ``Shift end by`` | ``Shift end by`` |
| ``Shift segments`` | ``Shift segments`` |
| ``Shift start by`` | ``Shift start by`` |
| ``Shift the timestamps of all tracks in this file by a specified number of seconds, relative to other files. Positive values will delay the file's tracks, negative will advance it.`` | ``Shift the timestamps of all tracks in this file by a specified number of seconds, relative to other files. Positive values will delay the file's tracks, negative will advance it.`` |
| ``Shift timestamps so that the first timestamp is 0. (LosslessCut default)`` | ``Shift timestamps so that the first timestamp is 0 (LosslessCut default).`` |
| ``Shift timestamps to make them non-negative. Also note that this affects only leading negative timestamps, and not non-monotonic negative timestamps.`` | ``Shift timestamps to make them non-negative. Also note that this affects only leading negative timestamps, and not non-monotonic negative timestamps.`` |
| ``Shortest`` | ``Shortest`` |
| ``Show`` | ``Show`` |
| ``Show advanced options`` | ``Show advanced options`` |
| ``Show advanced settings`` | ``Show advanced settings`` |
| ``Show export options screen before exporting?`` | ``Show export options screen before exporting`` |
| ``Show GPS map`` | ``Show GPS map`` |
| ``Show informational in-app notifications`` | ``Show informational in-app notifications`` |
| ``Show keyframes`` | ``Show keyframes`` |
| ``Show notifications`` | ``Show notifications`` |
| ``Show sidebar`` | ``Show sidebar`` |
| ``Show this dialog every time?`` | ``Show this dialog every time`` |
| ``Show this page before exporting?`` | ``Show this page before exporting`` |
| ``Show thumbnails`` | ``Show thumbnails`` |
| ``Show waveform`` | ``Show waveform`` |
| ``Shrink segments -5 sec`` | ``Shrink segments -5 sec`` |
| ``Shuffle segments order`` | ``Shuffle segments order`` |
| ``Slow down playback`` | ``Slow down playback`` |
| ``Slow down playback more`` | ``Slow down playback more`` |
| ``Slow: Low quality encode`` | ``Slow: Low quality encode`` |
| ``Slow: Low quality encode (no audio)`` | ``Slow: Low quality encode (no audio)`` |
| ``Slowest: High quality encode`` | ``Slowest: High quality encode`` |
| ``Smart cut (experimental):`` | ``Smart cut (experimental):`` |
| ``Smart cut auto detect bitrate`` | ``Smart cut auto detect bitrate`` |
| ``Smart cut is experimental and will not work on all files.`` | ``Smart cut is experimental and will not work on all files.`` |
| ``Smart cut is not possible when FPS is unknown`` | ``Smart cut is not possible when FPS is unknown`` |
| ``Snapshot capture format`` | ``Snapshot capture format`` |
| ``Snapshot capture method`` | ``Snapshot capture method`` |
| ``Snapshot capture quality`` | ``Snapshot capture quality`` |
| ``Snapshots and frame extraction`` | ``Snapshots and frame extraction`` |
| ``Some extra tracks have been discarded. You can change this option before merging.`` | ``Some extra tracks have been discarded. You can change this option before merging.`` |
| ``Something went wrong`` | ``Something went wrong`` |
| ``Sort items`` | ``Sort items`` |
| ``Source code`` | ``Source code`` |
| ``Source file no longer exists or is not accessible. Please check that it is still in its original location and that you have permission to access it.`` | ``Source file no longer exists or is not accessible. Please check that it is still in its original location and that you have permission to access it.`` |
| ``Source file's time minus segment end cut time`` | ``Source file's time minus segment end cut time`` |
| ``Source file's time plus segment start cut time`` | ``Source file's time plus segment start cut time`` |
| ``Speed up playback`` | ``Speed up playback`` |
| ``Speed up playback more`` | ``Speed up playback more`` |
| ``Split segment at cursor`` | ``Split segment at cursor`` |
| ``Start`` | ``Start`` |
| ``Start current segment at current time`` | ``Start current segment at current time`` |
| ``Start of video`` | ``Start of video`` |
| ``Start over`` | ``Start over`` |
| ``Start time must be before end time`` | ``Start time must be before end time`` |
| ``Start times as YouTube Chapters`` | ``Start times as YouTube Chapters`` |
| ``Step backward 1 frame`` | ``Step backward 1 frame`` |
| ``Step forward 1 frame`` | ``Step forward 1 frame`` |
| ``Store in working directory`` | ``Store in working directory`` |
| ``Store next to media file`` | ``Store next to media file`` |
| ``Store project file (.llc) in the working directory or next to loaded media file?`` | ``Store project file (.llc) in the working directory or next to loaded media file`` |
| ``Stretch to window`` | ``Stretch to window`` |
| ``subtitle`` | ``subtitle`` |
| ``Subtitle`` | ``Subtitle`` |
| ``Subtitles (SRT)`` | ``Subtitles (SRT)`` |
| ``Success!`` | ``Success!`` |
| ``Suggestions`` | ``Suggestions`` |
| ``System default`` | ``System default`` |
| ``System language`` | ``System language`` |
| ``Template error: {{error}}`` | ``Template error: {{error}}`` |
| ``Text chapters / YouTube`` | ``Text chapters / YouTube`` |
| ``The audio track is not supported while previewing. You can convert to a supported format from the menu`` | ``The audio track is not supported while previewing. You can convert to a supported format from the menu`` |
| ``The expression must return an object`` | ``The expression must return an object`` |
| ``The file name template is missing {{ext}} and will result in a file without the suggested extension. This may result in an unplayable output file.`` | ``The file name template is missing {{ext}} and will result in a file without the suggested extension. This may result in an unplayable output file.`` |
| ``The language tag (ISO 639-2 code). For example "eng" for English. This is used by some players to select the appropriate audio/subtitle track based on the user's language preferences.`` | ``The language tag (ISO 639-2 code). For example "eng" for English. This is used by some players to select the appropriate audio/subtitle track based on the user's language preferences.`` |
| ``The last executed ffmpeg commands will show up here after you run operations. You can copy them to clipboard and modify them to your needs before running on your command line.`` | ``The last executed ffmpeg commands will show up here after you run operations. You can copy them to clipboard and modify them to your needs before running on your command line.`` |
| ``The media file referenced by the project file you tried to open does not exist in the same directory as the project file: {{mediaFileName}}`` | ``The media file referenced by the project file you tried to open does not exist in the same directory as the project file: {{mediaFileName}}`` |
| ``The media you tried to open does not exist`` | ``The media you tried to open does not exist`` |
| ``The operation failed`` | ``The operation failed`` |
| ``The output location has no storage space remaining. Please free up some space and try again.`` | ``The output location has no storage space remaining. Please free up some space and try again.`` |
| ``The size of the merged output file ({{outputFileTotalSize}}) differs from the total size of source files ({{sourceFilesTotalSize}}) by more than {{maxDiffPercent}}%. This could indicate that there was a problem during the merge.`` | ``The size of the merged output file ({{outputFileTotalSize}}) differs from the total size of source files ({{sourceFilesTotalSize}}) by more than {{maxDiffPercent}}%. This could indicate that there was a problem during the merge.`` |
| ``The video inside segments will be discarded, while the video surrounding them will be kept.`` | ``The video inside segments will be discarded, while the video surrounding them will be kept.`` |
| ``The video inside segments will be kept, while the video outside will be discarded.`` | ``The video inside segments will be kept, while the video outside will be discarded.`` |
| ``Theme`` | ``Theme`` |
| ``There is a known issue in FFmpeg with cutting FLAC files. The file will be re-encoded, which is still lossless, but the export may be slower.`` | ``There is a known issue in FFmpeg with cutting FLAC files. The file will be re-encoded, which is still lossless, but the export may be slower.`` |
| ``There is a known issue with cutting iPhone HEVC videos. The output file may not work in all players.`` | ``There is a known issue with cutting iPhone HEVC videos. The output file may not work in all players.`` |
| ``There is a known problem with this file type, and the output might not be playable. You can work around this problem by enabling the "Experimental flag" under Settings.`` | ``There is a known problem with this file type, and the output might not be playable. You can work around this problem by enabling the "Experimental flag" under Settings.`` |
| ``These options will let you convert files to a format that is supported by the player. You can try different options and see which works with your file. Note that the conversion is for preview only. When you run an export, the output will still be lossless with full quality`` | ``These options will let you convert files to a format that is supported by the player. You can try different options and see which works with your file. Note that the conversion is for preview only. When you run an export, the output will still be lossless with full quality.`` |
| ``This allows you to specify custom FFmpeg and FFprobe binaries to use. Make sure the "ffmpeg" and "ffprobe" executables exist in the same directory, and then select the directory.`` | ``This allows you to specify custom FFmpeg and FFprobe binaries to use. Make sure the "ffmpeg" and "ffprobe" executables exist in the same directory, and then select the directory.`` |
| ``This dialog can be used to concatenate files in series, e.g. one after the other:\n[file1][file2][file3]\nIt can NOT be used for merging tracks in parallell (like adding an audio track to a video).\nMake sure all files are of the exact same codecs & codec parameters (fps, resolution etc).`` | ``This dialog can be used to concatenate files in series, e.g. one after the other:\n[file1][file2][file3]\nIt can NOT be used for merging tracks in parallel (like adding an audio track to a video).\nMake sure all files are of the exact same codecs & codec parameters (fps, resolution, etc).`` |
| ``This experimental feature will re-encode the part of the video from the cutpoint until the next keyframe in order to attempt to make a 100% accurate cut. Only works on some files. I've had success with some h264 files, and only a few h265 files. See more here: {{url}}`` | ``This experimental feature will re-encode the part of the video from the cutpoint until the next keyframe in order to attempt to make a 100% accurate cut. Only works on some files. I've had success with some h264 files, and only a few h265 files. See more here: {{url}}`` |
| ``This file contains an audio track that FFmpeg is unable to mux into the MP4 format, so MOV has been auto-selected as the default output format.`` | ``This file contains an audio track that FFmpeg is unable to mux into the MP4 format, so MOV has been auto-selected as the default output format.`` |
| ``This file does not have a valid duration. This may cause issues. You can try to fix the file's duration from the File menu`` | ``This file does not have a valid duration. This may cause issues. You can try to fix the file's duration from the File menu`` |
| ``This file has embedded chapters. Do you want to import the chapters as cut-segments?`` | ``This file has embedded chapters. Do you want to import the chapters as cut-segments?`` |
| ``This gives you an overview of the export and allows you to customise more parameters before exporting, like changing the output file name.`` | ``This gives you an overview of the export and allows you to customise more parameters before exporting, like changing the output file name.`` |
| ``This is hardcoded by FFmpeg and cannot be changed.`` | ``This is hardcoded by FFmpeg and cannot be changed.`` |
| ``This is where working files and exported files are stored.`` | ``This is where working files and exported files are stored.`` |
| ``This option allows you to shift all segment start times forward by one or more frames before cutting. This can be useful if the output video starts from the wrong (preceding) keyframe.`` | ``This option allows you to shift all segment start times forward by one or more frames before cutting. This can be useful if the output video starts from the wrong (preceding) keyframe.`` |
| ``This option lets you losslessly change the speed at which media players will play back the exported file. For example if you double the FPS, the playback speed will double (and duration will halve), however all the frames will be intact and played back (but faster). Be careful not to set it too high, as the player might not be able to keep up (playback CPU usage will increase proportionally to the speed!)`` | ``This option lets you losslessly change the speed at which media players will play back the exported file. For example if you double the FPS, the playback speed will double (and duration will halve), however all the frames will be intact and played back (but faster). Be careful not to set it too high, as the player might not be able to keep up (playback CPU usage will increase proportionally to the speed!)`` |
| ``This track has been edited`` | ``This track has been edited`` |
| ``thumbnail`` | ``thumbnail`` |
| ``Timeline keyboard seek acceleration`` | ``Timeline keyboard seek acceleration`` |
| ``Timeline keyboard seek interval`` | ``Timeline keyboard seek interval`` |
| ``Timeline keyboard seek interval (longer)`` | ``Timeline keyboard seek interval (longer)`` |
| ``Timeline keyboard seek interval (longest)`` | ``Timeline keyboard seek interval (longest)`` |
| ``Timeline trackpad/wheel sensitivity`` | ``Timeline trackpad/wheel sensitivity`` |
| ``Timeline/zoom operations`` | ``Timeline/zoom operations`` |
| ``Times in seconds (CSV)`` | ``Times in seconds (CSV)`` |
| ``Timestamps (CSV)`` | ``Timestamps (CSV)`` |
| ``Timestamps (TSV/TXT)`` | ``Timestamps (TSV/TXT)`` |
| ``Title`` | ``Title`` |
| ``Toggle {{type}} tracks`` | ``Toggle {{type}} tracks`` |
| ``Toggle advanced view`` | ``Toggle advanced view`` |
| ``Toggle all tracks`` | ``Toggle all tracks`` |
| ``Toggle current segment selected`` | ``Toggle current segment selected`` |
| ``Toggle dark mode`` | ``Toggle dark mode`` |
| ``Toggle Developer Tools`` | ``Toggle Developer Tools`` |
| ``Toggle Full Screen`` | ``Toggle Full Screen`` |
| ``Toggle tracks by expression`` | ``Toggle tracks by expression`` |
| ``Toggle tracks using current filter`` | ``Toggle tracks using current filter`` |
| ``Toggle zoom between 1x and a calculated comfortable zoom level`` | ``Toggle zoom between 1x and a calculated comfortable zoom level`` |
| ``Tools`` | ``Tools`` |
| ``Top`` | ``Top`` |
| ``Total seconds`` | ``Total seconds`` |
| ``Track`` | ``Track`` |
| ``Track {{num}} info`` | ``Track {{num}} info`` |
| ``Track {{trackNumbers}} is HEVC without the "{{tag}}" codec tag, so it may not play on Apple devices (QuickTime, Safari, iOS). You can set the tag in the track editor.`` | ``Track {{trackNumbers}} is HEVC without the "{{tag}}" codec tag, so it may not play on Apple devices (QuickTime, Safari, iOS). You can set the tag in the track editor.`` |
| ``Track has been extracted`` | ``Track has been extracted`` |
| ``Tracks`` | ``Tracks`` |
| ``Tracks with at least 720p video`` | ``Tracks with at least 720p video`` |
| ``Tracks with H264 codec`` | ``Tracks with H264 codec`` |
| ``Trash auto-generated files`` | ``Trash auto-generated files`` |
| ``Trash original source file`` | ``Trash original source file`` |
| ``Trash project LLC file`` | ``Trash project LLC file`` |
| ``Treat source file modification date/time as:`` | ``Treat source file modification date/time as:`` |
| ``Tried to create too many segments (max {{maxSegmentsAllowed}}.)`` | ``Tried to create too many segments (max {{maxSegmentsAllowed}}).`` |
| ``Troubleshooting`` | ``Troubleshooting`` |
| ``Try both <1>Normal cut</1> and <3>Keyframe cut</3>`` | ``Try both <1>Normal cut</1> and <3>Keyframe cut</3>`` |
| ``Try each of the following before merging again:`` | ``Try each of the following before merging again:`` |
| ``Try one of the following before exporting again:`` | ``Try one of the following before exporting again:`` |
| ``Try to automatically convert to supported format when opening unsupported file?`` | ``Try to automatically convert to supported format when opening unsupported file`` |
| ``Try with a <1>Different file</1>`` | ``Try with a <1>Different file</1>`` |
| ``TXT files`` | ``TXT files`` |
| ``Unable to delete file`` | ``Unable to delete file`` |
| ``Unable to export this file`` | ``Unable to export this file`` |
| ``Unable to export unprocessable streams.`` | ``Unable to export unprocessable streams.`` |
| ``Unable to merge files`` | ``Unable to merge files`` |
| ``Unable to move file to trash. Do you want to permanently delete it?`` | ``Unable to move file to trash. Do you want to permanently delete it?`` |
| ``Unable to playback this file. Try to convert to supported format from the menu`` | ``Unable to playback this file. Try to convert to supported format from the menu.`` |
| ``Unable to save project file`` | ``Unable to save project file`` |
| ``Unable to save your preferences. Try to disable any anti-virus`` | ``Unable to save your preferences. Try to disable any anti-virus.`` |
| ``Unchanged`` | ``Unchanged`` |
| ``Undo`` | ``Undo`` |
| ``Unprocessable streams were exported as separate files.`` | ``Unprocessable streams were exported as separate files.`` |
| ``Unsupported file`` | ``Unsupported file`` |
| ``Use "{{tag}}"`` | ``Use "{{tag}}"`` |
| ``Use + and - for relative seek`` | ``Use + and - for relative seek`` |
| ``Use this for all files until LosslessCut is restarted?`` | ``Use this for all files until LosslessCut is restarted`` |
| ``User interface`` | ``User interface`` |
| ``Using built-in ffmpeg`` | ``Using built-in ffmpeg`` |
| ``Using external ffmpeg`` | ``Using external ffmpeg`` |
| ``Value must be shorter than total duration ({{totalDuration}})`` | ``Value must be shorter than total duration ({{totalDuration}})`` |
| ``Variables`` | ``Variables`` |
| ``video`` | ``video`` |
| ``Video FPS`` | ``Video FPS`` |
| ``Video preview scaling`` | ``Video preview scaling`` |
| ``Video track`` | ``Video track`` |
| ``Video tracks`` | ``Video tracks`` |
| ``View`` | ``View`` |
| ``Warning: Cutting thumbnail tracks is known to cause problems. Consider disabling track {{trackNumber}}.`` | ``Warning: Cutting thumbnail tracks is known to cause problems. Consider disabling track {{trackNumber}}.`` |
| ``Waveform height`` | ``Waveform height`` |
| ``We are on the first frame`` | ``We are on the first frame`` |
| ``We are on the first keyframe`` | ``We are on the first keyframe`` |
| ``We are on the last frame`` | ``We are on the last frame`` |
| ``What do you want to do after exporting a file or when pressing the "delete source file" button?`` | ``What do you want to do after exporting a file or when pressing the "delete source file" button?`` |
| ``What's new in LosslessCut?`` | ``What's new in LosslessCut?`` |
| ``When merging, do you want to create chapters in the merged file, according to the cut segments? NOTE: This may dramatically increase processing time`` | ``When merging, do you want to create chapters in the merged file, according to the cut segments? NOTE: This may dramatically increase processing time.`` |
| ``When merging, do you want to preserve metadata from your original file? NOTE: This may dramatically increase processing time`` | ``When merging, do you want to preserve metadata from your original file? NOTE: This may dramatically increase processing time.`` |
| ``When merging, it's generally recommended to set this to "make_non_negative"`` | ``When merging, it's generally recommended to set this to "make_non_negative"`` |
| ``When tracks have different lengths, do you want to make the output file as long as the longest or the shortest track?`` | ``When tracks have different lengths, do you want to make the output file as long as the longest or the shortest track?`` |
| ``When you export, selected segments on the timeline will be KEPT - the surrounding areas will be REMOVED.`` | ``When you export, selected segments on the timeline will be KEPT - the surrounding areas will be REMOVED.`` |
| ``When you export, selected segments on the timeline will be REMOVED - the surrounding areas will be KEPT`` | ``When you export, selected segments on the timeline will be REMOVED - the surrounding areas will be KEPT`` |
| ``Where do you want to save output files?`` | ``Where do you want to save output files?`` |
| ``Where do you want to save output files? Make sure there is enough free space in this folder`` | ``Where do you want to save output files? Make sure there is enough free space in this folder.`` |
| ``Whether or not to sanitize output file names (sanitizing removes special characters)`` | ``Whether or not to sanitize output file names (sanitizing removes special characters)`` |
| ``Whether to preserve chapters from source file.`` | ``Whether to preserve chapters from source file.`` |
| ``Whether to preserve metadata from source file. Default: Global (file metadata), per-track and per-chapter metadata will be copied. Non-global: Only per-track and per-chapter metadata will be copied. None: No metadata will be copied`` | ``Whether to preserve metadata from source file. Default: Global (file metadata), per-track and per-chapter metadata will be copied. Non-global: Only per-track and per-chapter metadata will be copied. None: No metadata will be copied.`` |
| ``Width`` | ``Width`` |
| ``Will now cut at the exact position, but may leave an empty portion at the beginning of the file. You may have to set the cutpoint a few frames before the next keyframe to achieve a precise cut`` | ``Will now cut at the exact position, but may leave an empty portion at the beginning of the file. You may have to set the cutpoint a few frames before the next keyframe to achieve a precise cut.`` |
| ``Will now cut at the nearest keyframe before the desired start cutpoint. This is recommended for most files.`` | ``Will now cut at the nearest keyframe before the desired start cutpoint. This is recommended for most files.`` |
| ``Window`` | ``Window`` |
| ``With "keyframe cut", we will cut at the nearest keyframe before the desired start cutpoint. This is recommended for most files. With "Normal cut" you may have to manually set the cutpoint a few frames before the next keyframe to achieve a precise cut`` | ``With "keyframe cut", we will cut at the nearest keyframe before the desired start cutpoint. This is recommended for most files. With "Normal cut" you may have to manually set the cutpoint a few frames before the next keyframe to achieve a precise cut.`` |
| ``Working dir set`` | ``Working dir set`` |
| ``Working dir unset`` | ``Working dir unset`` |
| ``Working directory`` | ``Working directory`` |
| ``XML files`` | ``XML files`` |
| ``Yes`` | ``Yes`` |
| ``You are in simple mode, meaning some functionality has been simplified or hidden.`` | ``You are in simple mode, meaning some functionality has been simplified or hidden.`` |
| ``You are not allowed to write the output file. This probably means that the file already exists with the wrong permissions, or you don't have write permissions to the output folder.`` | ``You are not allowed to write the output file. This probably means that the file already exists with the wrong permissions, or you don't have write permissions to the output folder.`` |
| ``You can customize the file name of the merged file using special variables.`` | ``You can customize the file name of the merged file using special variables.`` |
| ``You can customize the file name of the output segment(s) using special variables._one`` | ``You can customize the file name of the output using special variables.`` |
| ``You can customize the file name of the output segment(s) using special variables._other`` | ``You can customize the file name of the output segments using special variables.`` |
| ``You do not have permission to access this file`` | ``You do not have permission to access this file`` |
| ``You have configured a custom FFmpeg directory. You may change or reset it in Settings.`` | ``You have configured a custom FFmpeg directory. You may change or reset it in Settings.`` |
| ``You have enabled the "invert segments" mode <1></1> which will cut away selected segments instead of keeping them. But there is no space between any segments, or at least two segments are overlapping. This would not produce any output. Either make room between segments or click the Yinyang <3></3> symbol below to disable this mode. Alternatively you may combine overlapping segments from the menu.`` | ``You have enabled the "invert segments" mode <1></1> which will cut away selected segments instead of keeping them. But there is no space between any segments, or at least two segments are overlapping. This would not produce any output. Either make room between segments or click the Yinyang <3></3> symbol below to disable this mode. Alternatively you may combine overlapping segments from the menu.`` |
| ``You have no write access to the directory of this file`` | ``You have no write access to the directory of this file`` |
| ``You have no write access to the directory of this file, please select a custom working dir`` | ``You have no write access to the directory of this file, please select a custom working dir`` |
| ``You might want to redact any sensitive information like paths.`` | ``You might want to redact any sensitive information like paths and GPS location.`` |
| ``You need to open a media file first`` | ``You need to open a media file first`` |
| ``You opened a new file. What do you want to do?`` | ``You opened a new file. What do you want to do?`` |
| ``YouTube Chapters`` | ``YouTube Chapters`` |
| ``YouTube video description\n00:00 Intro\n00:01 Chapter 2\n00:00:02.123 Chapter 3`` | ``YouTube video description\n00:00 Intro\n00:01 Chapter 2\n00:00:02.123 Chapter 3`` |
| ``Zoom`` | ``Zoom`` |
| ``Zoom in more to view waveform`` | ``Zoom in more to view waveform`` |
| ``Zoom in timeline`` | ``Zoom in timeline`` |
| ``Zoom in/out timeline`` | ``Zoom in/out timeline`` |
| ``Zoom out timeline`` | ``Zoom out timeline`` |

---

## Appendix B — Bundled "What's new" content (`src/renderer/src/versions.json`)

Each entry: version and optional `highlightsMd` (markdown; `- (Platform) …` list items are filtered per platform). Reproduced verbatim:

### 3.64.0

````text
(no highlights)
````

### 3.66.1

````text
- ‼️ Upgraded Electron to 38 - They dropped support for macOS 11
- 🆕 Markers: Segments that don't have any end time are now considered "markers". They are rendered differently, and are excluded from exports. Markers can be useful for bookmarking locations on the timeline and all markers can be batch exported as screenshots.
- 🔈 Play multiple audio tracks simultaneously (with FFmpeg-assisted playback)
- ✅ Remember segment selected/deselected state inside `.llc` file
- 💿 Split timeline by byte size
- Modify segments by JavaScript expression
- Upgraded FFmpeg to 8.0
- Drastically improve performance of FFmpeg-assisted playback for non-natively supported codecs/formats
- Improve UI performance and increase max segments to 1000
- Toggle tracks by expression
- CSV export/import tags as extra columns
- New keyboard actions:
  - `toggleDarkMode`: Toggle dark mode
  - `toggleStripCurrentFilter`: Toggle tracks using current filter
  - `toggleStripAll`: Keep or discard all tracks
  - `toggleStripSubtitle`: Keep or discard subtitle tracks
  - `toggleStripVideo`: Keep or discard video tracks
  - `selectSegmentsAtCursor`
  - `makeCursorTimeZero`: Allow setting timeline zero offset to current cursor time - this effectively also means allowing a negative time offset
- New shortcuts:
  - <kbd>shift</kbd>+<kbd>alt</kbd>+<kbd>up</kbd> Jump & seek to previous segment
  - <kbd>shift</kbd>+<kbd>alt</kbd>+<kbd>down</kbd> Jump & seek to next segment
  - <kbd>shift</kbd>+<kbd>alt</kbd>+<kbd>pageup</kbd> Jump & seek to first segment
  - <kbd>shift</kbd>+<kbd>alt</kbd>+<kbd>pagedown</kbd> Jump & seek to last segment
- Add new file name template variables:
  - `CUT_DURATION`
  - `CUT_FROM_NUM`
  - `CUT_TO_NUM`
  - `FILE_EXPORT_COUNT`
  - `EXPORT_COUNT`
  - `SEG_LABEL` (cut+merge mode)
- Change `SEG_NUM` and `SEG_NUM_INT` variables: they will now correspond to the original index of the segment as shown in the number on the segment list. New variables `SELECTED_SEG_NUM` and `SELECTED_SEG_NUM_INT` can be used for previous behavior (where the numbering is based on the segment's number in the list of *selected* segments).
- All segments will now have a start time defined - `.llc` project file version bumped to v2 (to migrate missing `start` times). Missing end time now means that the segment is a marker (previously it meant the segment extended to end of timeline).

````

### 3.67.0

````text
- Improve UI, accessibility and dark/light mode
- Allow <kbd>Shift</kbd> + mouse click/drag to move/resize segments (configurable modifier key)
- Use native web keyboard events: This makes keybindings consistently independent of keyboard layout.
- New action `play-selected-segments` (play once, no loop)
- Use file name template also for merge files
- Persist more app state
- New, improved reduce motion setting to override OS default
- Dialog button positions are now OS-dependent
- Add "What's new" (this dialog!)

````

### 3.67.1

````text
- Improve concat dialog
- Enable system language support
- Capture snapshot to clipboard `captureSnapshotToClipboard`
- Bugfixes and improvements

````

### 3.67.2

````text
- Remove "Fix video codec tag / ID" option: **Codec tag will no longer be auto corrected**, as it turned out to cause problems with some files. Instead you can override codec tag for individual tracks in the "tracks" dialog
- Add a `hevc_metadata=aud=insert` bitstream filter in the track editor
- New action `generateOverviewWaveform` to generate a full waveform overview
- Minor improvements and fixes

````

### 3.68.0

````text
- Changed: Invert scroll zoom direction
- Changed: `toggleStripAll` action to not invert selection - instead actually toggle all on/off
- New setting: When opening a new file, ask about import chapters: "Always", "never" or "ask"
- Add "Copy to clipboard and close" button for YouTube chapters
- Add new keyboard actions for existing functions
  - `selectSegmentsByLabel`
  - `selectSegmentsByExpr`
  - `labelSelectedSegments`
  - `mutateSegmentsByExpr`
- Add new template variable `FILES` for all templates. It is a list of `SourceFile` objects.
- Enable language Norsk Bokmål 🇳🇴
- Bugfixes, improvements and dependency upgrades

````

### 3.69.0

````text
- Add lossless cropping & aspect ratio override via bitstream and container metadata
- Alow shifting tracks for each file (`-itsoffset`)
- Add "decimate video" tool to filter away all non-keyframes
- Move timecode out of timeline and make it copy-able
- Add new "opposing" align mode
- Add FFmpeg `-hwaccel auto` setting for hardware acceleration of certain operations
- Show keyboard shortcuts inside button tooltips in UI
- Warn if trying to cut with too few keyframes around cutpoint
- Changed: New, advanced output directory selector
- Changed: Preserve chapters when merging files that already have chapters
- Changed: Don't merge adjacent segments in combineOverlappingSegments
- Changed: Don't transfer segment name when filling gaps
- Changed: Always scroll *up* to zoom in
- Many other improvements and fixes

````

### 3.70.0

````text
- Upgrade bundled FFmpeg to 8.1 (fixes security vulnerability CVE-2026-8461)
- New "Theme" setting: Follow the OS dark/light theme, or force dark or light
- Metadata editor: Copy metadata from another track or file, apply a value to all tracks of the same type, and suggestions for common codec tags, language codes and keys
- Edited tracks and files are now highlighted, and changes can be reset per track, per file or all at once
- New setting "Video preview scaling", e.g. to not upscale small videos
- Change FPS dialog now accepts fractions like `30000/1001`
- Press Escape to leave an input field (or Enter to commit a cut time) so that keyboard shortcuts work again
- Compensate for FFmpeg seeking too early in MKV/WebM files with B-frames, which made keyframe cuts start from the previous keyframe
- Fix wrong duration when cutting files with cover art, and audio-only cuts starting off
- (Linux) AppImage no longer requires libfuse2, and LosslessCut is now available as "Open with" app
- Changed: "Create segments from keyframes" moved to the Segments menu
- Changed: HTTP API now rejects requests coming from web browsers
- Many other improvements and fixes

````

### 3.70.1

````text
- (Windows) Fix FFmpeg missing from the x64 build

````

### 3.70.2

````text
- (Windows) Fix detecting silent and black scenes, which found nothing in 3.70.0 and 3.70.1
- Fix extracting attachments showing an error even though they were extracted, and a warning about unprocessable streams when exporting files with attachments
- Help links now open the documentation on losslesscut.app

````

### 3.70.3

````text
- (Microsoft Store) Fix Help > Configuration file and Help > Log file showing an error instead of opening the file

````

