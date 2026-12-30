const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const vm = require('node:vm');
const history = require('../public/static/history-utils.js');
const migrate = require('../public/static/preferences-migration.js');

test('labels one-on-one reports in history', () => {
  assert.equal(history.typeLabel('OneOnOne'), 'Встреча один на один');
  assert.equal(globalThis.OpenSpeekHistoryUtils, globalThis.RMbotHistoryUtils);
});

test('migrates legacy preferences without overwriting newer values', () => {
  const values = new Map([['rmbot.theme', 'dark'], ['rmbot.view', 'history'], ['openspeek.view', 'analysis']]);
  const storage = { getItem: key => values.get(key) ?? null, setItem: (key, value) => values.set(key, value) };
  migrate(storage);
  assert.equal(values.get('openspeek.theme'), 'dark');
  assert.equal(values.get('openspeek.view'), 'analysis');
  assert.equal(values.get('rmbot.theme'), 'dark');
});

test('transcription settings keep the local/cloud choice and omit device selectors', () => {
    const html = fs.readFileSync('app/settings.html', 'utf8');
    assert.match(html, /id="transcriptionMode"/);
    assert.doesNotMatch(html, /id="(?:gigaamDevice|diarizationDevice)"/);
});

test('dictation is opt-in and accepts a shortcut from Windows keys or the clipboard', async () => {
    const html = fs.readFileSync('app/settings.html', 'utf8');
    assert.match(html, /<input type="text" id="nativeShortcut"/);
    assert.match(html, /role="switch" id="nativeDictationEnabled" disabled/);
    const controls = new Map(['nativeShortcut', 'nativeDictationEnabled', 'nativeAutoPaste', 'nativeShortcutSave'].map(id => [id, {
        disabled: true,
        handlers: {},
        select() {},
        addEventListener(event, handler) { this.handlers[event] = handler; },
    }]));
    const saved = [];
    await vm.runInNewContext(fs.readFileSync('public/static/modules/native-settings.js', 'utf8'), {
        document: { getElementById: id => controls.get(id) },
        initSettingsSwitch: input => checked => { input.checked = checked; },
        setSettingsFeedback() {},
        setSettingsDirty() {},
        window: { async __openSpeekInvoke(command, args) {
            if (command === 'get_dictation_preferences') return { shortcut: 'q', enabled: false };
            if (command === 'get_auto_paste') return false;
            assert.equal(command, 'set_dictation_preferences');
            saved.push({ ...args.preferences });
            return args.preferences;
        } },
    });
    const input = controls.get('nativeShortcut');
    const enabled = controls.get('nativeDictationEnabled');
    const apply = controls.get('nativeShortcutSave');
    assert.equal(input.value, 'q');
    assert.equal(enabled.checked, false);
    assert.equal(apply.disabled, true);

    input.handlers.keydown({
        code: 'KeyV', key: 'v', ctrlKey: true,
        preventDefault: () => assert.fail('Paste must reach the text field'),
    });
    input.handlers.keydown({
        code: 'Insert', key: 'Insert', shiftKey: true,
        preventDefault: () => assert.fail('Shift+Insert must reach the text field'),
    });
    input.handlers.keydown({
        code: 'Equal', key: '+', shiftKey: true,
        preventDefault: () => assert.fail('Typing + must reach the text field'),
    });
    input.handlers.paste({
        clipboardData: { getData: () => ' Ctrl + Alt + K\n' },
        preventDefault() {},
    });
    assert.equal(apply.disabled, false);
    await apply.handlers.click();
    assert.equal(input.value, 'Ctrl+Alt+K');

    enabled.checked = true;
    enabled.handlers.input();
    input.handlers.keydown({
        code: 'KeyU', key: 'г', ctrlKey: true, altKey: true,
        preventDefault() {}, stopPropagation() {},
    });
    assert.equal(input.value, 'Ctrl+Alt+U');
    await apply.handlers.click();
    assert.deepEqual(saved, [
        { shortcut: 'Ctrl+Alt+K', enabled: false },
        { shortcut: 'Ctrl+Alt+U', enabled: true },
    ]);
});

