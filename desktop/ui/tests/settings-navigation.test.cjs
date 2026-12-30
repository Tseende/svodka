const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const vm = require('node:vm');
const html = fs.readFileSync('app/settings.html', 'utf8');
const js = fs.readFileSync('public/static/modules/settings.js', 'utf8');

test('settings start at recording; exactly one category and one panel are active', () => {
    const nav = [...html.matchAll(/<button[^>]+data-settings-panel="([^"]+)"[^>]*>/g)];
    const panels = [...html.matchAll(/<section class="settings-panel" id="([^"]+)"[^>]*>/g)];
    assert.equal(nav.length, 7);
    assert.deepEqual(nav.filter(x => x[0].includes('aria-current="true"')).map(x => x[1]), ['settings-capture']);
    assert.deepEqual(panels.filter(x => !x[0].includes(' hidden')).map(x => x[1]), ['settings-capture']);
});
test('local processing mode is independent of the chosen model; default and draft cannot disagree', () => {
    assert.match(html, /<option value="local" selected>На компьютере<\/option>/);
    assert.doesNotMatch(js, /localOption\.textContent/);
});
test('following a shortcut reveals every enclosing disclosure without changing fields', () => {
    const outer = {open:false,parentElement:null}, inner={open:false,parentElement:{closest:()=>outer}};
    const target={value:'draft',parentElement:{closest:()=>inner}};
    vm.runInNewContext(js.slice(js.indexOf('function revealSettingsTarget'), js.indexOf('function initSettingsWorkspace'))+';revealSettingsTarget(target)',{target});
    assert.equal(outer.open,true);
    assert.equal(inner.open,true);
    assert.equal(target.value,'draft');
});
test('connection disclosure badges track pending edits and disappear after a revert without touching the model draft', () => {
    const nodes = new Map(), dirty = new Map();
    function node(id) {
        if (!nodes.has(id)) nodes.set(id, {id,value:'',hidden:false,attrs:new Set(),toggleAttribute(key, value) { if (value) this.attrs.add(key); else this.attrs.delete(key); }});
        return nodes.get(id);
    }
    const document = {getElementById:node};
    const context = vm.createContext({document});
    vm.runInContext(js,context);
    vm.runInContext('setSettingsDirty=(group,changed)=>dirty.set(group,changed);',Object.assign(context,{dirty}));
    vm.runInContext("connectionSettings={}; savedValues.set('modelChat','model A');",context);
    const model = node('modelChat'), disclosure=node('modelOptions');
    node('textProvider').value='openrouter'; model.value='model B';
    node('providerWhisper').hidden = node('providerCleanup').hidden = true;
    vm.runInContext('syncSettingsActions()',context);
    assert.equal(disclosure.open,undefined);
    assert.equal(disclosure.attrs.has('data-pending'),true);
    assert.equal(model.value,'model B');
    assert.equal(node('processingOptions').hidden,true);
    assert.equal(dirty.get('connection'),true);
    model.value='model A';
    node('providerCleanup').hidden=false;
    vm.runInContext('syncSettingsActions()',context);
    assert.equal(disclosure.attrs.size,0);
    assert.equal(node('processingOptions').hidden,false);
    assert.equal(dirty.get('connection'),false);
});

test('recognition, audio storage and system dictation controls live in their own panels', () => {
    const sections = Object.fromEntries([...html.matchAll(/<section class="settings-panel" id="settings-(\w+)"[^>]*>([\s\S]*?)(?=<section class="settings-panel"|$)/g)].map(([,id,markup])=>[id,markup]));
    for (const [section, ids] of Object.entries({
        capture:['recordingFolder','keepPlayback'], dictation:['nativeShortcut','nativeDictationEnabled','nativeAutoPaste'],
        transcription:['localAsr','tinyAsrLicenses','providerWhisper','callTranscriptCleanup'], connection:['textProvider','apiKeysDisclosure'],
        integrations:['enableMcp','sharedFolders','mcpClientPanel'], reports:['newReportTemplate','reportTemplateForm'],
    })) for (const id of ids) {
        assert.match(sections[section],new RegExp('id="'+id+'"'));
        assert.equal(html.split('id="'+id+'"').length,2,'duplicate ID '+id);
    }
});

test('unavailable search hits lead to their own prerequisite without changing preferences', () => {
    const source = js.slice(js.indexOf('function settingsSearchPrerequisite'), js.indexOf('function initSettingsWorkspace'));
    const destination = vm.runInNewContext(source + '; settingsSearchPrerequisite');
    assert.deepEqual([...destination('modelTranscriptionButton')], ['transcription','connectOpenRouterForWhisper']);
    assert.deepEqual([...destination('callTranscriptCleanup')], ['connection','textProviderButton']);
    assert.deepEqual([...destination('localAsrButton')], ['transcription','transcriptionModeButton']);
    assert.match(js, /settingsSearchPrerequisite\(targetId\);[\s\S]*?categories\.find\([\s\S]*?destination\)\.click\(\);[\s\S]*?getElementById\(control\)/);
});

test('MCP is named directly, old terms remain searchable and the selected sidebar shares the control style', () => {
    assert.match(html, /data-settings-panel="settings-integrations"[\s\S]*?<span>MCP<\/span>/);
    assert.match(html, /id="settings-integrations-title">MCP<\/h2>/);
    assert.match(js, /локальный MCP ассистент ассистенты Codex Claude Code Hermes папки настройки доступа интеграции/);
    const css = fs.readFileSync('public/static/studio.css','utf8');
    assert.match(css, /\.settings-window \.settings-category\[aria-current=true\] \{background:var\(--accent-soft\);color:var\(--accent\);font-weight:var\(--settings-text-weight\);box-shadow:none\}/);
    assert.match(css, /\.settings-window \.settings-category \{[^}]*border-radius:var\(--settings-pill-radius\);font-size:var\(--settings-text-size\);font-weight:var\(--settings-text-weight\)/);
});
