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
    const nodes = {
        analysisActions: {}, resumeAudioJobBtn: {}, quickSettings: {}, resultChoice: {}, resultReport: { checked: false },
        templateGroup: {}, editionGroup: {}, transcriptEdition: { value: 'raw' },
        analyzeLabel: {}, analyzeIcon: { setAttribute: noop }, processingRoute: {}, meetingRoute: {},
    };
    const ctx = {
        document: { getElementById: id => nodes[id] }, currentInputMode: 'upload',
        selectedUploadFile: null, textInput: { value: '' }, recordedBlob: null, callRecordingId: null,
        callRecordingPendingRead: false, callRecordingActive: false, analysisInProgress: false,
        pendingAudioJob: null, transcriptInProgress: () => false, isTextFile: file => file?.name.endsWith('.txt'),
        localStorage: { getItem: () => 'true' }, CALL_CLEANUP_STORAGE_KEY: 'cleanup',
        analyzeBtn: {}, analysisType: { value: 'test' }, clearBtn: {}, callParticipants: {},
        transcriptionModeSelect: { value: 'local' }, CLOUD_TRANSCRIPTION_MODE: 'cloud',
    };
    vm.runInNewContext(source('prefs'), ctx);
    const check = hidden => {
        ctx.updatePrimaryActionState();
        assert.equal(nodes.analysisActions.hidden, hidden);
    };
    check(true);
    ctx.selectedUploadFile = { name: 'demo.wav' };
    check(false);
    assert.equal(nodes.resultChoice.hidden, false);
    assert.equal(nodes.editionGroup.hidden, false);
    assert.equal(nodes.templateGroup.hidden, true);
    assert.equal(nodes.analyzeLabel.textContent, 'Расшифровать');
    ctx.analysisType.value = '';
    check(false);
    assert.equal(ctx.analyzeBtn.disabled, false);
    nodes.resultReport.checked = true;
    check(false);
    assert.equal(ctx.analyzeBtn.disabled, true);
    assert.equal(nodes.templateGroup.hidden, false);
    assert.equal(nodes.editionGroup.hidden, true);
    assert.match(nodes.processingRoute.textContent, /шаблон/i);
    ctx.analysisType.value = 'Custom-1';
    check(false);
    assert.equal(ctx.analyzeBtn.disabled, false);
    assert.equal(nodes.analyzeLabel.textContent, 'Получить текст и итоги');
    nodes.resultReport.checked = false;
    ctx.selectedUploadFile.name = 'demo.txt';
    check(false);
    assert.equal(nodes.resultChoice.hidden, true);
    assert.equal(nodes.templateGroup.hidden, false);
    assert.equal(nodes.analyzeLabel.textContent, 'Подвести итоги');
    assert.doesNotMatch(nodes.processingRoute.textContent, /Аудио|Правка/);
    ctx.analysisInProgress = true;
    check(false);
    assert.equal(nodes.quickSettings.disabled, true);
    assert.equal(ctx.analyzeBtn.disabled, true);
    ctx.analysisInProgress = false;
    ctx.currentInputMode = 'text';
    check(true);
    assert.equal(nodes.quickSettings.disabled, false);
    ctx.textInput.value = 'Пример';
    check(false);
    assert.equal(nodes.resultChoice.hidden, true);
    assert.equal(nodes.editionGroup.hidden, true);
    assert.equal(nodes.templateGroup.hidden, false);
    ctx.currentInputMode = 'record';
    check(true);
    assert.equal(ctx.callParticipants.hidden, false);
    ctx.callRecordingActive = true;
    check(true);
    assert.equal(ctx.callParticipants.hidden, true);
    ctx.callRecordingActive = false;
    ctx.callRecordingPendingRead = true;
    check(false);
    assert.equal(ctx.analyzeBtn.disabled, true);
});

test('TinyASR uses the current button text as its accessible name', () => {
    const markup = read('settings.html');
    assert.doesNotMatch(markup, /<label for="tinyAsrDownload"/);
    assert.match(markup, /id="tinyAsrDownload" aria-describedby="tinyAsrStatus">Скачать TinyASR/);
});