test('desktop file actions work without inline handlers in the application markup', () => {
    const html = fs.readFileSync('app/legacy.html', 'utf8');
    const app = fs.readFileSync('public/static/app.js', 'utf8');
    assert.doesNotMatch(html, /\son(?:click|change)\s*=/i);
    const handlers = new Map();
    const actions = [];
    vm.runInNewContext(
        app.slice(app.indexOf('function bindDesktopActions()'), app.indexOf("audioInput.addEventListener('change'")),
        {
            document: {
                getElementById: id => ({
                    addEventListener(event, handler) {
                        assert.match(html, new RegExp(`id="${id}"`));
                        assert.equal(event, 'click');
                        handlers.set(id, handler);
                    },
                }),
                querySelectorAll: () => [],
            },
            currentResultChoice: () => ({transcribeOnly: !actions.length, cleanup: false}),
            startAnalysis: (transcribeOnly = false) => actions.push(transcribeOnly),
        },
    );
    handlers.get('analyzeBtn')();
    handlers.get('analyzeBtn')();
    assert.deepEqual(actions, [true, false]);
});

test('stopped audio polling resumes the same background job and keeps the transcript when reporting fails', async () => {
    const source = fs.readFileSync('public/static/app.js', 'utf8');
    const requests = [];
    const pending = [];
    const result = { status: 'transcribed', transcription: 'Готовый текст' };
    const responses = [
        { status: 202, json: async () => ({ job_id: 'job-1' }) },
        { status: 202, json: async () => ({ status: 'processing', progress: { phase: 'reporting' } }) },
        { status: 503, ok: false, json: async () => result },
    ];
    const waits = [];
    const notes = [];
    const displayed = [];
    const context = {
        AUDIO_JOB_ENDPOINT: '/api/analyze_audio/jobs',
        pendingAudioJob: null, analysisInProgress: false, recoveryDeleting: false, CLOUD_TRANSCRIPTION_MODE: 'cloud',
        hideError() {},
        updatePrimaryActionState() {},
        feedStart() {},
        startAudioProgress() {},
        feedProgressDone() {},
        feedNote: message => notes.push(message),
        analyzeAudio: () => context.submitAudioJob({}),
        displayResults: result => displayed.push(result),
        startAnalysisWait() {
            const controller = new AbortController();
            waits.push(controller);
            return { signal: controller.signal, finish() {} };
        },
        updateAudioProgress(snapshot, processing) {
            pending.push([snapshot, processing]);
            if (processing) waits[0].abort();
        },
        setTimeout: resolve => resolve(),
        fetch: async (url, options) => {
            requests.push([url, options?.method || 'GET']);
            assert.ok(!options?.signal?.aborted);
            return responses.shift();
        },
    };
    vm.runInNewContext(
        source.slice(source.indexOf('async function runAnalysis'), source.indexOf('async function analyzeText'))
        + source.slice(source.indexOf('async function submitAudioJob'), source.indexOf('function currentTranscriptExportSource')),
        context,
    );
    await context.runAnalysis({ source: { label: 'sample.wav' } });
    assert.equal(context.pendingAudioJob.id, 'job-1');
    assert.match(notes[0], /Вернуться к обработке/);
    assert.deepEqual(displayed, []);
    await context.runAnalysis(context.pendingAudioJob);
    assert.equal(context.pendingAudioJob, null);
    assert.deepEqual(displayed, [result]);
    assert.deepEqual(requests, [
        ['/api/analyze_audio/jobs', 'POST'],
        ['/api/analyze_audio/jobs/job-1', 'GET'],
        ['/api/analyze_audio/jobs/job-1', 'GET'],
    ]);
    assert.deepEqual(pending, [
        [{ status: 'processing', progress: { phase: 'reporting' } }, true],
        [result, false],
    ]);
});


