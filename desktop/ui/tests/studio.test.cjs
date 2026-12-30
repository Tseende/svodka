const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const vm = require('node:vm');

const source = name => fs.readFileSync('public/static/modules/' + name + '.js', 'utf8');

test('meeting player seeks by timecode and releases the previous recording', () => {
    const events = {};
    const revoked = [];
    const audio = {
        duration: 3900, paused: true,
        addEventListener(name, fn) { events[name] = fn; },
        pause() { this.paused = true; },
        play() { this.paused = false; },
        removeAttribute(name) { delete this[name]; },
        load() {},
    };
    const nodes = {
        audio, input: {}, '.player-position': {}, '.player-duration': {},
        button: { querySelector() { return this; }, setAttribute() {} },
    };
    const panel = { dataset: {}, querySelector: key => nodes[key] };
    const player = vm.runInNewContext(source('meeting-player') + '\nmeetingPlayer', {
        document: { querySelector: () => panel }, matchMedia() {}, createVoiceRibbon() {},
        URL: { createObjectURL: file => file, revokeObjectURL: url => revoked.push(url) },
    });
    player.attach('first');
    events.loadedmetadata();
    assert.equal(panel.hidden, false);
    assert.equal(nodes['.player-duration'].textContent, '65:00');
    player.seek('01:02:03');
    assert.equal(audio.currentTime, 3723);
    assert.equal(audio.paused, false);
    player.attach('second');
    assert.equal(audio.paused, true);
    assert.equal(panel.hidden, true);
    player.reset();
    player.reset();
    player.seek('00:10');
    assert.equal(audio.paused, true);
    assert.equal(player.available, false);
    assert.deepEqual(revoked, ['first', 'second']);
});

test('result tabs render a transcript once and keep unavailable views closed', () => {
    const buttons = ['report', 'transcript', 'chat'].map(view => ({
        dataset: { view }, setAttribute(key, value) { this[key] = value; },
    }));
    const tabs = {
        children: buttons, addEventListener() {},
        querySelector: selector => buttons.find(b => selector.includes(b.dataset.view)),
    };
    const feedEl = { dataset: {}, scrollHeight: 450 };
    const feedVariantEls = {};
    let count = 0;
    const code = source('feed');
    const select = vm.runInNewContext(code.slice(code.indexOf('const resultTabs ='),
        code.indexOf('function feedReset()')) + '\nselectResultView', {
        document: { querySelector: () => tabs }, feedEl, feedVariantEls,
        feedShowTranscription() { count++; feedVariantEls.transcription = { isConnected: true }; },
    });
    select('transcript');
    select('chat');
    assert.equal(feedEl.scrollTop, 450);
    select('transcript');
    assert.equal(feedEl.scrollTop, 0);
    assert.equal(count, 1);
    assert.equal(buttons[1]['aria-pressed'], 'true');
    buttons[2].hidden = true;
    select('chat');
    assert.equal(feedEl.dataset.view, 'transcript');
});

test('settings search opens the matching panel and provider, Escape cancels navigation', () => {
    const panels = ['general', 'capture', 'dictation', 'connection', 'reports', 'transcription', 'integrations'].map(section => ({
        id: 'settings-' + section, querySelector: () => ({ focus() {} }),
    }));
    const categories = panels.map(panel => ({
        dataset: { settingsPanel: panel.id }, textContent: panel.id,
        addEventListener(name, fn) { this.click = fn; }, setAttribute() {}, removeAttribute() {},
    }));
    const view = {
        querySelectorAll: selector => selector === '.settings-panel' ? panels : categories,
        querySelector: () => ({}),
    };
    const settingsSearch = { addEventListener(name, fn) { this[name] = fn; } };
    const settingsMatches = {
        replaceChildren() { this.items = []; }, append(button) { this.items.push(button); },
        get childElementCount() { return this.items.length; }, querySelector() { return this.items[0]; },
    };
    let provider;
    const code = source('settings');
    vm.runInNewContext(code.slice(code.indexOf('function initSettingsWorkspace')) + '\ninitSettingsWorkspace()', {
        document: {
            querySelector: () => view,
            createElement: () => ({ click() { this.onclick(); } }),
            getElementById: id => ({ settingsSearch, settingsMatches })[id] || panels.find(p => p.id === id),
        },
        selectKeyProvider(value) { provider = value; },
    });
    function search(value, key = 'Enter') {
        settingsSearch.value = value;
        settingsSearch.input();
        let prevented = false;
        settingsSearch.keydown({ key, preventDefault() { prevented = true; } });
        assert.equal(prevented, key === 'Enter');
        assert.equal(settingsMatches.hidden, true);
        assert.equal(settingsSearch.value, '');
    }
    search('горячие клавиши');
    assert.equal(panels.find(p => !p.hidden).id, 'settings-dictation');
    search('DeepSeek', 'Escape');
    assert.equal(provider, undefined);
    search('deepseek ключ');
    assert.equal(provider, 'deepseek');
    assert.equal(panels.find(p => !p.hidden).id, 'settings-connection');
    search('MCP');
    assert.equal(panels.find(p => !p.hidden).id, 'settings-integrations');
    search('темная');
    assert.equal(panels.find(p => !p.hidden).id, 'settings-general');
});
