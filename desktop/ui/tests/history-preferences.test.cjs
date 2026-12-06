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


test('a native recording starts from disk and sends only analysis fields', async () => {
    const source = fs.readFileSync('public/static/app.js', 'utf8');
    const requests = [];
    const submit = vm.runInNewContext(
        `${source.slice(source.indexOf('async function submitAudioJob'), source.indexOf('function currentTranscriptExportSource'))}\nsubmitAudioJob`,
        {
            API_BASE_URL: '',
            setTimeout: resolve => resolve(),
            fetch: async (url, options) => {
                requests.push([url, options]);
                return requests.length === 1
                    ? { status: 202, json: async () => ({ job_id: 'job-1' }) }
                    : { status: 200, ok: true, json: async () => ({ status: 'success' }) };
            },
        },
    );
    const form = new FormData();
    form.append('file', new Blob(['wav bytes']), 'recording.wav');
    form.append('source_kind', 'call_recording');
    await submit(form, null, undefined, 'recording-1');
    assert.equal(requests[0][0], '/api/recording/recording-1/jobs');
    assert.deepEqual(JSON.parse(requests[0][1].body), { source_kind: 'call_recording' });
    assert.equal(requests[1][0], '/api/analyze_audio/jobs/job-1');
});