test('transcript correction is requested for calls and uploaded media, even without a report', async () => {
    const source = fs.readFileSync('public/static/app.js', 'utf8');
    let preference = null;
    const analyze = vm.runInNewContext(
        fs.readFileSync('public/static/modules/prefs.js', 'utf8') + '\n' +
        `${source.slice(source.indexOf('async function analyzeAudio('), source.indexOf('const AUDIO_PHASE_STEPS'))}\nanalyzeAudio`,
        {
            FormData,
            transcriptionModeSelect: { value: 'local' },
            CLOUD_TRANSCRIPTION_MODE: 'cloud',
            MIN_RECORDING_BYTES: 1,
            recordedSpeakerLayout: 'mixed',
            recordedParticipantCount: 2,
            CALL_CLEANUP_STORAGE_KEY: 'openspeek.callTranscriptCleanup',
            localStorage: { getItem: () => preference },
            analysisType: { value: 'Arbitrary' },
            lengthMode: { value: 'Medium' },
            callRecordingId: 'native-recording',
            feedProgressStep() {},
            confirmTextDestination: async () => ({provider:'test',model:'test',revision:'test'}),
            submitAudioJob: fields => fields.get('cleanup_transcript'),
        },
    );
    const audio = new Blob(['wav bytes']);
    assert.equal(await analyze(true, { recording: audio }), 'false');
    preference = 'true';
    assert.equal(await analyze(true, { recording: audio }), 'true');
    assert.equal(await analyze(true, { file: audio }), 'true');
    assert.equal(await analyze(false, { file: audio }), 'true');
    preference = 'false';
    assert.equal(await analyze(false, { recording: audio }), 'false');
});

test('a native recording starts from disk and sends only analysis fields', async () => {
    const source = fs.readFileSync('public/static/app.js', 'utf8');
    const requests = [];
    const submit = vm.runInNewContext(
        `${source.slice(source.indexOf('async function submitAudioJob'), source.indexOf('function currentTranscriptExportSource'))}\nsubmitAudioJob`,
        {
            API_BASE_URL: '',
            AUDIO_JOB_ENDPOINT: '/api/analyze_audio/jobs',
            fetch: async (url, options) => {
                requests.push([url, options]);
                return { status: 202, json: async () => ({ job_id: 'job-1' }) };
            },
        },
    );
    const form = new FormData();
    form.append('file', new Blob(['wav bytes']), 'recording.wav');
    form.append('source_kind', 'call_recording');
    assert.equal(await submit(form, 'recording-1'), 'job-1');
    assert.equal(requests[0][0], '/api/recording/recording-1/jobs');
    assert.deepEqual(JSON.parse(requests[0][1].body), { source_kind: 'call_recording' });
    assert.equal(requests.length, 1);
});

test('opening a text report keeps its source without offering an audio transcript', async () => {
    const source = fs.readFileSync('public/static/modules/results.js', 'utf8');
    let record;
    let report;
    const context = {
        API_BASE_URL: '',
        historyDetailToken: 0,
        clearChatDraft() {},
        currentAnalysisId: null,
        analysisType: { options: [] },
        resultsSection: { scrollIntoView() {} },
        HistoryUtils: history,
        canSwitchTranscript: () => true,
        transcriptInProgress: () => false,
        fetch: async () => ({ ok: true, json: async () => ({ status: 'success', analysis: record }) }),
        resetVariants() {},
        renderAnalysisMetadata() {},
        updateResultTitle() {},
        renderAnalysisWarnings() {},
        feedShowReport: value => { report = value; },
        showResults() {},
        setVariantActionsEnabled() {},
        syncRecentSelection() {},
        loadChatHistory() {},
        console,
    };
    vm.runInNewContext(
        source.slice(source.indexOf('async function loadAnalysisDetail'), source.indexOf('async function deleteAnalysis')),
        context,
    );
    const base = { analysis_result: 'Отчёт', transcription: 'Исходный текст', subtitle_timing: 'unavailable' };
    record = { ...base, source_kind: 'text', original_filename: 'Встреча.txt' };
    assert.equal(await context.loadAnalysisDetail(1), true);
    assert.equal(report.transcription, null);
    assert.equal(context.currentTranscription, base.transcription);
    record = base;
    assert.equal(await context.loadAnalysisDetail(2), true);
    assert.equal(report.transcription, null);
    record = { ...base, transcription_engine: 'gigaam-v4-e2e-ctc-int8' };
    assert.equal(await context.loadAnalysisDetail(3), true);
    assert.equal(report.transcription, base.transcription);
});
