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

test('settings offer and save processing devices independently', async () => {
    const preferences = fs.readFileSync('public/static/modules/analysis-preferences.js', 'utf8');
    const settings = fs.readFileSync('public/static/modules/settings.js', 'utf8');
    const makeSelect = () => ({
        value: 'cpu',
        replaceChildren(...options) { this.options = options; },
        add(option) { this.options.push(option); },
    });
    const gigaam = makeSelect();
    const diarization = makeSelect();
    const elements = {
        gigaamDevice: gigaam, diarizationDevice: diarization,
        modelAnalysis: { value: 'analysis' }, modelChat: { value: 'chat' },
        modelReasoning: { value: 'auto' }, modelTranscription: { value: 'whisper' },
        transcriptionMode: { value: 'local' },
    };
    const saved = [];
    const context = {
        document: { getElementById: id => elements[id] },
        Option: function (label, value) { this.label = label; this.value = value; },
        API_BASE_URL: '',
        fetch: async (_url, request) => {
            saved.push(JSON.parse(request.body));
            return { ok: true, json: async () => ({ settings: {} }) };
        },
    };
    const result = await vm.runInNewContext([
        preferences,
        settings,
        `(async () => {
            renderSettings = () => {};
            syncSettingsActions = () => {};
            setSettingsFeedback = () => {};
            connectionSettings = {};
            const gigaam = document.getElementById('gigaamDevice');
            const diarization = document.getElementById('diarizationDevice');
            fillDeviceSelect(gigaam, 'cpu', 'directml');
            fillDeviceSelect(diarization, 'cpu', 'vulkan');
            savedValues.set('gigaamDevice', gigaam.value);
            savedValues.set('diarizationDevice', diarization.value);
            diarization.value = 'gpu';
            await saveSettingGroup('transcription');
            const selected = diarization.value;
            fillDeviceSelect(diarization, 'gpu', null);
            return { selected };
        })()`,
    ].join('\n'), context);
    assert.deepEqual(gigaam.options.map(option => option.value), ['cpu', 'gpu']);
    assert.equal(gigaam.value, 'cpu');
    assert.equal(result.selected, 'gpu');
    assert.deepEqual(saved, [{ diarization_device: 'gpu' }]);
    assert.deepEqual(diarization.options.map(option => option.value), ['cpu']);
    assert.equal(diarization.value, 'cpu');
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
            startAnalysis: (transcribeOnly = false) => actions.push(transcribeOnly),
        },
    );
    handlers.get('transcribeOnlyBtn')();
    handlers.get('analyzeBtn')();
    assert.deepEqual(actions, [true, false]);
});

test('audio upload polls a background job and keeps the transcript when reporting fails', async () => {
    const source = fs.readFileSync('public/static/app.js', 'utf8');
    const requests = [];
    const pending = [];
    const result = { status: 'transcribed', transcription: 'Готовый текст' };
    const responses = [
        { status: 202, json: async () => ({ job_id: 'job-1' }) },
        { status: 202, json: async () => ({ status: 'processing', progress: { phase: 'reporting' } }) },
        { status: 503, ok: false, json: async () => result },
    ];
    const submit = vm.runInNewContext(
        `${source.slice(source.indexOf('async function submitAudioJob'), source.indexOf('function currentTranscriptExportSource'))}\nsubmitAudioJob`,
        {
            API_BASE_URL: '',
            setTimeout: resolve => resolve(),
            fetch: async (url, options) => {
                requests.push([url, options?.method || 'GET']);
                return responses.shift();
            },
        },
    );
    assert.equal(await submit({}, (snapshot, processing) => pending.push([snapshot, processing])), result);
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