test('the route preview names only the recipients that will be used for this result', async () => {
    const nodes = { processingRoute: {}, meetingRoute: {}, resultReport: { checked: false }, transcriptEdition: { value: 'raw' } };
    const settings = {
        local_asr: 'tinyasr',
        analysis_route: { provider: 'openrouter', upstream: 'example', model: 'text-model' },
        cloud_audio_route: { provider: 'openrouter', model: 'whisper' },
    };
    const ctx = {
        document: { getElementById: id => nodes[id] }, requestSettings: async () => settings,
        transcriptionModeSelect: { value: 'local' }, CLOUD_TRANSCRIPTION_MODE: 'cloud',
        currentInputMode: 'record', analysisType: { value: 'Arbitrary' }, analyzeBtn: null,
        localStorage: { getItem: () => 'true' }, CALL_CLEANUP_STORAGE_KEY: 'cleanup',
    };
    vm.runInNewContext(source('prefs'), ctx);
    const preview = () => {
        ctx.renderProcessingRoute(ctx.currentResultChoice());
        return nodes.processingRoute.textContent;
    };
    await ctx.refreshProcessingRoute();
    assert.match(preview(), /локально · TinyASR/);
    assert.doesNotMatch(preview(), /облако|text-model|openrouter/);
    assert.equal(nodes.processingRoute.hidden, true);
    assert.match(nodes.meetingRoute.textContent, /TinyASR/);
    nodes.transcriptEdition.value = 'corrected';
    assert.match(preview(), /Правка — облако · openrouter → example → text-model/);
    assert.doesNotMatch(preview(), /Итоги|whisper/);
    assert.equal(nodes.processingRoute.hidden, false);
    assert.match(nodes.meetingRoute.textContent, /text-model/);
    nodes.resultReport.checked = true;
    ctx.transcriptionModeSelect.value = 'cloud';
    assert.match(preview(), /Аудио — облако · openrouter → whisper.*Правка и итоги — облако/);
    settings.analysis_route = { provider: 'ollama', model: 'qwen' };
    ctx.currentInputMode = 'text';
    assert.equal(preview(), 'Итоги — локально · qwen');
    assert.equal(nodes.processingRoute.hidden, true);
    settings.analysis_route = null;
    assert.match(preview(), /выберите модель/);
    assert.equal(nodes.processingRoute.hidden, false);
});

test('meeting options are local to the source panel and close on Escape or outside interaction', () => {
    const markup = read('legacy.html');
    assert.match(markup, /id="meetingSettingsBtn" aria-expanded="false" aria-controls="quickSettings"/);
    assert.match(markup, /id="quickSettings" aria-labelledby="meetingSettingsBtn" hidden/);
    const handlers = {};
    let focused = false;
    const listen = (event, handler) => { handlers[event] = handler; };
    const trigger = {
        setAttribute(name, value) { this[name] = value; }, addEventListener: listen,
        focus() { focused = true; },
    };
    const panel = { hidden: true };
    const nodes = {
        quickSettings: panel, meetingSettingsBtn: trigger,
        meetingOptions: { addEventListener: listen, contains: target => target === panel || target === trigger },
    };
    vm.runInNewContext(source('prefs') + '\ninitMeetingSettings();', {
        document: { getElementById: id => nodes[id], addEventListener: listen }, closeAllCustomSelects: noop,
    });
    handlers.click();
    assert.equal(trigger['aria-expanded'], 'true');
    handlers.pointerdown({ target: panel });
    handlers.keydown({ key: 'Escape', defaultPrevented: true });
    assert.equal(panel.hidden, false);
    handlers.keydown({ key: 'Escape', preventDefault: noop, stopPropagation: noop });
    assert.ok(panel.hidden && focused);
    for (const type of ['focusin', 'pointerdown']) {
        handlers.click();
        assert.equal(panel.hidden, false);
        handlers[type]({ target: {} });
        assert.equal(trigger['aria-expanded'], 'false');
        assert.equal(panel.hidden, true);
    }
});
