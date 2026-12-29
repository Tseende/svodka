const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const vm = require('node:vm');

const source = name => fs.readFileSync('public/static/modules/' + name + '.js', 'utf8');
const read = file => fs.readFileSync('app/' + file, 'utf8');
const noop = () => {};

test('keyboard navigation updates the heading and selected panel together, without leaving an active call', () => {
    const markup = read('legacy.html');
    const panels = { sourceHeading: {}, callRecordBtn: { disabled: false } };
    let focused, keydown;
    const tabs = Array.from(markup.matchAll(/role="tab"[^>]+aria-controls="([^"]+)"[^>]+data-mode="([^"]+)"/g),
        ([, panel, mode]) => {
            assert.ok(markup.includes('id="' + panel + '" role="tabpanel"'));
            panels[panel] = {};
            return {
                dataset: { mode }, getAttribute: () => panel, addEventListener: noop,
                setAttribute(name, value) { this[name] = value; }, focus() { focused = this; },
            };
        });
    assert.equal(tabs.length, 3);
    panels.inputTabs = { querySelectorAll: () => tabs, querySelector: noop,
        addEventListener(key, handler) { if (key === 'keydown') keydown = handler; } };
    const ctx = {
        document: { getElementById: id => panels[id] },
        matchMedia: () => ({ matches: true, addEventListener: noop }),
        ResizeObserver: class { observe() {} },
        currentInputMode: 'record', callRecordingActive: true, callParticipants: {},
        callVoice: { pausePlayback: noop }, updatePrimaryActionState: noop, showError: noop,
    };
    vm.runInNewContext(source('input-tabs') + '\ninitInputTabs(); setInputMode("record");', ctx);
    focused = tabs[0];
    const press = key => keydown({ target: focused, key, preventDefault: noop });
    press('End');
    assert.equal(ctx.currentInputMode, 'record');
    assert.equal(panels.sourceHeading.textContent, 'Запись встречи');
    ctx.callRecordingActive = false;
    for (const [key, title, id] of [['End','Текст встречи','textPanel'], ['ArrowLeft','Импорт файлов','uploadPanel'], ['Home','Запись встречи','recordPanel']]) {
        press(key);
        assert.equal(panels.sourceHeading.textContent, title);
        assert.equal(panels[id].hidden, false);
        assert.equal(focused['aria-selected'], 'true');
        assert.equal(tabs.filter(tab => tab.tabIndex === 0).length, 1);
    }
});

test('processing actions follow the active source and keep pending recording recovery available', () => {
    const nodes = { analysisActions: {}, cleanupNotice: {}, resumeAudioJobBtn: {}, correctedTranscriptBtn: {} };
    const ctx = {
        document: { getElementById: id => nodes[id] }, currentInputMode: 'upload',
        selectedUploadFile: null, textInput: { value: '' }, recordedBlob: null, callRecordingId: null,
        callRecordingPendingRead: false, callRecordingActive: false, analysisInProgress: false,
        pendingAudioJob: null, transcriptInProgress: () => false, isTextFile: file => file?.name.endsWith('.txt'),
        localStorage: { getItem: () => 'true' }, CALL_CLEANUP_STORAGE_KEY: 'cleanup',
        analyzeBtn: {}, analysisType: { value: 'test' }, clearBtn: {}, callParticipants: {}, transcribeOnlyBtn: {},
    };
    vm.runInNewContext(source('prefs'), ctx);
    const check = hidden => {
        ctx.updatePrimaryActionState();
        assert.equal(nodes.analysisActions.hidden, hidden);
    };
    check(true);
    ctx.selectedUploadFile = { name: 'demo.wav' };
    check(false);
    assert.equal(nodes.correctedTranscriptBtn.hidden, false);
    ctx.currentInputMode = 'text';
    check(true);
    ctx.textInput.value = 'Пример';
    check(false);
    assert.equal(ctx.transcribeOnlyBtn.hidden, true);
    assert.equal(nodes.correctedTranscriptBtn.hidden, true);
    ctx.currentInputMode = 'record';
    check(true);
    ctx.callRecordingPendingRead = true;
    check(false);
    assert.equal(ctx.analyzeBtn.disabled, true);
});

test('TinyASR uses the current button text as its accessible name', () => {
    const markup = read('settings.html');
    assert.doesNotMatch(markup, /<label for="tinyAsrDownload"/);
    assert.match(markup, /id="tinyAsrDownload" aria-describedby="tinyAsrStatus">Скачать TinyASR/);
});
